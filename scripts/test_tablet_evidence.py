"""Offline regressions for misleading/contradictory hardware descriptions."""
import subprocess
import unittest
from unittest.mock import patch
from device_support.evidence import Adb, DT_ROOT, analyze, decode_cells, decode_ranges


def u32s(*values):
    return b"".join(value.to_bytes(4, "big") for value in values).hex()


def ok(text):
    return {"returncode": 0, "stdout": text, "stderr": ""}


def tree():
    return {"/#address-cells": u32s(2), "/#size-cells": u32s(2),
            "/memory/reg": u32s(0, 0x40000000, 0, 0xc0000000),
            "/reserved-memory/#address-cells": u32s(2),
            "/reserved-memory/#size-cells": u32s(2), "/reserved-memory/ranges": ""}


class MemoryEvidence(unittest.TestCase):
    def test_inflated_vendor_memory_is_not_used_as_ram_map(self):
        probes = {"memtotal": ok("MemTotal: 12582912 kB"), "page_size": ok("4096"),
                  "memory_zones": ok(" present 513904\n managed 473657\n spanned 524288\n present 262144\n managed 261120\n spanned 262144\n")}
        result = analyze(probes, tree())
        facts = result["derived_observations"]
        self.assertEqual(facts["dt_memory_bytes"], 3 * 1024**3)
        self.assertEqual(facts["zone_managed_bytes"], (473657 + 261120) * 4096)
        codes = {item["code"] for item in result["inconsistencies_and_gaps"]}
        self.assertIn("inflated_memtotal", codes)
        self.assertIn("memtotal_vs_managed_pages", codes)
        self.assertFalse(result["hardware_authenticated"])
        self.assertFalse(result["bootable_profile"])

    def test_named_node_address_is_not_a_register_address(self):
        dt = tree()
        dt["/interrupt-controller@40001000/reg"] = u32s(0, 0x0c000000, 0, 0x40000)
        result = analyze({}, dt)
        self.assertEqual(result["derived_observations"]["interrupt_controller_ranges"][0]["start"], 0x0c000000)
        self.assertIn("node_name_address_mismatch", {i["code"] for i in result["inconsistencies_and_gaps"]})

    def test_truncated_and_overflowing_reg_are_rejected(self):
        for data, address_cells, size_cells in [("00", 2, 2), (u32s(1, 2, 3), 2, 2), (u32s(0, 0, 0, 0), 2, 2), (u32s(0xffffffff, 0xffffffff, 0, 2), 2, 2), (u32s(1, 2), 3, 1)]:
            with self.subTest(data=data), self.assertRaises(ValueError):
                decode_ranges(data, address_cells, size_cells)
        with self.assertRaises(ValueError):
            decode_cells("010203")

    def test_overlapping_memory_ranges_cannot_be_added_together(self):
        dt = tree()
        dt["/memory/reg"] += u32s(0, 0x40000000, 0, 0x1000)
        result = analyze({}, dt)
        self.assertNotIn("dt_memory_bytes", result["derived_observations"])
        self.assertIn("invalid_device_tree_memory", {i["code"] for i in result["inconsistencies_and_gaps"]})

    def test_missing_cell_widths_are_not_guessed(self):
        dt = tree()
        del dt["/#address-cells"]
        result = analyze({}, dt)
        self.assertNotIn("memory_ranges", result["derived_observations"])

    def test_dynamic_reservations_are_unresolved_even_with_static_ram(self):
        dt = tree()
        dt["/reserved-memory/connectivity/size"] = u32s(0, 0x200000)
        dt["/reserved-memory/unused/size"] = u32s(0, 0x100000)
        dt["/reserved-memory/unused/status"] = b"disabled\0".hex()
        result = analyze({}, dt)
        self.assertEqual(result["derived_observations"]["unresolved_dynamic_reservations"], ["/reserved-memory/connectivity"])
        self.assertFalse(result["bootable_profile"])

    def test_stale_touch_dimensions_are_flagged(self):
        dt = tree()
        dt["/touch/tpd-resolution"] = u32s(1080, 1920)
        probes = {"display_size": ok("Physical size: 800x1280"), "fb_modes": ok("U:800x1280p-0"),
                  "touch_capabilities": ok("ABS_MT_POSITION_X : value 0, min 0, max 800, fuzz 0\nABS_MT_POSITION_Y : value 0, min 0, max 1280, fuzz 0")}
        result = analyze(probes, dt)
        self.assertEqual(result["derived_observations"]["display_runtime_pixels"], [800, 1280])
        self.assertEqual(result["derived_observations"]["touch_runtime_x_range"], [0, 800])
        self.assertIn("dt_touch_vs_runtime", {i["code"] for i in result["inconsistencies_and_gaps"]})

    def test_failed_storage_read_is_not_parsed_as_a_capacity(self):
        probes = {"mmc_sectors": {"returncode": 1, "stdout": "999999999", "stderr": "Permission denied"}}
        self.assertIsNone(analyze(probes, tree())["derived_observations"]["reported_mmc_bytes"])


class UsbCollection(unittest.TestCase):
    @patch("device_support.evidence.subprocess.run")
    def test_one_usb_transport_is_pinned_without_recording_serial(self, run):
        run.return_value = subprocess.CompletedProcess([], 0, "List of devices attached\nprivate-id device usb:3-1 transport_id:7\n", "")
        adb = Adb("adb")
        self.assertEqual(adb.prefix, ["adb", "-t", "7"])

    @patch("device_support.evidence.subprocess.run")
    def test_multiple_usb_devices_require_explicit_selection(self, run):
        run.return_value = subprocess.CompletedProcess([], 0, "one device usb:1 transport_id:1\ntwo device usb:2 transport_id:2\n", "")
        with self.assertRaises(RuntimeError):
            Adb("adb")
        self.assertEqual(Adb("adb", "two").prefix[-1], "2")

    @patch("device_support.evidence.subprocess.run")
    def test_network_device_is_not_treated_as_the_tablet(self, run):
        run.return_value = subprocess.CompletedProcess([], 0, "network-device device transport_id:3\n", "")
        with self.assertRaises(RuntimeError):
            Adb("adb")

    @patch("device_support.evidence.subprocess.run")
    def test_local_adb_error_is_distinguished_from_absent_tablet(self, run):
        run.return_value = subprocess.CompletedProcess([], 1, "", "Operation not permitted")
        with self.assertRaisesRegex(RuntimeError, "host ADB server"):
            Adb("adb")

    @patch("device_support.evidence.subprocess.run")
    def test_binary_read_preserves_bytes_and_refuses_failed_reads(self, run):
        adb = Adb.__new__(Adb)
        adb.prefix = ["adb", "-t", "7"]
        run.return_value = subprocess.CompletedProcess([], 0, b"\0\0\0\x02", b"")
        self.assertEqual(adb.blob(DT_ROOT + "/#address-cells"), "00000002")
        self.assertEqual(run.call_args.args[0][3:5], ["shell", "-T"])
        run.return_value = subprocess.CompletedProcess([], 1, b"error", b"Permission denied")
        self.assertIsNone(adb.blob(DT_ROOT + "/memory/reg"))
        run.return_value = subprocess.CompletedProcess([], 0, b"x" * 4097, b"")
        self.assertIsNone(adb.blob(DT_ROOT + "/memory/reg"))

    def test_untrusted_paths_cannot_escape_the_tree_or_inject_commands(self):
        adb = Adb.__new__(Adb)
        for path in [DT_ROOT + "/../serial", DT_ROOT + "/memory;reboot", "/data/private", DT_ROOT + "/$(id)"]:
            with self.subTest(path=path), self.assertRaises(ValueError):
                adb.blob(path)


if __name__ == "__main__":
    unittest.main()
