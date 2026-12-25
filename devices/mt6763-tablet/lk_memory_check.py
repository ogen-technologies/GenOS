#!/usr/bin/env python3
"""Execute this board's unmodified LK kernel/DTB/ramdisk reservation requests.

Only offline host execution. The allocator is explicitly stubbed: the original
function's call ABI and its returned-address assertions execute ARM instructions.
An optional captured LK log corroborates actual allocations, not current free RAM.
"""
import argparse
import json
from pathlib import Path
import re
import struct
import sys

import port
import ram_image

BASE = 0x56000000
HEADER = 0x60000000
EXIT = 0x563e0000
EXPECTED = {
    "dtb_kernel_addr_mb": (0x54000000, 0x80000, 0x80000, 1),
    "kernel_addr_mb": (0x40080000, 0xc800000, 0x1000, 0),
    "ramdisk_addr_mb": (0x55000000, 0x1000000, 0x1000, 0),
}


def execute(lk, header, *, fail_allocation=None):
    if ram_image.sha256(lk) != ram_image.LK_SHA256:
        raise ValueError("Exact inspected private LK required")
    if len(header) != 2048 or header[:8] != b"ANDROID!":
        raise ValueError("Exact bounded legacy boot header required")
    sys.path.insert(0, str(port.ROOT / ".tools" / "t40-analysis"))
    from unicorn import Uc, UcError, UC_ARCH_ARM, UC_MODE_THUMB, UC_HOOK_CODE
    from unicorn.arm_const import UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_SP, UC_ARM_REG_LR, UC_ARM_REG_PC
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
    cpu.mem_map(BASE, 0x400000)
    cpu.mem_map(HEADER, 0x10000)
    cpu.mem_write(BASE, lk[512:])
    cpu.mem_write(HEADER, header)
    cpu.reg_write(UC_ARM_REG_R0, HEADER)
    cpu.reg_write(UC_ARM_REG_SP, 0x563f0000)
    cpu.reg_write(UC_ARM_REG_LR, EXIT | 1)
    report = {"schema": 1, "device": "mt6763-tablet", "kind": "private-LK-memory-contract-model",
              "lk_sha256": ram_image.sha256(lk), "header_sha256": ram_image.sha256(header),
              "allocator_stubbed": True, "device_mutations": False,
              "native_tablet_execution_confirmed": False, "requests": []}

    def value(reg):
        return cpu.reg_read(reg)

    def step(_cpu, address, _size, _data):
        if address == 0x56045578:
            stack = struct.unpack("<6I", bytes(cpu.mem_read(value(UC_ARM_REG_SP), 24)))
            size = value(UC_ARM_REG_R2) | (value(UC_ARM_REG_R3) << 32)
            alignment = stack[0] | (stack[1] << 32)
            limit = stack[2] | (stack[3] << 32)
            name = bytes(cpu.mem_read(stack[5], 64)).split(b"\0", 1)[0].decode("ascii")
            if (name not in EXPECTED or len(report["requests"]) >= 3 or size > limit
                    or not alignment or alignment & (alignment - 1)):
                raise ValueError("Unexpected firmware allocation ABI")
            requested_base = limit - size
            returned_base = 0 if name == fail_allocation else requested_base
            report["requests"].append({"name": name, "start": requested_base, "size": size,
                                       "alignment": alignment, "mapping": stack[4],
                                       "stubbed_return": returned_base})
            cpu.reg_write(UC_ARM_REG_R0, returned_base)
            cpu.reg_write(UC_ARM_REG_R1, 0)
            cpu.reg_write(UC_ARM_REG_PC, value(UC_ARM_REG_LR))
        elif address == 0x5603f92c:
            report["stopped_at"] = "firmware_assertion"
            cpu.emu_stop()
        elif address in (0x56022f40, 0x5603f848):
            # Logging and boot-mode query on the original assertion path only.
            cpu.reg_write(UC_ARM_REG_R0, 0)
            cpu.reg_write(UC_ARM_REG_PC, value(UC_ARM_REG_LR))

    cpu.hook_add(UC_HOOK_CODE, step)
    try:
        cpu.emu_start(0x560253a9, EXIT, timeout=2_000_000, count=10_000)
    except UcError as error:
        report["emulation_error"] = str(error)
    report.setdefault("stopped_at", "returned" if value(UC_ARM_REG_PC) == EXIT else "incomplete")
    report["contract_passed"] = (report["stopped_at"] == "returned" and len(report["requests"]) == 3
        and {r["name"] for r in report["requests"]} == set(EXPECTED)
        and all((r["start"], r["size"], r["alignment"], r["mapping"]) == EXPECTED[r["name"]]
                and r["stubbed_return"] == r["start"] for r in report["requests"]))
    return report


def corroborate(text):
    if len(text) > 2 * 1024 * 1024:
        raise ValueError("LK log exceeds its bound")
    found = {key: set() for key in EXPECTED}
    pattern = r"mblock_reserve-R\[[0-9]+\]\.start:\s*0x([0-9a-fA-F]+),\s*sz:\s*0x([0-9a-fA-F]+)\s+map:\s*([01])\s+name:\s*([a-z_]+)"
    for match in re.finditer(pattern, text):
        start, size, mapping, name = match.groups()
        if name in found:
            found[name].add((int(start, 16), int(size, 16), int(mapping)))
    return {name: values == {(expected[0], expected[1], expected[3])}
            for name, expected in EXPECTED.items() for values in (found[name],)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lk", required=True, type=Path)
    parser.add_argument("--boot-image", required=True, type=Path)
    parser.add_argument("--lk-log", type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    contract = ram_image.profile()
    # Bind the model to an exact saved boot image, never a spoofed model name.
    raw = ram_image.read_bounded(args.boot_image, contract.boot_partition_bytes)
    if len(raw) != contract.boot_partition_bytes or ram_image.sha256(raw) != contract.stock_boot_sha256:
        parser.error("Exact original boot snapshot required")
    lk = ram_image.read_bounded(args.lk, 2 * 1024 * 1024)
    report = execute(lk, raw[:2048])
    rejected = execute(lk, raw[:2048], fail_allocation="kernel_addr_mb")
    report["missing_kernel_allocation_asserts"] = rejected["stopped_at"] == "firmware_assertion"
    if args.lk_log:
        log = ram_image.read_bounded(args.lk_log, 2 * 1024 * 1024)
        report["captured_log_allocations_match"] = corroborate(log.decode("utf-8", errors="replace"))
    if not report["contract_passed"] or not report["missing_kernel_allocation_asserts"]:
        parser.error("Unverified firmware memory contract")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print("LK memory requests verified offline; allocator stubbed; production BSP unavailable")


if __name__ == "__main__":
    main()
