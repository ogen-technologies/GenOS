"""Collect hardware evidence without writes to the tablet or root requests.

Every value is mediated by the installed OS. No partition dump, live input
capture, personal data, reboot, unlock, flash, or device file write is used.
"""
import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import shutil
import subprocess

PROPERTIES = [
    "ro.product.manufacturer", "ro.product.brand", "ro.product.model",
    "ro.product.device", "ro.product.board", "ro.board.platform", "ro.hardware",
    "ro.soc.manufacturer", "ro.soc.model", "ro.product.cpu.abilist",
    "ro.product.vendor.manufacturer", "ro.product.vendor.brand",
    "ro.product.vendor.model", "ro.product.vendor.device", "ro.vendor.mediatek.platform",
    "ro.vendor.build.fingerprint", "ro.boot.hardware", "ro.boot.bootloader",
    "ro.boot.flash.locked", "ro.boot.vbmeta.device_state", "ro.boot.verifiedbootstate",
    "ro.boot.slot_suffix", "ro.boot.dynamic_partitions",
]
DT_ROOT = "/sys/firmware/devicetree/base"
DT_NODES = ["", "memory", "cpus", "interrupt-controller@40001000",
            "apuart0@11002000", "timer", "psci", "touch", "lcm", "reserved-memory"]
DT_PROPERTIES = ["#address-cells", "#size-cells", "compatible", "model", "device_type",
                 "status", "reg", "interrupts", "clock-frequency", "method", "ranges",
                 "size", "alignment", "alloc-ranges", "no-map", "reusable", "tpd-resolution"]
CHOSEN_PROPERTIES = ["atag,videolfb-fb_base_h", "atag,videolfb-fb_base_l",
                     "atag,videolfb-vramSize", "atag,videolfb-lcmname"]

# Fixed read-only probes. Deliberately omit cmdline/bootargs, IDs, MMC CID,
# personal files, raw block devices, input events and sensor measurements.
PROBES = {
    "architecture": "uname -m",
    "kernel_version": "uname -r",
    "cpu_present": "cat /sys/devices/system/cpu/present",
    "cpuinfo": "sed -n '/^processor[[:space:]]*:/p; /^CPU implementer[[:space:]]*:/p; /^CPU architecture[[:space:]]*:/p; /^CPU variant[[:space:]]*:/p; /^CPU part[[:space:]]*:/p; /^CPU revision[[:space:]]*:/p' /proc/cpuinfo",
    "memtotal": "head -n 1 /proc/meminfo",
    "memory_zones": "sed -n '/^Node /p; /present /p; /managed /p; /spanned /p; /start_pfn/p' /proc/zoneinfo",
    "page_size": "getconf PAGE_SIZE",
    "display_size": "wm size",
    "display_density": "wm density",
    "fb_name": "cat /sys/class/graphics/fb0/name",
    "fb_modes": "cat /sys/class/graphics/fb0/modes",
    "fb_virtual_size": "cat /sys/class/graphics/fb0/virtual_size",
    "fb_bits_per_pixel": "cat /sys/class/graphics/fb0/bits_per_pixel",
    "fb_stride": "cat /sys/class/graphics/fb0/stride",
    "gpu_renderer": "dumpsys SurfaceFlinger | sed -n '/GLES:/p; /EGL implementation/p'",
    "touch_capabilities": "getevent -lp /dev/input/event2",
    "touch_binding": "for node in /sys/bus/i2c/devices/0-0038 /sys/bus/i2c/devices/0-0040 /sys/bus/i2c/devices/0-0041; do printf '%s\\n' \"$node\"; if test -r \"$node/name\"; then cat \"$node/name\"; fi; if test -L \"$node/driver\"; then readlink \"$node/driver\"; else printf 'driver=(unbound or inaccessible)\\n'; fi; done",
    "mmc_sectors": "cat /sys/block/mmcblk0/size",
    "mmc_sector_size": "cat /sys/block/mmcblk0/queue/logical_block_size",
    "partition_names": "ls -1 /dev/block/by-name",
}


def clean(text):
    return "".join(char for char in text if char.isprintable() or char in "\n\t")


def decode_cells(hex_bytes):
    data = bytes.fromhex(hex_bytes)
    if len(data) % 4:
        raise ValueError("device-tree property is not a sequence of u32 cells")
    return [int.from_bytes(data[offset:offset + 4], "big") for offset in range(0, len(data), 4)]


def decode_ranges(hex_bytes, address_cells, size_cells):
    if address_cells not in (1, 2) or size_cells not in (1, 2):
        raise ValueError("unsupported or missing address/size cell widths")
    cells = decode_cells(hex_bytes)
    step = address_cells + size_cells
    if not cells or len(cells) % step:
        raise ValueError("truncated or empty reg property")
    def number(values):
        result = 0
        for value in values:
            result = (result << 32) | value
        return result
    ranges = []
    for offset in range(0, len(cells), step):
        start = number(cells[offset:offset + address_cells])
        size = number(cells[offset + address_cells:offset + step])
        if not size or start + size > 1 << 64:
            raise ValueError("invalid or overflowing memory range")
        ranges.append({"start": start, "size": size, "end_exclusive": start + size})
    return ranges


def analyze(probes, dt):
    """Compare independent interfaces; never turn a vendor label into a fact."""
    facts = {}
    issues = []
    def text(key):
        item = probes.get(key, {})
        return item.get("stdout", "") if item.get("returncode") == 0 else ""
    def cells(path):
        return decode_cells(dt[path]) if path in dt else []
    def issue(code, detail):
        issues.append({"code": code, "detail": detail})

    try:
        address_cells = cells("/#address-cells")
        size_cells = cells("/#size-cells")
        if len(address_cells) != 1 or len(size_cells) != 1:
            raise ValueError("root cell widths missing")
        ac, sc = address_cells[0], size_cells[0]
        ordered = sorted(decode_ranges(dt["/memory/reg"], ac, sc), key=lambda item: item["start"])
        if any(a["end_exclusive"] > b["start"] for a, b in zip(ordered, ordered[1:])):
            raise ValueError("overlapping memory ranges")
        facts["memory_ranges"] = ordered
        facts["dt_memory_bytes"] = sum(region["size"] for region in ordered)
        for node, name in [("interrupt-controller@40001000", "interrupt_controller_ranges"),
                           ("apuart0@11002000", "uart_ranges")]:
            if f"/{node}/reg" in dt:
                facts[name] = decode_ranges(dt[f"/{node}/reg"], ac, sc)
                if int(node.split("@", 1)[1], 16) != facts[name][0]["start"]:
                    issue("node_name_address_mismatch", f"{node}: use decoded reg, never the address in the node name")
        rac, rsc = cells("/reserved-memory/#address-cells"), cells("/reserved-memory/#size-cells")
        if len(rac) != 1 or len(rsc) != 1 or dt.get("/reserved-memory/ranges") != "":
            raise ValueError("reserved-memory translation is missing or unsupported")
        static, dynamic = [], []
        for path in sorted(dt):
            if path.startswith("/reserved-memory/") and path.endswith("/reg"):
                for region in decode_ranges(dt[path], rac[0], rsc[0]):
                    static.append({"node": path.removesuffix("/reg"), **region})
            if path.startswith("/reserved-memory/") and path.endswith("/size") and path.removesuffix("/size") + "/reg" not in dt:
                node = path.removesuffix("/size")
                if bytes.fromhex(dt.get(node + "/status", "")).rstrip(b"\0") != b"disabled":
                    dynamic.append(node)
        facts["static_reserved_ranges"] = static
        facts["unresolved_dynamic_reservations"] = dynamic
        if dynamic:
            issue("dynamic_reservations_unresolved", "Allocated addresses are not known; no safe physical load address is inferred")
    except (ValueError, KeyError) as error:
        issue("invalid_device_tree_memory", str(error))

    total_match = re.search(r"MemTotal:\s*(\d+)\s+kB", text("memtotal"))
    if total_match:
        facts["reported_memtotal_bytes"] = int(total_match[1]) * 1024
        if facts.get("dt_memory_bytes") and facts["reported_memtotal_bytes"] > facts["dt_memory_bytes"]:
            issue("inflated_memtotal", "MemTotal exceeds the complete addressable RAM range described by the device tree")
    if text("page_size").strip().isdigit():
        page_size = int(text("page_size"))
        if page_size not in (4096, 16384, 65536):
            issue("invalid_page_size", "Unexpected kernel page size")
        else:
            zones = text("memory_zones")
            for kind in ("present", "managed", "spanned"):
                counts = re.findall(r"^\s*" + kind + r"\s+(\d+)\s*$", zones, re.MULTILINE)
                if counts:
                    facts[f"zone_{kind}_bytes"] = sum(map(int, counts)) * page_size
            reported, managed = facts.get("reported_memtotal_bytes"), facts.get("zone_managed_bytes")
            if reported and managed and reported != managed:
                issue("memtotal_vs_managed_pages", "MemTotal differs from zone managed pages; neither is a direct hardware measurement")

    facts["cpu_count_from_kernel"] = len(re.findall(r"^processor\s*:", text("cpuinfo"), re.MULTILINE))
    facts["cpu_parts_from_kernel"] = sorted(set(re.findall(r"^CPU part\s*:\s*(\S+)", text("cpuinfo"), re.MULTILINE)))
    wm = re.search(r"Physical size:\s*(\d+)x(\d+)", text("display_size"))
    fb = re.search(r":(\d+)x(\d+)p", text("fb_modes"))
    if wm:
        facts["display_runtime_pixels"] = [int(wm[1]), int(wm[2])]
        if fb and [int(fb[1]), int(fb[2])] != facts["display_runtime_pixels"]:
            issue("display_interfaces_disagree", "Window manager and framebuffer mode disagree")
    try:
        touch = cells("/touch/tpd-resolution")
        if touch:
            facts["dt_touch_resolution"] = touch
            if facts.get("display_runtime_pixels") and touch != facts["display_runtime_pixels"]:
                issue("dt_touch_vs_runtime", "Device-tree touch resolution differs from current display mode")
    except ValueError as error:
        issue("invalid_touch_cells", str(error))
    for axis in ("X", "Y"):
        match = re.search(r"ABS_MT_POSITION_" + axis + r"\s*:.*?min (\d+), max (\d+)", text("touch_capabilities"))
        if match:
            facts[f"touch_runtime_{axis.lower()}_range"] = list(map(int, match.groups()))
    # These MediaTek fields are vendor data, not standardized DT reg cells.
    # Retain bytes; do not invent an endianness or a boot contract.
    if "/chosen/atag,videolfb-fb_base_l" in dt:
        issue("vendor_framebuffer_handoff_unverified", "Framebuffer handoff needs a validated layout and comparison with runtime allocation")
    sectors = text("mmc_sectors").strip()
    if sectors.isdigit():
        facts["reported_mmc_bytes"] = int(sectors) * 512
    else:
        facts["reported_mmc_bytes"] = None
        issue("storage_capacity_unverified", "Controller capacity is not readable through this unprivileged session")
    return {"derived_observations": facts, "inconsistencies_and_gaps": issues,
            "hardware_authenticated": False, "bootable_profile": False,
            "reason": "All observations are mediated by the installed kernel. Boot ABI, reserved allocations and recovery remain unverified."}


class Adb:
    def __init__(self, executable, serial=None):
        result = subprocess.run([executable, "devices", "-l"], capture_output=True, text=True, timeout=15)
        if result.returncode:
            raise RuntimeError("Cannot reach the host ADB server: " + clean(result.stderr).strip()[:512])
        devices = []
        for line in result.stdout.splitlines():
            fields = line.split()
            if len(fields) < 2 or fields[1] != "device" or not any(f.startswith("usb:") for f in fields[2:]):
                continue
            if serial is not None and fields[0] != serial:
                continue
            transports = [f.split(":", 1)[1] for f in fields[2:] if f.startswith("transport_id:")]
            if len(transports) == 1 and transports[0].isdigit():
                devices.append(transports[0])
        if len(devices) != 1:
            raise RuntimeError("Expected one authorized USB device. Authorize USB debugging, or select it with --serial.")
        self.prefix = [executable, "-t", devices[0]]

    def shell(self, command):
        result = subprocess.run(self.prefix + ["shell", command], capture_output=True, text=True, timeout=15)
        return {"returncode": result.returncode, "stdout": clean(result.stdout)[:32768], "stderr": clean(result.stderr)[:1024]}

    def blob(self, path):
        if (not path.startswith(DT_ROOT + "/")
                or not re.fullmatch(r"[A-Za-z0-9_/#.,@+-]+", path)
                or any(part in (".", "..") for part in path.split("/"))):
            raise ValueError("unexpected device-tree path")
        # Shell v2 with no PTY preserves binary bytes and reports remote status;
        # legacy exec-out can return success for a failed remote read.
        result = subprocess.run(self.prefix + ["shell", "-T", "head", "-c", "4097", path], capture_output=True, timeout=10)
        if result.returncode or len(result.stdout) > 4096:
            return None
        return result.stdout.hex()


def collect(adb):
    properties = {}
    for name in PROPERTIES:
        result = adb.shell("getprop " + name)
        properties[name] = result["stdout"].strip() if result["returncode"] == 0 else None
    probes = {name: adb.shell(command) for name, command in PROBES.items()}
    nodes = list(DT_NODES)
    for parent, pattern in [("reserved-memory", r"[A-Za-z0-9_,.@+-]+"), ("cpus", r"cpu@[0-9a-fA-F]+")]:
        entries = adb.shell("ls -1 " + DT_ROOT + "/" + parent)
        for name in entries["stdout"].splitlines():
            if name not in (".", "..") and re.fullmatch(pattern, name):
                nodes.append(parent + "/" + name)
                if len(nodes) > 128:
                    raise ValueError("device-tree inventory exceeds the 128-node limit")
    dt = {}
    for node in nodes:
        entries = adb.shell("ls -1 " + DT_ROOT + "/" + node)
        if entries["returncode"] != 0:
            continue
        available = set(entries["stdout"].splitlines())
        for name in DT_PROPERTIES:
            if name not in available:
                continue
            path = "/" + "/".join(part for part in (node, name) if part)
            value = adb.blob(DT_ROOT + path)
            if value is not None:
                dt[path] = value
    for name in CHOSEN_PROPERTIES:
        value = adb.blob(DT_ROOT + "/chosen/" + name)
        if value is not None:
            dt["/chosen/" + name] = value
    return {"schema_version": 1, "collected_at_utc": datetime.now(timezone.utc).isoformat(),
            "collection": "read-only USB, no root, no device writes; serial and private contents excluded",
            "untrusted_properties": properties, "probes": probes, "device_tree_hex": dt,
            "assessment": analyze(probes, dt)}


def render_report(report):
    lines = ["GEN OS — hardware evidence, not vendor specifications",
             "All evidence is mediated by the installed OS; no hardware attestation performed.",
             "No physical boot image or safe load address is inferred.", "", "UNTRUSTED DECLARATIONS"]
    lines += [f"{key}={value or '(not reported)'}" for key, value in report["untrusted_properties"].items()]
    lines += ["", "CROSS-CHECKED OBSERVATIONS"]
    lines += [f"{key}={json.dumps(value, ensure_ascii=False)}" for key, value in report["assessment"]["derived_observations"].items()]
    lines += ["", "INCONSISTENCIES AND MISSING EVIDENCE"]
    lines += [f"{item['code']}: {item['detail']}" for item in report["assessment"]["inconsistencies_and_gaps"]]
    lines += ["", "hardware_authenticated=false", "bootable_profile=false"]
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", help="select one authorized USB device; serial is not saved")
    parser.add_argument("--output", default="artifacts/tablet-report.txt")
    options = parser.parse_args()
    if Path(options.output).suffix != ".txt":
        raise SystemExit("--output must end in .txt; its .json sibling stores the evidence")
    executable = shutil.which("adb")
    if not executable:
        raise SystemExit("ADB absent; this optional host diagnostic is not part of the OS image.")
    try:
        report = collect(Adb(executable, options.serial))
    except (RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
        raise SystemExit(str(error)) from error
    output = Path(options.output)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.with_suffix(".json").write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
    text = render_report(report)
    output.write_text(text)
    print(text, end="")
    print(f"Saved: {output} and {output.with_suffix('.json')}")
