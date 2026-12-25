"""Read-only touchscreen contract from the exact private firmware/kernel.

Decodes original symbol metadata and instruction operands; never executes it,
links it to OGEN, changes the tablet, or substitutes firmware from another panel.
"""
import hashlib
import struct
from pathlib import Path

import port
from device_support.discovery.bundle import read
from device_support.discovery.dtb import parse

KERNEL_SHA256 = "1e4c55ddb11dbf6f4956a5bc0165e26660d9becd1d22260837d13c573c4b4de7"
VIRTUAL_BASE = 0xffffff8008080000
FIRMWARE_SHA256 = "c5e4d4d535f945163bab218a7527ba1e5b83f30caed344f1f19255333941a996"


def symbols(raw):
    """Exact 4.4 absolute kallsyms layout; no inferred executable addresses."""
    if hashlib.sha256(raw).hexdigest() != KERNEL_SHA256:
        raise ValueError("Exact privately saved original kernel required")
    addresses, count_at, names, markers, tokens, index = (
        0xd9e600, 0xdfd100, 0xdfd200, 0xe92000, 0xe92600, 0xe92a00)
    count = struct.unpack_from("<Q", raw, count_at)[0]
    if count != 48472:
        raise ValueError("Original symbol count changed")
    table, offsets, cursor = [], [], tokens
    for _ in range(256):
        offsets.append(cursor - tokens)
        end = raw.find(b"\0", cursor, min(cursor + 128, index))
        if end < 0:
            raise ValueError("Unbounded original symbol token")
        table.append(raw[cursor:end])
        cursor = end + 1
    if tuple(offsets) != struct.unpack_from("<256H", raw, index):
        raise ValueError("Original symbol token index differs")
    result, cursor, previous = [], names, VIRTUAL_BASE
    for i in range(count):
        if i % 256 == 0 and struct.unpack_from("<Q", raw, markers + (i // 256) * 8)[0] != cursor - names:
            raise ValueError("Original compressed symbol marker differs")
        length = raw[cursor]
        if not length or cursor + 1 + length > markers:
            raise ValueError("Original symbol name exceeds its bounds")
        name = b"".join(table[c] for c in raw[cursor + 1:cursor + length + 1]).decode("ascii")
        address = struct.unpack_from("<Q", raw, addresses + i * 8)[0]
        if not 2 <= len(name) <= 512 or not previous <= address < VIRTUAL_BASE + len(raw):
            raise ValueError("Original symbol address/name rejected")
        result.append((name[1:], name[0], address - VIRTUAL_BASE))
        previous, cursor = address, cursor + 1 + length
    return result


def firmware(raw):
    symbols(raw)
    # Exact init_chip operands: ADRP x8; ADD x8,x8,#imm; MOVZ w21,#count.
    adrp, add = struct.unpack_from("<2I", raw, 0x8a98a0)
    mov = struct.unpack_from("<I", raw, 0x8a98ac)[0]
    if adrp & 0x9f00001f != 0x90000008 or add & 0xffc003ff != 0x91000108 or mov & 0xffe0001f != 0x52800015:
        raise ValueError("Original GSL firmware-selection instructions differ")
    immediate = ((adrp >> 5) & 0x7ffff) << 2 | (adrp >> 29) & 3
    if immediate & (1 << 20):
        immediate -= 1 << 21
    offset = (0x8a98a0 & ~4095) + (immediate << 12) + ((add >> 10) & 0xfff)
    count = (mov >> 5) & 0xffff
    if offset != 0xd4aef8 or count != 4851:
        raise ValueError("Unexpected original GSL firmware extent")
    data = raw[offset:offset + count * 8]
    pages = []
    for at in range(0, len(data), 8):
        register, value = struct.unpack_from("<2I", data, at)
        if register == 0xf0:
            pages.append(value)
        elif not pages or register > 0x7c or register % 4:
            raise ValueError("Invalid GSL page/register record")
    if hashlib.sha256(data).hexdigest() != FIRMWARE_SHA256:
        raise ValueError("Original GSL firmware digest differs")
    return data, {"original_kernel_offset": offset, "records": count,
                  "bytes": len(data), "sha256": FIRMWARE_SHA256, "pages": len(pages)}


def inspect(kernel, runtime_dtb):
    raw = read(Path(kernel), 64 * 1024**2)
    return inspect_native(raw, runtime_dtb)


def inspect_snapshot(snapshot):
    from rng_check import original_kernel
    _, raw = original_kernel(snapshot)
    return inspect_native(raw, Path(snapshot) / "runtime.dtb")


def inspect_native(raw, runtime_dtb):
    table = symbols(raw)
    _, image = firmware(raw)
    tree = parse(read(Path(runtime_dtb), 0x80000))
    bus = tree.nodes["/i2c@11007000"]
    device = tree.nodes["/i2c@11007000/cap_touch_gsl@40"]
    touch = tree.nodes["/touch"]
    # Match structure's data points at the actual v1 compatibility flags. The
    # infra gate descriptor binds clock ID11 to bit11 and its exact register bank.
    descriptor = struct.unpack_from("<6Q", raw, 0x112e7c8)
    registers = struct.unpack_from("<3I", raw, 0xd6aee0)
    if (raw[0xd567a8:0xd567af] != bytes.fromhex("02010101010100")
            or descriptor[0] != 11 or descriptor[3] != VIRTUAL_BASE + 0xd6aee0
            or descriptor[4] != 11 or descriptor[5] != VIRTUAL_BASE + 0xd6a800
            or registers != (0x90, 0x84, 0x80)):
        raise ValueError("Original I2C version/clock-gate descriptor differs")
    pins = 0xcc69c8
    for field, pin, expected in ((0x30,10,(0x310,8,3,0)),(0xa0,10,(0x100,10,1,0)),
                                 (0x30,82,(0x3a0,8,3,0)),(0x30,83,(0x3a0,12,3,0)),
                                 (0xc0,82,(0x20,18,1,0)),(0xc0,83,(0x20,19,1,0)),
                                 (0xb0,82,(0x220,18,1,0)),(0xb0,83,(0x220,19,1,0))):
        pointer = struct.unpack_from("<Q",raw,pins+field)[0] - VIRTUAL_BASE
        count = struct.unpack_from("<I",raw,pins+field+8)[0]
        if count != 152 or not 0 <= pointer <= len(raw)-count*12:
            raise ValueError("Original GPIO pin-table bounds differ")
        matches=[struct.unpack_from("<IIBBBB",raw,pointer+i*12) for i in range(count)
                 if struct.unpack_from("<I",raw,pointer+i*12)[0]==pin]
        if len(matches)!=1 or matches[0][1:5]!=expected or raw[pins+0x212]!=4:
            raise ValueError("Original touch GPIO mode/direction/data/atomic alias differs")
    for pin, function in ((82,b"SDA0\0"),(83,b"SCL0\0")):
        entry = 0x16a4778 + pin*40
        pointer = struct.unpack_from("<Q",raw,entry+32)[0]-VIRTUAL_BASE
        name, mode = struct.unpack_from("<QI",raw,pointer+16)
        offset = name-VIRTUAL_BASE
        if not 0<=offset<len(raw)-len(function) or raw[offset:offset+len(function)]!=function or mode!=1:
            raise ValueError("Original touch I2C pin function differs")
    if struct.unpack_from("<4I",raw,0xcf9c60)!=(2800000,3000000,9,11):
        raise ValueError("Original touch voltage table differs")
    if (tree.nodes["/"].get("compatible") != b"mediatek,mt6763\0"
            or bus.get("compatible") != b"mediatek,mt6763-i2c\0"
            or device.get("compatible") != b"mediatek,cap_touch_gsl\0"
            or device.get("reg") != bytes.fromhex("00000040")
            or bus.get("clock-div") != bytes.fromhex("00000005")
            or bus.get("reg") != bytes.fromhex("0000000011007000000000000000100000000000110001000000000000000080")
            or touch.get("interrupts") != bytes.fromhex("0000000100000002")):
        raise ValueError("Exact original touch/I2C contract required")
    selected = {name: offset for name, kind, offset in table if
                name in ("init_chip", "reset_chip", "touch_event_handler", "mt_i2c_clock_enable", "__mt_i2c_transfer")}
    return {"schema": 1, "kind": "original-touch-protocol-contract", "device": "mt6763-tablet",
            "original_kernel_sha256": KERNEL_SHA256, "symbol_count_verified": len(table),
            "function_offsets": selected, "controller_family": "GSLX680", "i2c_bus": 0,
            "i2c_address_7bit": 0x40, "i2c_mmio": 0x11007000, "i2c_bytes": 4096,
            "i2c_dma_mmio": 0x11000100, "firmware": image,
            "i2c_register_version": 1, "clock_id": 11, "clock_bit": 11,
            "clock_status_offset": 0x90, "clock_enable_clear_offset": 0x84,
            "clock_disable_set_offset": 0x80,
            "reset_gpio": 10, "reset_output_offset": 0x100, "reset_output_bit": 10,
            "reset_set_offset": 0x104, "reset_clear_offset": 0x108,
            "reset_mode_offset": 0x310, "reset_mode_shift": 8, "reset_mode_width": 3,
            "bus_pinmux": {"sda_gpio":82,"scl_gpio":83,"mode_offset":0x3a0,
                           "sda_shift":8,"scl_shift":12,"mode":1},
            "power_observation": {"base":0x1000d000,"bytes":4096,"command_offset":0xc20,
                                  "status_offset":0xc24,"clear_valid_offset":0xc28,
                                  "chip_id_register":8,"enable_register":0x1060,
                                  "actual_register":0x1070,"voltage_register":0x126e,
                                  "voltage_selectors_uv":{"9":2800000,"11":3000000},
                                  "activation_chip_id_required":0x5640,
                                  "activation_policy_evidence":"evidence/2026-11-07-native-touch-dependencies.json",
                                  "enable_only_bit":0,"voltage_writes_permitted":False,
                                  "supply_consumers":[{"node":path,"property":key}
                                      for path,props in tree.nodes.items() for key,value in props.items()
                                      if key.endswith('-supply') and value==bytes.fromhex('000000b8')]},
            "packet_register": 0x80, "status_register": 0xb0, "status_ready": 0x5a5a5a5a,
            "software_contact_processing_present": True,
            "device_mutations": False, "native_touch_verified": False,
            "firmware_replaces_os_code": False}
