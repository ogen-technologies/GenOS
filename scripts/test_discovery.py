"""Unknown devices, untrusted tables and offline replay must stay non-executable."""
from dataclasses import replace
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from device_support.catalog import load
from device_support.discovery import analysis, bundle, dtb, planning, preflight, transports
from device_support.evidence import PROPERTIES
from device_support.probe_image import assemble
from test_probe_image import PROFILE, container_header, native_image


def cells(*values):
    return b"".join(struct.pack(">I", value) for value in values)


def tree_fixture(*, translate=True):
    names, structure = bytearray(), bytearray()

    def node(name, properties, children=()):
        structure.extend(cells(1) + name.encode() + b"\0")
        structure.extend(bytes(-len(structure) % 4))
        for key, value in properties.items():
            offset = len(names)
            names.extend(key.encode() + b"\0")
            structure.extend(cells(3, len(value), offset) + value)
            structure.extend(bytes(-len(structure) % 4))
        for child in children:
            node(*child)
        structure.extend(cells(2))

    bus = {"#address-cells": cells(2), "#size-cells": cells(2)}
    if translate:
        bus["ranges"] = b""
    node("", {"#address-cells": cells(2), "#size-cells": cells(2), "compatible": b"future,board-9000\0"}, [
        ("memory@80000000", {"device_type": b"memory\0", "reg": cells(0, 0x80000000, 0, 0xc0000000)}),
        ("random-bus@777", bus, [("console@deadcafe", {"compatible": b"arm,pl011\0", "reg": cells(0, 0x12340000, 0, 4096)})]),
        ("reserved-memory", {"#address-cells": cells(2), "#size-cells": cells(2), "ranges": b""}, [
            ("unknown-radio-buffer", {"size": cells(0, 0x800000), "alloc-ranges": cells(0, 0x80000000, 0, 0x20000000)}),
            ("disabled-firmware", {"reg": cells(0, 0x88000000, 0, 4096), "status": b"disabled\0"})]),
        ("chosen", {"bootargs": b"private-id=must-not-be-exported\0"}),
    ])
    structure.extend(cells(9))
    start, string_start = 56, 56 + len(structure)
    return cells(0xd00dfeed, string_start + len(names), start, string_start, 40, 17, 16, 0, len(names), len(structure)) + bytes(16) + structure + names


def metadata_fixture(*, architecture="aarch64", board="future-board", hardware="future-soc", firmware=None):
    values = {key: "" for key in transports.TEXT_PROBES}
    values.update(boot_id="same-boot-token", architecture=architecture, identity="uid=0(root)",
                  cpuinfo="processor : 0\nCPU part : 0xd03", memtotal="MemTotal: 12582912 kB")
    for key, name in enumerate(PROPERTIES):
        values[f"property{key}"] = {"ro.product.board": board, "ro.hardware": hardware}.get(name, "")
    if firmware:
        values["lk_sha256"] = firmware + "  /dev/block/by-name/lk"
    return b"".join(f"OGEN_SURVEY_1 {key} 0 {value.encode().hex()}\n".encode() for key, value in values.items())


def survey(root, *, metadata=None, tree=None):
    values = {"metadata": metadata if metadata is not None else metadata_fixture(),
              "fdt": tree if tree is not None else tree_fixture(), "boot_id_after": b"same-boot-token\n"}
    return bundle.create("adb-usb", {key: {"data": data, "status": "ok", "source": "installed-os"}
                                     for key, data in values.items()}, root / "capture", cache=root / "cache")


class DiscoveryTests(unittest.TestCase):
    def test_unknown_names_are_discovered_and_addresses_come_from_reg_only(self):
        result = analysis.tree_inventory(dtb.parse(tree_fixture()))
        console = next(item for item in result["controllers"] if "console@" in item["node"])
        self.assertEqual(console["declared_regions"][0]["start"], 0x12340000)
        self.assertTrue(console["declared_regions"][0]["physical_translation_known"])
        self.assertFalse(console["board_runtime_verified"])
        self.assertEqual(result["declared_memory_bytes"], 3 * 1024**3)
        self.assertEqual(result["unresolved_reservations"], ["/reserved-memory/unknown-radio-buffer"])
        self.assertTrue(any(region["start"] == 0x88000000 for region in result["fixed_reservations"]))

    def test_missing_bus_translation_never_becomes_an_identity_mapping(self):
        result = analysis.tree_inventory(dtb.parse(tree_fixture(translate=False)))
        console = next(item for item in result["controllers"] if "console@" in item["node"])
        self.assertFalse(console["declared_regions"][0]["physical_translation_known"])

    def test_bad_bounds_truncation_and_unknown_tokens_reject_the_tree(self):
        original = tree_fixture()
        for offset, word in ((0, 0), (4, len(original) + 4), (8, 0xffffffff), (12, 40), (56, 42)):
            data = bytearray(original)
            struct.pack_into(">I", data, offset, word)
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                dtb.parse(data)
        for data in (original[:-1], original[:39], bytes(dtb.MAX_BYTES + 1)):
            with self.assertRaises(ValueError):
                dtb.parse(data)

    def test_framing_rejects_injections_duplicates_and_incomplete_captures(self):
        valid = metadata_fixture()
        self.assertEqual(transports.decode_batch(valid)["architecture"]["value"], "aarch64")
        for invalid in (valid + valid.splitlines(keepends=True)[0], b"OGEN_SURVEY_1 evil 0 00\n", b"garbage\n"):
            with self.assertRaises(ValueError):
                transports.decode_batch(invalid)
        old = b"\n".join(line for line in valid.splitlines() if b"_header_hex " not in line) + b"\n"
        transports.decode_batch(old)  # additive fields keep existing bundles replayable
        with self.assertRaises(ValueError):
            transports.decode_batch(old, expected=transports.TEXT_PROBES)

    def test_blob_hashes_permissions_deduplication_and_no_overwrite(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            first = survey(root)
            manifest, data = bundle.load(first)
            digest = manifest["records"]["fdt"]["sha256"]
            self.assertEqual((first / "blobs" / digest).stat().st_ino, (root / "cache" / digest).stat().st_ino)
            self.assertEqual(first.stat().st_mode & 0o777, 0o700)
            self.assertEqual((first / "manifest.json").stat().st_mode & 0o777, 0o400)
            self.assertEqual(data["fdt"], tree_fixture())
            with self.assertRaises(FileExistsError):
                survey(root)
            path = first / "blobs" / digest
            path.chmod(0o600)
            path.write_bytes(b"corrupted")
            with self.assertRaises(ValueError):
                bundle.load(first)

    def test_external_blob_symlinks_are_never_read(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            directory = survey(root)
            manifest, _ = bundle.load(directory)
            path = directory / "blobs" / manifest["records"]["fdt"]["sha256"]
            path.unlink()
            path.symlink_to(root / "cache" / manifest["records"]["fdt"]["sha256"])
            with self.assertRaises((OSError, ValueError)):
                bundle.load(directory)

    def test_offline_replay_detects_fake_ram_without_usb_or_root(self):
        with tempfile.TemporaryDirectory() as folder:
            directory = survey(Path(folder))
            with patch.object(subprocess, "run") as run, patch.object(subprocess, "Popen") as popen:
                result = analysis.analyze(directory)
                work = planning.plan(directory)
                run.assert_not_called()
                popen.assert_not_called()
            self.assertTrue(result["observations"]["same_boot_observed"])
            self.assertIn("inflated_memory_claim", {issue["code"] for issue in result["issues"]})
            self.assertNotIn("must-not-be-exported", json.dumps(result))
            self.assertFalse(result["installation_ready"])
            self.assertEqual(work["next_work"], ["baseline-power"])
            stages={item['id']:item for item in work['milestones']}
            self.assertEqual(stages['recovery']['depends_on'],['baseline-power'])
            self.assertEqual(stages['deployment']['depends_on'],['maintenance'])

    def test_scaffold_stays_research_and_preserves_existing_devices(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            directory = survey(root)
            target = planning.scaffold(directory, "future-9000", root=root)
            profile = load("future-9000", root=root)
            self.assertEqual(profile.status, "research")
            self.assertIsNone(profile.kernel)
            self.assertEqual(profile.deployment.adapter, "unavailable")
            with self.assertRaises(ValueError):
                profile.require_buildable()
            self.assertEqual(planning.read_port_plan(target / "porting.json", device="future-9000")["scope"], "device-port")
            with self.assertRaises(FileExistsError):
                planning.scaffold(directory, "future-9000", root=root)
            for name in ("../escape", "QEMU", "a/b"):
                with self.assertRaises(ValueError):
                    planning.scaffold(directory, name, root=root)

    def test_unrelated_firmware_never_inherits_the_tablet_workaround(self):
        self.assertEqual(analysis.knowledge({"0" * 64}), [])
        known = analysis.knowledge({"bd3fef353f8114362427b82586079ccaabf1b2abe286dfa08f48bf8330c8415e"})
        self.assertEqual(len(known), 1)

    def test_known_firmware_rejects_the_old_small_image_before_any_reboot(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            directory = survey(root, metadata=metadata_fixture(firmware="bd3fef353f8114362427b82586079ccaabf1b2abe286dfa08f48bf8330c8415e"))
            raw = native_image()
            image = root / "small.img"
            image.write_bytes(assemble(raw, b"fixture-tree", container_header(), replace(PROFILE, minimum_kernel_bytes=0)))
            with patch.object(subprocess, "run") as run, patch.object(subprocess, "Popen") as popen:
                result = preflight.check(directory, image)
                run.assert_not_called()
                popen.assert_not_called()
            self.assertFalse(result["known_checks_passed"])
            self.assertEqual(result["issues"][0]["code"], "known_firmware_kernel_underflow")
            self.assertFalse(result["installation_ready"])

    def test_selected_profile_and_old_progress_need_matching_evidence(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            directory = survey(root)
            with self.assertRaisesRegex(ValueError, "do not match"):
                planning.plan(directory, "mt6763-tablet")

    def test_process_output_and_time_are_bounded_without_shell_interpolation(self):
        response = transports.bounded([sys.executable, "-c", "print('x'*10000)"], maximum=128)
        self.assertEqual(response["status"], "oversized")
        self.assertEqual(len(response["data"]), 128)
        response = transports.bounded([sys.executable, "-c", "import time; time.sleep(2)"], maximum=128, seconds=1)
        self.assertEqual(response["status"], "timeout")
        response = transports.bounded([sys.executable, "-c", "import time; time.sleep(2)"],
                                      input_data=b"x" * 32768, maximum=128, seconds=1)
        self.assertEqual(response["status"], "timeout", "stdin backpressure must obey the same deadline")

    def test_unknown_usb_descriptors_are_visible_without_reading_serials(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            path = root / "3-2"
            path.mkdir()
            for name, value in (("idVendor", "1234"), ("idProduct", "5678"), ("bDeviceClass", "ff"),
                                ("serial", "must-not-be-read")):
                (path / name).write_text(value)
            with patch.object(transports, "enumerate_usb", return_value=[]):
                result = transports.inventory(root)
            self.assertEqual(result["usb_devices"][0]["vendor_id"], "1234")
            self.assertNotIn("must-not-be-read", json.dumps(result))


if __name__ == "__main__":
    unittest.main()
