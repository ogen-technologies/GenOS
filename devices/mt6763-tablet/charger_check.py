"""Inspect/replay the exact board charger's read ABI, entirely offline.

No native bus ownership or charger model is inferred from the driver's name.
All I2C transfers, locks and logging are synthetic. The original's permissive
nonzero-ID test and ignored read failures are not reused by the Rust sampler.
"""
import argparse
import json
from pathlib import Path
import struct
import sys

import port
from rng_check import original_kernel
import touch_check
from device_support.discovery.dtb import parse
from device_support.discovery.bundle import read

GETTERS = (
    ('eta696x_get_system_status', 0x8e4178, 8, 255, 0),
    ('eta696x_get_vbus_stat', 0x8e41d0, 8, 7, 5),
    ('eta696x_get_chrg_stat', 0x8e4228, 8, 3, 3),
    ('eta696x_get_pg_stat', 0x8e42d8, 8, 1, 2),
    ('eta696x_get_vsys_stat', 0x8e4280, 8, 1, 0),
    ('eta696x_get_otg_config', 0x8e3d84, 1, 1, 5),
)
SETTERS = (
    ('eta696x_set_en_hiz', 0x8e3c0c, 0, 1, 7),
    ('eta696x_set_chg_config', 0x8e3ddc, 1, 1, 4),
    ('eta696x_set_otg_config', 0x8e3d5c, 1, 1, 5),
    ('eta696x_set_watchdog', 0x8e3fbc, 5, 3, 4),
)


def run(snapshot, *, fixture=True):
    _, raw = original_kernel(snapshot)
    names = {name: at for name, _, at in touch_check.symbols(raw)}
    if any(names.get(name) != at for name, at, *_ in GETTERS + SETTERS):
        raise ValueError('Original charger entry points changed')
    tree = parse(read(snapshot / 'runtime.dtb', 0x80000))
    bus = tree.nodes['/i2c@11014000']
    chip = tree.nodes['/i2c@11014000/eta696x@6b']
    if (bus.get('compatible') != b'mediatek,mt6763-i2c\0'
            or chip.get('compatible') != b'mediatek,eta696x\0'
            or chip.get('reg') != struct.pack('>I', 0x6b)):
        raise ValueError('Exact reference charger bus declaration required')
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE, UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0 as X0, UC_ARM64_REG_X1 as X1,
        UC_ARM64_REG_X2 as X2, UC_ARM64_REG_X3 as X3, UC_ARM64_REG_SP as SP,
        UC_ARM64_REG_LR as LR, UC_ARM64_REG_PC as PC)
    base = touch_check.VIRTUAL_BASE
    scratch = 0x60000000
    stack = scratch + 0xf000
    client, adapter = scratch, scratch + 0x1000
    exit_address = base + 0x3fff000
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000); cpu.mem_write(base, raw)
    cpu.mem_map(scratch, 65536)
    cpu.mem_write(base + 0x1d291b8, struct.pack('<Q', client))
    cpu.mem_write(client + 2, struct.pack('<H', 0x6b))
    cpu.mem_write(client + 0x18, struct.pack('<Q', adapter))
    # Disable dynamic-debug branches in this synthetic execution context.
    cpu.mem_write(base + 0x18d700a, b'\0'); cpu.mem_write(base + 0x18d7032, b'\0')
    start, width, register, mask, shift = 0, 0, 0, 0, 0
    sample = 0
    transfers, config_calls = [], []

    def returned(value=0):
        cpu.reg_write(X0, value); cpu.reg_write(PC, cpu.reg_read(LR))

    def instruction(_cpu, address, _size, _data):
        at = address - base
        if address == exit_address:
            cpu.emu_stop(); return
        if at in (0xc532e4, 0xc5355c):
            if cpu.reg_read(X0) != base + 0x1836dd0:
                raise ValueError('Unexpected charger reference lock')
            returned(); return
        if at == 0x8bb45c:
            table = cpu.reg_read(X1)
            if cpu.reg_read(X0) != adapter or cpu.reg_read(X2) != 2 or not stack - 256 <= table <= stack - 32:
                raise ValueError('Charger read is not the inspected two-message transfer')
            first = struct.unpack('<HHH2xQ', cpu.mem_read(table, 16))
            second = struct.unpack('<HHH2xQ', cpu.mem_read(table + 16, 16))
            if first[:3] != (0x6b, 0, 1) or second[:3] != (0x6b, 1, 1):
                raise ValueError('Charger address, read length or repeated-start contract changed')
            if not all(stack - 256 <= p < stack for p in (first[3], second[3])):
                raise ValueError('Charger transfer buffer outside its synthetic stack')
            if bytes(cpu.mem_read(first[3], 1)) != bytes([register]):
                raise ValueError('Unexpected charger register read')
            transfers.append(register)
            cpu.mem_write(second[3], bytes([sample])); returned(2); return
        if at == 0x8e3944:
            config_calls.append([cpu.reg_read(r) for r in (X0, X1, X2, X3)])
            returned(1); return
        if not (start <= at < start + width or 0x8e3788 <= at < 0x8e3944):
            raise ValueError('Charger oracle left its reviewed entry windows')

    def mutation(_cpu, _access, address, size, _value, _data):
        if not stack - 256 <= address <= stack - size:
            raise ValueError('Charger oracle wrote outside its synthetic stack')

    cpu.hook_add(UC_HOOK_CODE, instruction)
    cpu.hook_add(UC_HOOK_MEM_WRITE, mutation)

    def execute():
        transfers.clear(); config_calls.clear()
        cpu.reg_write(SP, stack); cpu.reg_write(LR, exit_address)
        cpu.emu_start(base + start, exit_address, count=192, timeout=1_000_000)
        if cpu.reg_read(PC) != exit_address:
            raise ValueError('Charger oracle exceeded its execution budget')
        return cpu.reg_read(X0)

    rows = []
    for sample in range(256):
        row = [sample]
        for name, start, register, mask, shift in GETTERS:
            width = 0x58
            value = execute()
            if value != (sample >> shift) & mask or transfers != [register] or config_calls:
                raise ValueError('Original charger getter contract changed: ' + name)
            row.append(value)
        rows.append(' '.join(f'{value:02x}' for value in row))
    text = '\n'.join(rows) + '\n'
    path = port.BOARD / 'reference/charger-status.hex'
    if fixture and path.read_text() != text:
        raise ValueError('Rust charger status fixture differs from the exact reference')
    writes = []
    for name, start, register, mask, shift in SETTERS:
        width = 0x28
        for argument in (0, 1):
            cpu.reg_write(X0, argument)
            execute()
            if transfers or config_calls != [[register, argument, mask, shift]]:
                raise ValueError('Original charger field declaration changed: ' + name)
            writes.append({'entry': name, 'configuration_request_only': config_calls[0]})
    return {'schema': 1, 'kind': 'exact-reference-charger-observation-contract',
        'device': 'mt6763-tablet', 'kernel_sha256': touch_check.KERNEL_SHA256,
        'passed': True, 'getters_checked': len(GETTERS) * 256, 'field_requests': writes,
        'status_fixture': text, 'bus_declared': '/i2c@11014000', 'address_declared': 0x6b,
        'variant_qualified': False, 'charging_qualified': False, 'hardware_tested': False,
        'device_mutations': False, 'i2c_transport_and_locks_stubbed': True}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--snapshot', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    report = run(args.snapshot)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + '\n')
    print('CHARGER_READ_CONTRACT_VERIFIED — offline only; native charger remains unqualified')
