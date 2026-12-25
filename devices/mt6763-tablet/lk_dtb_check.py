#!/usr/bin/env python3
"""Execute the exact T40 LK DTB discovery code offline, with bounded I/O.

No USB, firmware edits or production dependency. Allocation, partition reads,
logging and boot-mode selection are explicit stubs. Offset arithmetic, reverse
DTB discovery and its size extraction execute the original ARM instructions.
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
from device_support.probe_image import decode_kernel

BASE = 0x56000000
ENTRY = 0x56029e70
HEAP = 0x60000000
STACK = 0x563f0000
EXIT = 0x563e0000
TAGS = 0x54000000
WINDOW = 0x80000


def execute(lk, image, *, partition='recovery'):
    if partition not in ('boot','recovery'):
        raise ValueError('Only the reviewed normal and recovery kernel containers are modeled')
    partition_name=partition.encode('ascii')+b'\0'
    if ram_image.sha256(lk) != ram_image.LK_SHA256:
        raise ValueError("Exact privately inspected LK required")
    info = ram_image.parse_header(image[:1660], len(image))
    if info["page_bytes"] != 2048 or info["declared_tags_address"] != TAGS:
        raise ValueError("Only the inspected legacy layout is supported")
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
    for address, size in ((BASE, 0x400000), (HEAP, 0x100000), (TAGS, WINDOW)):
        cpu.mem_map(address, size)
    cpu.mem_write(BASE, lk[512:])
    cpu.mem_write(0x561ba808, struct.pack("<I", 1))
    cpu.mem_write(HEAP + WINDOW, partition_name)
    cpu.reg_write(UC_ARM_REG_R0, HEAP + WINDOW)
    cpu.reg_write(UC_ARM_REG_SP, STACK)
    cpu.reg_write(UC_ARM_REG_LR, EXIT | 1)
    report = {"kind": "constrained-private-LK-DTB-emulation", "services_stubbed": True,"partition":partition,
              "native_tablet_execution_confirmed": False, "image_sha256": ram_image.sha256(image),
              "kernel_bytes": info["components"]["kernel"]["bytes"], "reads": []}

    def value(reg=UC_ARM_REG_R0):
        return cpu.reg_read(reg)

    def word(address):
        return struct.unpack("<I", bytes(cpu.mem_read(address, 4)))[0]

    def returned(result=0):
        cpu.reg_write(UC_ARM_REG_R0, result & 0xffffffff)
        cpu.reg_write(UC_ARM_REG_PC, value(UC_ARM_REG_LR))

    def finish(reason):
        report["stopped_at"] = reason
        cpu.emu_stop()

    def read(offset, count, destination):
        valid = (0 < count <= WINDOW and 0 <= offset <= len(image)
                 and offset + count <= len(image) and HEAP <= destination <= HEAP + WINDOW - count)
        report["reads"].append({"offset": offset, "bytes": count, "within_image": valid})
        if not valid:
            finish("partition_read_outside_image")
        else:
            cpu.mem_write(destination, image[offset:offset + count])
            returned(count)

    def step(_cpu, address, _size, _data):
        if address == EXIT:
            finish("returned_without_tree")
        elif address == 0x5604044c:
            if value() != WINDOW:
                raise ValueError("Unexpected allocation size")
            returned(HEAP)
        elif address == 0x56040400:  # bounded snprintf of partition name
            if value(UC_ARM_REG_R1) != 16:
                raise ValueError("Unexpected partition-name buffer")
            cpu.mem_write(value(), partition_name)
            returned(len(partition_name)-1)
        elif address == 0x56003bdc:  # partition header read
            read(0, value(UC_ARM_REG_R2), value(UC_ARM_REG_R1))
        elif address == 0x56051c74:  # partition_read(part, u64 offset, dst, size)
            offset = value(UC_ARM_REG_R2) | (value(UC_ARM_REG_R3) << 32)
            read(offset, word(value(UC_ARM_REG_SP) + 4), word(value(UC_ARM_REG_SP)))
        elif address in (0x560253a8, 0x5604bfec, 0x56022b50, 0x56022f40, 0x5603f848, 0x56040480):
            returned()
        elif address == 0x56040600:
            destination, source, count = (value(reg) for reg in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2))
            if not (destination == TAGS and 40 <= count <= WINDOW and HEAP <= source <= HEAP + WINDOW - count):
                raise ValueError("Unbounded or unexpected DTB copy")
            tree = bytes(cpu.mem_read(source, count))
            report["dtb_sha256"] = ram_image.sha256(tree)
            report["dtb_bytes"] = count
            report["dtb_source_alignment"] = source % 8
            finish("exact_tree_copy_reached")

    cpu.hook_add(UC_HOOK_CODE, step)
    try:
        cpu.emu_start(ENTRY | 1, EXIT, timeout=10_000_000, count=4_000_000)
    except UcError as error:
        report["emulation_error"] = str(error)
        report["error_pc"] = hex(value(UC_ARM_REG_PC))
    report.setdefault("stopped_at", "emulation_incomplete")
    return report


def decompress(lk, image, *, native_contract=None):
    """Run LK's actual gzip/inflate code, including its trailing-padding policy."""
    if ram_image.sha256(lk) != ram_image.LK_SHA256:
        raise ValueError("Exact privately inspected LK required")
    contract = native_contract or ram_image.profile()
    if (contract.load_address != 0x40080000 or not 65536 <= contract.maximum_memory_bytes <= 0xc800000
            or contract.maximum_memory_bytes % 4096):
        raise ValueError("Unverified firmware decompression memory window")
    info = ram_image.parse_header(image[:1660], len(image))
    k = info["components"]["kernel"]
    payload = image[k["offset"]:k["offset"] + k["bytes"]]
    raw, dtb = decode_kernel(payload, contract)
    # boot_linux_fdt subtracts the DTB length rounded to a firmware word.
    input_length = len(payload) - ((len(dtb) + 3) & ~3)
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
    scratch=((len(payload)+4095)&~4095)+0x201000
    if scratch>0x2400000:
        raise ValueError("Firmware model input exceeds the bounded scratch arena")
    for start, size in ((BASE, 0x400000), (HEAP, scratch), (contract.load_address, contract.maximum_memory_bytes)):
        cpu.mem_map(start, size)
    cpu.mem_write(BASE, lk[512:])
    cpu.mem_write(HEAP, payload)
    cpu.mem_write(STACK + 0x100, struct.pack("<I", input_length))
    for reg, value in ((UC_ARM_REG_R0, HEAP), (UC_ARM_REG_R1, STACK + 0x100),
                       (UC_ARM_REG_R2, contract.load_address), (UC_ARM_REG_R3, 0xc800000),
                       (UC_ARM_REG_SP, STACK), (UC_ARM_REG_LR, EXIT | 1)):
        cpu.reg_write(reg, value)
    report = {"kind": "private-LK-gzip-execution", "allocation_and_logging_stubbed": True,
              "input_bytes": input_length, "native_tablet_execution_confirmed": False}
    heap_next = HEAP + ((len(payload)+4095)&~4095)+4096

    def returned(result=0):
        cpu.reg_write(UC_ARM_REG_R0, result)
        cpu.reg_write(UC_ARM_REG_PC, cpu.reg_read(UC_ARM_REG_LR))

    def step(_cpu, address, _size, _data):
        nonlocal heap_next
        if address == 0x5604044c:
            size = cpu.reg_read(UC_ARM_REG_R0)
            if not 0 < size <= 0x100000 or heap_next + size > HEAP + scratch:
                raise ValueError("Unbounded firmware decompressor allocation")
            result = heap_next
            heap_next += (size + 15) & ~15
            returned(result)
        elif address in (0x56040480, 0x5603f848):
            returned()

    # Only these external allocation/logging stubs need Python callbacks.
    # The same instruction and wall-clock bounds cover the actual inflater.
    for address in (0x5604044c, 0x56040480, 0x5603f848):
        cpu.hook_add(UC_HOOK_CODE, step, begin=address, end=address)
    try:
        cpu.emu_start(0x56027dc5, EXIT, timeout=30_000_000,
                      count=max(4_000_000,min(400_000_000,len(raw)*64)))
    except UcError as error:
        report["emulation_error"] = str(error)
    report["return_pc"] = hex(cpu.reg_read(UC_ARM_REG_PC))
    report["return_code"] = cpu.reg_read(UC_ARM_REG_R0)
    written = struct.unpack("<I", bytes(cpu.mem_read(STACK + 0x100, 4)))[0]
    report["output_bytes"] = written
    report["output_sha256"] = ram_image.sha256(bytes(cpu.mem_read(contract.load_address, len(raw))))
    report["passed"] = (cpu.reg_read(UC_ARM_REG_PC) == EXIT and report["return_code"] == 0
                        and written == len(raw) and report["output_sha256"] == ram_image.sha256(raw))
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lk", type=Path, required=True)
    parser.add_argument("--before", type=Path, required=True)
    parser.add_argument("--after", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    lk = ram_image.read_bounded(args.lk, 2 * 1024**2)
    old, new = [ram_image.read_bounded(path, ram_image.MAX_IMAGE) for path in (args.before, args.after)]
    before, after = execute(lk, old), execute(lk, new)
    inflated = decompress(lk, new)
    passed = (before["stopped_at"] == "partition_read_outside_image"
              and after["stopped_at"] == "exact_tree_copy_reached"
              and after.get("dtb_sha256") == ram_image.profile().board_dtb_sha256
              and after.get("dtb_source_alignment") == 0 and inflated["passed"])
    output = {"schema": 1, "lk_sha256": ram_image.LK_SHA256,
              "before": before, "after": after, "decompression": inflated, "passed": passed}
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(output, indent=2) + "\n")
    print(json.dumps(output, indent=2))
    if not passed:
        parser.exit(2, "Firmware DTB comparison did not meet its acceptance criteria\n")


if __name__ == "__main__":
    main()
