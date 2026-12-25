"""Board-owned boot contracts for diagnostics, independent of OS releases."""
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import re

from .catalog import repository_file


def digest(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


@dataclass(frozen=True)
class ProbeProfile:
    device: str
    bootloader_version: str
    boot_partition_bytes: int
    stock_boot_sha256: str
    board_dtb_sha256: str
    load_address: int
    maximum_memory_bytes: int
    maximum_transfer_bytes: int
    firmware_command_line: str
    recovery_partition_bytes: int
    stock_recovery_sha256: str
    recovery_dtbo_sha256: str
    recovery_command: tuple[str, ...]
    trace_parameters: tuple[tuple[str, int], ...]
    minimum_kernel_bytes: int = 0
    trace_reset_seconds: int = 0

    @classmethod
    def load(cls, device):
        data = json.loads(repository_file(f"devices/{device.id}/probe.json").read_text())
        if (data.get("schema") != 1 or data.get("device") != device.id
                or data.get("adapter") != "fastboot-temporary"
                or data.get("persistent_writes") is not False):
            raise ValueError("Invalid diagnostic BSP contract")
        try:
            recovery = data["recovery_trial"]
            profile = cls(device.id, data["bootloader_version"], data["boot_partition_bytes"],
                          data["stock_boot_sha256"], data["board_dtb_sha256"], data["probe_load_address"],
                          data["maximum_memory_bytes"], data["maximum_transfer_bytes"],
                          data["firmware_command_line"], recovery["partition_bytes"],
                          recovery["stock_sha256"], recovery["dtbo_sha256"], tuple(recovery["reboot_command"]),
                          tuple(sorted(data.get("ram_trace_parameters", {}).items())),
                          data.get("minimum_kernel_bytes", 0), data.get("trace_reset_seconds", 0))
        except (KeyError, TypeError, AttributeError) as error:
            raise ValueError("Incomplete diagnostic BSP contract") from error
        for value in (profile.stock_boot_sha256, profile.stock_recovery_sha256,
                      profile.board_dtb_sha256, profile.recovery_dtbo_sha256):
            if not isinstance(value, str) or not re.fullmatch(r"[a-f0-9]{64}", value):
                raise ValueError("Invalid BSP checksum")
        for size in (profile.boot_partition_bytes, profile.recovery_partition_bytes,
                     profile.maximum_transfer_bytes):
            if type(size) is not int or not 4096 <= size <= 128 * 1024**2 or size % 2048:
                raise ValueError("Invalid diagnostic partition/transfer bound")
        if (type(profile.load_address) is not int or not 0x40000000 <= profile.load_address < 0x100000000
                or profile.load_address % 0x80000 or type(profile.maximum_memory_bytes) is not int
                or not 65536 <= profile.maximum_memory_bytes <= 16 * 1024**2):
            raise ValueError("Invalid native load window")
        if (type(profile.minimum_kernel_bytes) is not int
                or not 0 <= profile.minimum_kernel_bytes <= min(16 * 1024**2, profile.maximum_transfer_bytes)
                or type(profile.trace_reset_seconds) is not int or not 0 <= profile.trace_reset_seconds <= 45):
            raise ValueError("Invalid diagnostic container or timing bound")
        if (not isinstance(profile.firmware_command_line, str)
                or not re.fullmatch(r"[A-Za-z0-9=_, -]{1,511}", profile.firmware_command_line)
                or not isinstance(profile.bootloader_version, str) or not profile.bootloader_version
                or profile.recovery_command not in (("oem", "reboot-recovery"), ("reboot", "recovery"))):
            raise ValueError("Invalid firmware handoff contract")
        if profile.trace_parameters:
            trace = dict(profile.trace_parameters)
            if (set(trace) != {"mem_address", "mem_size", "record_size", "console_size", "ftrace_size", "pmsg_size", "ecc", "mem_type"}
                    or any(type(v) is not int or not 0 <= v <= 0xffffffff for v in trace.values())
                    or trace["ecc"] != 0 or trace["console_size"] < 4096
                    or trace["console_size"] + trace["ftrace_size"] + trace["pmsg_size"] > trace["mem_size"]):
                raise ValueError("Unsupported diagnostic RAM console contract")
        return profile


def require_trace_layout(adb, profile):
    from .inspection import checked_shell
    for name, expected in profile.trace_parameters:
        actual = checked_shell(adb, "/system/bin/cat /sys/module/ramoops/parameters/" + name)
        if not actual.isascii() or not actual.isdigit() or int(actual) != expected:
            raise RuntimeError("Diagnostic RAM layout changed: " + name)
