#!/usr/bin/env python3
"""Offline replay of this board's post-selection battery decision.

Executes only the exact LK comparison, with an injected voltage sample and
boot mode. Power-off and charging are STOP endpoints, never physical calls.
This is neither an emulator of the full bootloader nor a battery diagnosis.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import sys

import port
import ram_image


def run(lk):
    if hashlib.sha256(lk).hexdigest() != ram_image.LK_SHA256:
        raise ValueError('Exact inspected LK required for the boot power decision')
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import (Uc, UC_ARCH_ARM, UC_MODE_THUMB, UC_HOOK_CODE,
                         UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE)
    from unicorn.arm_const import (UC_ARM_REG_R0 as R0, UC_ARM_REG_R4 as R4,
                                   UC_ARM_REG_R5 as R5, UC_ARM_REG_LR as LR,
                                   UC_ARM_REG_PC as PC)

    base = 0x56000000
    mode_address = 0x561af478
    entry, passed = base + 0x205d2, base + 0x2062a
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
    cpu.mem_map(base, 0x400000)
    cpu.mem_write(base, lk[512:])
    # Verify the mode pointer used by the preceding original instructions.
    pointer = base + 0x205ca + struct.unpack_from('<I', lk, 512 + 0x20724)[0]
    if struct.unpack('<I', bytes(cpu.mem_read(pointer, 4)))[0] != mode_address:
        raise ValueError('Original boot-mode pointer differs')
    outcome = None
    cable = False
    calls, writes = [], []

    def returned(value=0):
        cpu.reg_write(R0, value)
        cpu.reg_write(PC, cpu.reg_read(LR))

    def instruction(_cpu, address, _size, _data):
        nonlocal outcome
        if address == passed:
            outcome = 'initial-voltage-guard-passed'
        elif address == base + 0x188:
            outcome = 'power-off-requested'
        elif address == base + 0x1f94c:
            outcome = 'low-battery-charge-wait-requested'
        elif address == base + 0xc478:
            calls.append('cable-present'); returned(int(cable)); return
        elif address == base + 0xcbcc:
            if cpu.reg_read(R0) != 0:
                raise ValueError('Original pre-guard service argument changed')
            calls.append('pre-guard-service'); returned(); return
        elif address == base + 0x3f848:
            returned(); return  # logging only
        elif not entry <= address < passed:
            raise ValueError(f'Boot power oracle left its reviewed window: {address:x}')
        if outcome is not None:
            cpu.emu_stop()

    def read(_cpu, _access, address, size, _value, _data):
        if size != 4 or address not in (mode_address, base + 0x2072c,
                                       base + 0x20730, base + 0x2073c,
                                       base + 0x20740):
            raise ValueError('Unexpected read in the boot power decision')

    def write(_cpu, _access, address, size, value, _data):
        if address != mode_address or size != 4 or value != 9:
            raise ValueError('Unexpected write in the boot power decision')
        writes.append(value)

    cpu.hook_add(UC_HOOK_CODE, instruction)
    cpu.hook_add(UC_HOOK_MEM_READ, read)
    cpu.hook_add(UC_HOOK_MEM_WRITE, write)
    cases = []
    for mode, label in ((0, 'normal'), (2, 'recovery'), (99, 'fastboot'),
                        (8, 'off-mode-charge')):
        for cable in (False, True):
            for voltage in (3449, 3450, 3499, 3500):
                outcome = None
                calls.clear(); writes.clear()
                cpu.mem_write(mode_address, struct.pack('<I', mode))
                cpu.reg_write(R4, mode_address)
                cpu.reg_write(R5, voltage)
                cpu.emu_start(entry | 1, base + 0x3e0000,
                              count=128, timeout=1_000_000)
                expected = ('initial-voltage-guard-passed' if voltage >= 3450 else
                            'low-battery-charge-wait-requested' if mode == 8 and cable else
                            'power-off-requested')
                expected_calls = ['pre-guard-service']
                if voltage < 3450 and mode == 8:
                    expected_calls.append('cable-present')
                expected_writes = [9] if expected == 'low-battery-charge-wait-requested' else []
                final_mode = struct.unpack('<I', bytes(cpu.mem_read(mode_address, 4)))[0]
                if (outcome != expected or calls != expected_calls or writes != expected_writes
                        or final_mode != (9 if expected_writes else mode)):
                    raise ValueError(f'Original boot power decision differs: {label}/{voltage}/{cable}')
                cases.append({'selected_mode': label, 'sampled_voltage_mv': voltage,
                              'cable_present': cable, 'decision': outcome,
                              'resulting_mode': final_mode})
    return {'schema': 1, 'kind': 'exact-lk-post-selection-power-decision',
            'lk_sha256': ram_image.LK_SHA256, 'passed': True,
            'entry': hex(entry), 'minimum_initial_voltage_mv': 3450,
            'hardware_tested': False, 'device_mutations': False,
            'inputs_injected': ['sampled-voltage', 'selected-boot-mode', 'cable-present'],
            'services_stubbed': ['pre-guard-service', 'logging', 'cable-detection'],
            'not_executed': ['physical-menu', 'voltage-acquisition', 'charger-driver',
                             'power-off', 'charge-wait', 'remaining-boot-checks'],
            'cases': cases}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bootloader-image', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    result = run(ram_image.read_bounded(args.bootloader_image, 2 * 1024 * 1024))
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps({'passed': result['passed'], 'cases': len(result['cases']),
                      'hardware_tested': False, 'output': str(args.output)}))


if __name__ == '__main__':
    main()
