"""Named, read-only discovery adapters. No root, reboot, flash or erase API.

ADB metadata is batched into one framed transaction. The complete DTB is read
separately, replacing hundreds of board-specific per-property shell requests.
"""
import re
import json
from pathlib import Path
import os
import selectors
import shutil
import subprocess
import time

from ..evidence import Adb, PROPERTIES
from . import dtb


def bounded(command, *, input_data=b"", maximum=65536, seconds=30):
    if not 1 <= maximum <= dtb.MAX_BYTES or not 1 <= seconds <= 120 or len(input_data) > 32768:
        raise ValueError("Invalid discovery process bounds")
    output, status = bytearray(), "ok"
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as process:
        deadline = time.monotonic() + seconds
        sent = 0
        with selectors.DefaultSelector() as selector:
            selector.register(process.stdout, selectors.EVENT_READ, "output")
            if input_data:
                os.set_blocking(process.stdin.fileno(), False)
                selector.register(process.stdin, selectors.EVENT_WRITE, "input")
            else:
                process.stdin.close()
            while selector.get_map():
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    status = "timeout"
                    break
                for key, _ in selector.select(min(remaining, 0.25)):
                    if key.data == "input":
                        try:
                            sent += os.write(key.fileobj.fileno(), input_data[sent:sent + 4096])
                        except BrokenPipeError:
                            status = "failed"
                            sent = len(input_data)
                        if sent == len(input_data):
                            selector.unregister(key.fileobj)
                            key.fileobj.close()
                        continue
                    chunk = os.read(key.fileobj.fileno(), min(65536, maximum + 1 - len(output)))
                    if not chunk:
                        selector.unregister(key.fileobj)
                    else:
                        output.extend(chunk)
                        if len(output) > maximum:
                            status = "oversized"
                            break
                if status != "ok":
                    break
        if status != "ok":
            process.kill()
        try:
            code = process.wait(timeout=max(0.1, deadline - time.monotonic()) if status == "ok" else 5)
        except subprocess.TimeoutExpired:
            status = "timeout"
            process.kill()
            code = process.wait(timeout=5)
        if status == "ok" and code:
            status = "unavailable"
    return {"status": status, "returncode": code, "data": bytes(output[:maximum])}


def file_command(path, size=8192):
    if not re.fullmatch(r"/[A-Za-z0-9_/.+-]+", path) or ".." in path.split("/"):
        raise ValueError("Invalid built-in discovery path")
    return f"test -r {path} && head -c {size} {path}"


def attributes_command(patterns, attributes, limit):
    """Built-in sysfs reads only; skip unmatched globs rather than invent data."""
    for value in (*patterns, *attributes):
        if not re.fullmatch(r"[A-Za-z0-9_/*.+-]+", value) or ".." in value.split("/"):
            raise ValueError("Invalid built-in sysfs probe")
    return ("for _ogen_path in " + " ".join(patterns) + "; do "
            'test -d "$_ogen_path" || continue; printf \'%s\\n\' "$_ogen_path"; '
            "for _ogen_attr in " + " ".join(attributes) + "; do "
            'if test -r "$_ogen_path/$_ogen_attr"; then printf \'%s=\' "$_ogen_attr"; '
            f'head -c {limit} "$_ogen_path/$_ogen_attr"; printf \'\\n\'; fi; done; done '
            f"| head -c {limit}")


def mmc_debug_command(attribute):
    """Up to four readable host/card debug files, without mounting or rooting.

    Missing debugfs/permissions are unavailable, rather than a successful empty
    capture. Paths and operations are built in; a device cannot supply a glob.
    """
    patterns={'ios':'/sys/kernel/debug/mmc*',
              'ext_csd':'/sys/kernel/debug/mmc*/mmc*:*'}
    if attribute not in patterns:raise ValueError('Unknown built-in MMC debug attribute')
    return ('_ogen_mmc_count=0; _ogen_mmc_error=0; for _ogen_mmc in '+patterns[attribute]+'; do '
            'test "$_ogen_mmc_count" -lt 4 || break; '
            f'test -r "$_ogen_mmc/{attribute}" || continue; '
            f'printf \'%s\\n\' "$_ogen_mmc/{attribute}"; '
            f'head -c 2048 "$_ogen_mmc/{attribute}" || _ogen_mmc_error=1; printf \'\\n\'; '
            '_ogen_mmc_count=$((_ogen_mmc_count+1)); done; '
            'test "$_ogen_mmc_count" -gt 0 && test "$_ogen_mmc_error" -eq 0')


def filesystem_config_command(patterns=("/etc/fstab", "/fstab.*", "/vendor/etc/fstab*",
                                        "/odm/etc/fstab*", "/system/etc/fstab*")):
    """At most eight files, 7680 bytes each; the whole field stays below 64 KiB.

    A capped file, excess file or read failure makes this source incomplete.
    Only trusted built-in patterns enter the shell; none come from a device.
    """
    if not 1 <= len(patterns) <= 8 or any(not re.fullmatch(r"/[A-Za-z0-9_/*.+-]+", p)
                                          or ".." in p.split("/") for p in patterns):
        raise ValueError("Invalid built-in filesystem probe")
    return ('LC_ALL=C; export LC_ALL; _ogen_fs_count=0; _ogen_fs_error=0; for _ogen_fs in '
            + " ".join(patterns) + '; do '
            'test -f "$_ogen_fs" && test -r "$_ogen_fs" || continue; '
            'if test "$_ogen_fs_count" -ge 8 || test "${#_ogen_fs}" -gt 256; then _ogen_fs_error=1; break; fi; '
            '_ogen_fs_data="$(head -c 7680 "$_ogen_fs"; _ogen_fs_code=$?; printf OGEN_FS_END; exit "$_ogen_fs_code")" || _ogen_fs_error=1; '
            '_ogen_fs_data="${_ogen_fs_data%OGEN_FS_END}"; '
            'test "${#_ogen_fs_data}" -lt 7680 || _ogen_fs_error=1; '
            'printf \'%s\\n%s\\n\' "$_ogen_fs" "$_ogen_fs_data"; '
            '_ogen_fs_count=$((_ogen_fs_count+1)); done; '
            'test "$_ogen_fs_count" -gt 0 && test "$_ogen_fs_error" -eq 0')


TEXT_PROBES = {
    "boot_id": file_command("/proc/sys/kernel/random/boot_id", 128),
    "identity": "id",
    "architecture": "uname -m",
    "cpuinfo": "sed -n '/^processor[[:space:]]*:/p; /^CPU implementer[[:space:]]*:/p; /^CPU architecture[[:space:]]*:/p; /^CPU part[[:space:]]*:/p; /^CPU revision[[:space:]]*:/p; /^Features[[:space:]]*:/p' /proc/cpuinfo",
    "cpu_present": file_command("/sys/devices/system/cpu/present", 128),
    "page_size": "getconf PAGE_SIZE",
    "memtotal": "head -n 1 /proc/meminfo",
    "memory_zones": "sed -n '/^Node /p; /present /p; /managed /p; /start_pfn/p' /proc/zoneinfo",
    "display_size": "wm size",
    "fb_modes": file_command("/sys/class/graphics/fb0/modes"),
    "fb_stride": file_command("/sys/class/graphics/fb0/stride", 128),
    "fb_bpp": file_command("/sys/class/graphics/fb0/bits_per_pixel", 128),
    "mmc_sectors": file_command("/sys/block/mmcblk0/size", 128),
    "mmc_bus_state": mmc_debug_command('ios'),
    "mmc_card_config": mmc_debug_command('ext_csd'),
    "mounted_filesystems": file_command('/proc/self/mountinfo', 32768),
    "filesystem_config": filesystem_config_command(),
    "partition_names": "ls -1 /dev/block/by-name",
    "input_capabilities": "getevent -lp 2>/dev/null | head -c 16384",
    "driver_bindings": "for _ogen_node in /sys/bus/*/devices/*; do if test -L \"$_ogen_node/driver\"; then _ogen_driver=$(readlink \"$_ogen_node/driver\"); _ogen_of=$(readlink -f \"$_ogen_node/of_node\"); printf '%s\\t%s\\t%s\\n' \"$_ogen_node\" \"$_ogen_driver\" \"$_ogen_of\"; fi; done | head -c 65536",
    "kernel_release": "uname -r",
    "regulator_state": file_command("/sys/kernel/debug/regulator/regulator_summary", 32768),
    "clock_state": file_command("/sys/kernel/debug/clk/clk_summary", 65536),
    "gpio_state": file_command("/sys/kernel/debug/gpio", 16384),
    "interrupt_state": file_command("/proc/interrupts", 16384),
    "pinmux_state": "for _ogen_path in /sys/kernel/debug/pinctrl/*/pinmux-pins; do if test -r \"$_ogen_path\"; then printf '%s\\n' \"$_ogen_path\"; head -c 65536 \"$_ogen_path\"; fi; done | head -c 65536",
    "pinconf_state": "for _ogen_path in /sys/kernel/debug/pinctrl/*/pinconf-pins; do if test -r \"$_ogen_path\"; then printf '%s\\n' \"$_ogen_path\"; head -c 32768 \"$_ogen_path\"; fi; done | head -c 32768",
    "pin_register_state": "for _ogen_path in /sys/bus/platform/devices/*/mt_gpio; do if test -r \"$_ogen_path\"; then printf '%s\\n' \"$_ogen_path\"; head -c 65536 \"$_ogen_path\"; fi; done | head -c 65536",
    "pin_function_state": "for _ogen_path in /sys/kernel/debug/pinctrl/*/pinmux-functions; do if test -r \"$_ogen_path\"; then printf '%s\\n' \"$_ogen_path\"; head -c 32768 \"$_ogen_path\"; fi; done | head -c 32768",
    "iomem": file_command("/proc/iomem",32768),
    "boot_arguments": file_command("/proc/cmdline",16384),
    "power_supplies": attributes_command(("/sys/class/power_supply/*",),
                                          ("type", "status", "capacity", "voltage_now", "current_now", "temp"), 16384),
    "thermal_state": attributes_command(("/sys/class/thermal/thermal_zone*",), ("type", "temp", "mode"), 16384),
    "storage_controllers": attributes_command(("/sys/block/mmcblk*/device", "/sys/block/sd*/device", "/sys/block/nvme*/device"),
                                               ("type", "name", "manfid", "fwrev", "hwrev", "vendor", "model", "rev"), 16384),
    "block_topology": attributes_command(("/sys/class/block/*",),
                                         ("dev", "size", "start", "partition", "queue/logical_block_size", "queue/physical_block_size"), 32768),
    "display_topology": attributes_command(("/sys/class/drm/*", "/sys/class/graphics/*", "/sys/class/backlight/*"),
                                           ("status", "modes", "enabled", "name", "virtual_size", "max_brightness"), 16384),
    "gpu_renderer": "dumpsys SurfaceFlinger 2>/dev/null | grep -iE 'GLES:|EGL implementation' | head -c 8192",
    "gpu_identity": attributes_command(("/sys/class/misc/mali0/device", "/sys/class/misc/mali/device", "/sys/class/drm/card*/device", "/sys/class/kgsl/kgsl-3d0"),
                                        ("gpu_id", "gpu_model", "uevent", "coherency_features", "available_frequencies"), 16384),
    "gpu_power": attributes_command(("/sys/class/devfreq/*",), ("name", "available_frequencies", "cur_freq", "governor"), 16384),
    "network_drivers": "for _ogen_path in /sys/class/net/*; do if test -L \"$_ogen_path/device/driver\"; then printf '%s ' \"$_ogen_path\"; readlink \"$_ogen_path/device/driver\"; fi; done | head -c 8192",
    "audio_devices": file_command("/proc/asound/cards",8192),
    "video_devices": "for _ogen_path in /sys/class/video4linux/*/name; do test ! -r \"$_ogen_path\" || head -c 256 \"$_ogen_path\"; done | head -c 8192",
    "sensor_devices": "for _ogen_path in /sys/bus/iio/devices/*/name; do test ! -r \"$_ogen_path\" || head -c 256 \"$_ogen_path\"; done | head -c 8192",
    "usb_device_roles": "for _ogen_path in /sys/class/dual_role_usb/*/mode /sys/class/typec/*/data_role /sys/class/typec/*/power_role; do if test -r \"$_ogen_path\"; then printf '%s ' \"$_ogen_path\"; head -c 128 \"$_ogen_path\"; fi; done | head -c 8192",
    "firmware_inventory": "for _ogen_path in /vendor/firmware /vendor/firmware_mnt /lib/firmware; do if test -d \"$_ogen_path\"; then printf '%s\\n' \"$_ogen_path\"; ls -1 \"$_ogen_path\"; fi; done | head -c 16384",
    "security_state": "getenforce; test ! -r /sys/kernel/security/lockdown || head -c 128 /sys/kernel/security/lockdown",
    "hardware_boot_log": "dmesg | grep -iE 'i2c|spi|mmc|ufs|pinctrl|regulator|clock|gic|psci|iommu|smmu|drm|framebuffer|panel|touch|watchdog|pwrap|pmic|thermal|gpu|mali|mfg' | head -c 32768",
}
for _index, _name in enumerate(PROPERTIES):
    TEXT_PROBES[f"property{_index}"] = "getprop " + _name
for _partition in ("boot", "recovery", "dtbo", "lk"):
    TEXT_PROBES[f"{_partition}_bytes"] = "blockdev --getsize64 /dev/block/by-name/" + _partition
    TEXT_PROBES[f"{_partition}_sha256"] = "sha256sum /dev/block/by-name/" + _partition
for _partition in ("boot", "recovery"):
    TEXT_PROBES[f"{_partition}_header_hex"] = (
        f"test -r /dev/block/by-name/{_partition} && head -c 1660 /dev/block/by-name/{_partition} | od -An -v -tx1 | tr -d ' \\n'")


# Reaching a limit is conservatively reported as partial; it is never silently
# counted as a complete observation. These caps are also used by offline replay.
TEXT_LIMITS = {
    "gpu_renderer": 8192, "gpu_identity": 16384, "gpu_power": 16384,
    "boot_id": 128, "cpu_present": 128, "page_size": 128, "fb_stride": 128,
    "fb_bpp": 128, "mmc_sectors": 128, "fb_modes": 8192,
    "mmc_bus_state": 16384, "mmc_card_config": 16384,
    "mounted_filesystems": 32768, "filesystem_config": 65536,
    "input_capabilities": 16384, "driver_bindings": 65536, "regulator_state": 32768,
    "clock_state": 65536, "gpio_state": 16384, "interrupt_state": 16384,
    "pinmux_state": 65536, "pinconf_state": 32768, "iomem": 32768,
    "pin_register_state": 65536, "pin_function_state": 32768,
    "boot_arguments": 16384, "power_supplies": 16384, "thermal_state": 16384,
    "storage_controllers": 16384, "block_topology": 32768, "display_topology": 16384,
    "network_drivers": 8192, "audio_devices": 8192, "video_devices": 8192,
    "sensor_devices": 8192, "usb_device_roles": 8192, "firmware_inventory": 16384,
    "hardware_boot_log": 32768,
}


def batch_script():
    parts = []
    for key, command in TEXT_PROBES.items():
        # A suffix prevents command substitution from trimming newlines at a
        # size cap. Preserve the command's exit code before adding that suffix.
        parts.append(f"_ogen_value=\"$(\n{{\n{command}\n}} 2>/dev/null\n"
                     "_ogen_exit=$?\nprintf OGEN_SURVEY_END\nexit \"$_ogen_exit\"\n)\"\n"
                     "_ogen_code=$?\n_ogen_value=\"${_ogen_value%OGEN_SURVEY_END}\"\n"
                     f"printf 'OGEN_SURVEY_1 {key} %s ' \"$_ogen_code\"\n"
                     "printf '%s' \"$_ogen_value\" | od -An -v -tx1 | tr -d ' \\n'\n"
                     "printf '\\n'\n")
    return "".join(parts).encode("ascii")


def decode_batch(data, *, expected=None):
    if len(data) > 1024**2:
        raise ValueError("Discovery batch exceeds its bounds")
    result = {}
    for line in data.decode("ascii").splitlines():
        match = re.fullmatch(r"OGEN_SURVEY_1 ([a-z][a-z0-9_]*) ([0-9]{1,3}) ([0-9a-f]*)", line)
        if match is None or match[1] not in TEXT_PROBES or match[1] in result or len(match[3]) % 2:
            raise ValueError("Malformed, unknown or duplicate discovery frame")
        value = bytes.fromhex(match[3])
        if len(value) > 65536:
            raise ValueError("Discovery text field exceeds its bounds")
        result[match[1]] = {"returncode": int(match[2]), "value": value.decode("utf-8", errors="replace")}
    required = set(expected) if expected is not None else {"boot_id", "identity", "architecture", "cpuinfo", "memtotal"}
    if not required <= set(result):
        raise ValueError("Incomplete discovery batch")
    return result


def enumerate_usb():
    result = []
    for tool, adapter in (("adb", "adb-usb"), ("fastboot", "fastboot-usb")):
        executable = shutil.which(tool)
        if not executable:
            continue
        response = bounded([executable, "devices", "-l"], maximum=16384, seconds=15)
        if response["status"] != "ok":
            raise RuntimeError("Cannot enumerate " + adapter)
        for line in response["data"].decode("utf-8", errors="replace").splitlines():
            fields = line.split()
            if (len(fields) >= 2 and fields[1] in ("device", "fastboot", "unauthorized", "offline")
                    and any(field.startswith("usb:") for field in fields[2:])):
                result.append({"adapter": adapter, "serial": fields[0], "state": fields[1]})
    # Serial numbers are runtime selectors only. Never put this result in a bundle.
    return result


def inventory(root=Path("/sys/bus/usb/devices"), *, include_transports=True):
    """Show unknown USB modes too, without reading serial/product strings."""
    devices = []
    for path in sorted(root.iterdir())[:256]:
        try:
            vendor = (path / "idVendor").read_text().strip()
            product = (path / "idProduct").read_text().strip()
            device_class = (path / "bDeviceClass").read_text().strip()
        except OSError:
            continue
        if (not re.fullmatch(r"[0-9a-fA-F]{4}", vendor) or not re.fullmatch(r"[0-9a-fA-F]{4}", product)
                or not re.fullmatch(r"[0-9a-fA-F]{2}", device_class)):
            continue
        interfaces = []
        for interface in sorted(root.glob(path.name + ":*"))[:32]:
            try:
                values = [(interface / name).read_text().strip() for name in
                          ("bInterfaceClass", "bInterfaceSubClass", "bInterfaceProtocol")]
                if all(re.fullmatch(r"[0-9a-fA-F]{2}", value) for value in values):
                    interfaces.append(dict(zip(("class", "subclass", "protocol"), values)))
            except OSError:
                pass
        devices.append({"usb_path": path.name, "vendor_id": vendor, "product_id": product,
                        "device_class": device_class, "interfaces": interfaces,
                        "descriptor_claims_only": True})
    return {"transports": enumerate_usb() if include_transports else [], "usb_devices": devices,
            "available_read_adapters": ["adb-usb", "fastboot-usb", "usb-descriptors"],
            "unknown_protocol_policy": "Expose descriptors and request a protocol-specific adapter; no active boot/reset/flash guessing"}


def capture_usb(usb_path, root=Path("/sys/bus/usb/devices")):
    """Passive descriptors for an explicitly selected, otherwise unknown device."""
    if not isinstance(usb_path,str) or not re.fullmatch(r"[0-9]+-[0-9]+(?:\.[0-9]+)*",usb_path):
        raise ValueError("Select a physical USB path, never an interface or arbitrary file")
    candidates=inventory(root, include_transports=False)["usb_devices"]
    selected=next((item for item in candidates if item["usb_path"]==usb_path),None)
    if selected is None:raise ValueError("Selected USB path is absent")
    selected={key:value for key,value in selected.items() if key!='usb_path'}
    metadata=json.dumps(selected,sort_keys=True).encode()
    records={"usb_metadata":{"data":metadata,"status":"ok","source":"usb-descriptor"}}
    from .bundle import read
    try:
        descriptors=read(root/usb_path/"descriptors",65536)
        records["usb_binary"]={"data":descriptors,"status":"ok","source":"usb-descriptor"}
    except (OSError,ValueError):
        records["usb_binary"]={"data":b"","status":"unavailable","source":"usb-descriptor"}
    return records


def capture(adapter, serial):
    if not isinstance(serial, str) or not 1 <= len(serial) <= 128:
        raise ValueError("Select one explicit USB serial for discovery")
    if adapter == "adb-usb":
        executable = shutil.which("adb")
        if not executable:
            raise RuntimeError("ADB absent on the host")
        selected = Adb(executable, serial)
        metadata = bounded(selected.prefix + ["shell", "-T", "sh", "-s"], input_data=batch_script(),
                           maximum=1024**2, seconds=90)
        if metadata["status"] == "ok":
            try:
                decode_batch(metadata["data"], expected=TEXT_PROBES)
            except (ValueError, UnicodeError):
                # Preserve the failed source privately and still obtain the
                # independent FDT/configuration. Never bless partial framing.
                metadata["status"] = "failed"
        tree = bounded(selected.prefix + ["shell", "-T", "head", "-c", str(dtb.MAX_BYTES + 1), "/sys/firmware/fdt"],
                       maximum=dtb.MAX_BYTES, seconds=15)
        config = bounded(selected.prefix + ["shell", "-T", "head", "-c", "262145", "/proc/config.gz"],
                         maximum=262144, seconds=10)
        end = bounded(selected.prefix + ["shell", "-T", "head", "-c", "128", "/proc/sys/kernel/random/boot_id"],
                      maximum=256, seconds=10)
        records = {"metadata": metadata, "fdt": tree, "boot_id_after": end, "kernel_config": config}
        source = "installed-os"
    elif adapter == "fastboot-usb":
        if {"adapter": adapter, "serial": serial, "state": "fastboot"} not in enumerate_usb():
            raise RuntimeError("Selected USB Fastboot transport is absent")
        executable = shutil.which("fastboot")
        records = {key.replace(":", "_").replace("-", "_"): bounded(
            [executable, "-s", serial, "getvar", key], maximum=4096, seconds=8)
            for key in ("version-bootloader", "product", "is-userspace", "unlocked", "secure", "current-slot",
                        "max-download-size", "partition-size:boot", "partition-size:recovery", "partition-size:dtbo")}
        source = "bootloader"
    else:
        raise ValueError("No read-only discovery adapter for this transport")
    return {key: {**record, "source": source} for key, record in records.items()}
