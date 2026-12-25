#!/usr/bin/env python3
"""Offline execution of the exact private LK fastboot handoff on an ARM CPU.

Host-only diagnostic: no USB, firmware patch, partition or OS dependency.
External allocation, USB, logging and platform services are explicit stubs;
header copies, call ABI and cached-header preconditions execute original code.
This is a constrained model, not a simulation of the complete MT6763 board.
"""
import argparse
import json
from pathlib import Path
import struct
import sys

import port
import ram_image

sys.path.insert(0, str(port.ROOT / ".tools" / "t40-analysis"))
from unicorn import Uc, UcError, UC_ARCH_ARM, UC_MODE_THUMB, UC_HOOK_CODE
from unicorn.arm_const import UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_SP, UC_ARM_REG_LR, UC_ARM_REG_PC

BASE = 0x56000000
ENTRY = 0x5602924c
BOOT_INFO = 0x561cfbfc
CACHED_HEADER = 0x561cfe1c
KERNEL_64 = 0x561ba808
DOWNLOAD = 0x60000000
STACK = 0x563f0000
EXIT = 0x563e0000


def execute(lk, image, *, is_64, cached):
    if ram_image.sha256(lk) != ram_image.LK_SHA256:
        raise ValueError("Exact inspected private LK required")
    ram_image.verify_bytes(image, ram_image.profile())
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
    for start, size in ((0x40000000, 0x400000), (0x54000000, 0x80000),
                        (0x55000000, 0x80000), (BASE, 0x400000),
                        (0x56900000, 0x1000000), (DOWNLOAD, 0x200000)):
        cpu.mem_map(start, size)
    cpu.mem_write(BASE, lk[512:])
    cpu.mem_write(DOWNLOAD, image)
    cpu.mem_write(KERNEL_64, struct.pack("<I", int(is_64)))
    cpu.mem_write(BOOT_INFO + 4, struct.pack("<I", int(cached)))
    if cached:
        cpu.mem_write(CACHED_HEADER, image[:0x670])
    cpu.reg_write(UC_ARM_REG_R1, DOWNLOAD)
    cpu.reg_write(UC_ARM_REG_R2, len(image))
    cpu.reg_write(UC_ARM_REG_SP, STACK)
    cpu.reg_write(UC_ARM_REG_LR, EXIT | 1)
    report = {"kind": "constrained-private-LK-emulation", "is_64bit_flag": is_64,
              "cached_header_initialized_by_test": cached, "calls": [], "usb_acknowledged": False,
              "native_tablet_execution_confirmed": False, "services_stubbed": True}

    def value(reg=UC_ARM_REG_R0):
        return cpu.reg_read(reg)

    def finish(reason):
        report["stopped_at"] = reason
        cpu.emu_stop()

    def returned(result=0):
        cpu.reg_write(UC_ARM_REG_R0, result)
        cpu.reg_write(UC_ARM_REG_PC, value(UC_ARM_REG_LR))

    def copy():
        destination, source, count = (value(reg) for reg in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2))
        if count > ram_image.MAX_IMAGE:
            raise ValueError("Unbounded copy in diagnostic model")
        cpu.mem_write(destination, bytes(cpu.mem_read(source, count)))
        report["calls"].append({"copy_to": hex(destination), "bytes": count})
        returned(destination)

    noops = {0x56040480, 0x5603f848, 0x56022b50, 0x56029894, 0x560009d0,
             0x560009d4, 0x56000990, 0x5601b110, 0x5600de6c, 0x56024f6c,
             0x5600c758, 0x560024a8}

    def step(_cpu, address, _size, _data):
        if address == EXIT:
            finish("handler_returned")
        elif address == 0x5604044c:  # bounded malloc substitute
            returned(0x56300000)
        elif address == 0x56040600:
            copy()
        elif address == 0x56001da4:
            returned(0xc0000000)
        elif address == 0x56029888:
            returned(0x56310000)
        elif address == 0x56000140:
            returned(0)
        elif address == 0x56028554:
            report["usb_acknowledged"] = True
            returned()
        elif address in noops:
            returned()
        elif address == 0x56027030:
            sp = value(UC_ARM_REG_SP)
            report["boot_call"] = {
                "r0": hex(value()), "r1": hex(value(UC_ARM_REG_R1)),
                "r2": hex(value(UC_ARM_REG_R2)), "r3": hex(value(UC_ARM_REG_R3)),
                "stack_0": hex(struct.unpack("<I", bytes(cpu.mem_read(sp, 4)))[0]),
                "cached_header_valid": struct.unpack("<I", bytes(cpu.mem_read(BOOT_INFO + 4, 4)))[0],
            }
        elif address == 0x5603f92c:
            report["assertion_caller"] = hex(value(UC_ARM_REG_R0))
            report["assertion_line"] = value(UC_ARM_REG_R3)
            finish("firmware_assertion")
        elif address == 0x56028388:
            finish("fastboot_rejected_image")
        elif address == 0x56027e44:
            # Do not replace the firmware decompressor with the host decoder:
            # reaching it, with captured arguments, is the test endpoint.
            report["decompression"] = {"source": hex(value()), "destination": hex(value(UC_ARM_REG_R1)),
                                       "bytes": value(UC_ARM_REG_R2)}
            finish("decompression_reached")
        elif address == 0x5602573c:
            finish("firmware_missing_fdt_loop")

    cpu.hook_add(UC_HOOK_CODE, step)
    try:
        cpu.emu_start(ENTRY | 1, EXIT, timeout=5_000_000, count=100_000)
    except UcError as error:
        report["emulation_error"] = str(error)
        report["error_pc"] = hex(value(UC_ARM_REG_PC))
    if "stopped_at" not in report:
        report["stopped_at"] = "emulation_incomplete"
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lk", type=Path, required=True)
    parser.add_argument("--image", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    lk = ram_image.read_bounded(args.lk, 2 * 1024 * 1024)
    _, image, _ = ram_image.validate_artifact(args.image)
    reports = [execute(lk, image, is_64=flag, cached=cached)
               for flag, cached in ((True, False), (True, True), (False, False))]
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps({"schema": 1, "lk_sha256": ram_image.LK_SHA256,
                                      "image_sha256": ram_image.sha256(image), "results": reports}, indent=2) + "\n")
    for report in reports:
        print(json.dumps(report))


if __name__ == "__main__":
    main()
