"""Replay the exact saved LK recovery request; no physical USB or PMIC access.

The OEM registration, handler and RTC bit preservation are checked separately.
Acknowledgement, RTC transport and reset are stubs: this does not prove that
Recovery starts, charges a battery, or returns to Fastboot on the physical unit.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import sys

import port
import ram_image


def run(lk, destination='recovery'):
    if destination not in ('recovery', 'fastboot'):
        raise ValueError('Unknown reference maintenance destination')
    recovery = destination == 'recovery'
    if hashlib.sha256(lk).hexdigest() != ram_image.LK_SHA256:
        raise ValueError('Exact inspected LK required for recovery maintenance')
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM, UC_MODE_THUMB, UC_HOOK_CODE, UC_HOOK_MEM_WRITE
    from unicorn.arm_const import (UC_ARM_REG_R0 as R0, UC_ARM_REG_R1 as R1,
        UC_ARM_REG_R2 as R2, UC_ARM_REG_R3 as R3, UC_ARM_REG_R4 as R4,
        UC_ARM_REG_SP as SP, UC_ARM_REG_LR as LR, UC_ARM_REG_PC as PC)

    base = 0x56000000
    exit_address = base + 0x3e0000
    stack = base + 0x3d0000
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
    cpu.mem_map(base, 0x400000)
    cpu.mem_write(base, lk[512:])
    phase = 'registration'
    calls = []
    rtc_before = 0
    window = (base + 0x2890c, base + 0x2891c) if recovery else (base + 0x287f0, base + 0x28800)

    def returned(value=0):
        cpu.reg_write(R0, value)
        cpu.reg_write(PC, cpu.reg_read(LR))

    def string(address):
        if not base <= address < base + len(lk) - 512 - 80:
            raise ValueError('Recovery reference string outside the saved image')
        return bytes(cpu.mem_read(address, 80)).split(b'\0', 1)[0].decode('ascii')

    def instruction(_cpu, address, _size, _data):
        if address == exit_address:
            cpu.emu_stop()
            return
        if phase == 'registration' and address == base + 0x27ffc:
            calls.append([string(cpu.reg_read(R0)), cpu.reg_read(R1),
                          cpu.reg_read(R2), cpu.reg_read(R3)])
            returned()
            return
        if phase == 'handler':
            if address == base + (0xd040 if recovery else 0xcf7c):
                calls.append(['rtc-' + destination, cpu.reg_read(R0)])
                returned()
                return
            if address in (base + 0x28554, base + 0x28388):
                calls.append(['okay' if address == base + 0x28554 else 'fail', string(cpu.reg_read(R0))])
                returned()
                return
            if address == base + 0xc888:
                calls.append(['reset', cpu.reg_read(R0)])
                returned()
                return
            if not recovery and address in (base + 0x3f848, base + 0xde6c, base + 0x526f8):
                if address == base + 0x526f8:
                    calls.append(['delay-ms', cpu.reg_read(R0)])
                else:
                    calls.append(['log' if address == base + 0x3f848 else 'usb-disconnect'])
                returned()
                return
        if phase == 'rtc':
            if address in (base + 0xc9e4, base + 0xc93c, base + 0x3f848):
                calls.append(['unlock' if address == base + 0xc9e4 else
                              'commit' if address == base + 0xc93c else 'log'])
                returned()
                return
            if address == base + 0x6340:
                if cpu.reg_read(R0) != 0xa34 or cpu.reg_read(R1) != stack - 12:
                    raise ValueError('Recovery RTC read differs from the inspected ABI')
                calls.append(['read', 0xa34])
                cpu.mem_write(cpu.reg_read(R1), struct.pack('<I', rtc_before))
                returned()
                return
            if address == base + 0x6350:
                calls.append(['write', cpu.reg_read(R0), cpu.reg_read(R1)])
                returned()
                return
        if not window[0] <= address < window[1]:
            raise ValueError('Recovery oracle left its inspected instruction window')

    def mutation(_cpu, _access, address, size, _value, _data):
        if not stack - 64 <= address <= stack - size:
            raise ValueError('Recovery oracle wrote outside its bounded synthetic stack')

    cpu.hook_add(UC_HOOK_CODE, instruction)
    cpu.hook_add(UC_HOOK_MEM_WRITE, mutation)

    def execute(entry, end=exit_address):
        calls.clear()
        cpu.reg_write(SP, stack)
        cpu.reg_write(LR, exit_address | 1)
        cpu.emu_start(entry | 1, end, count=160, timeout=1_000_000)
        if cpu.reg_read(PC) != end:
            raise ValueError('Recovery oracle exceeded its execution budget')
        return [list(call) for call in calls]

    cpu.reg_write(R4, base + 0x1aca8c)
    registration = execute(window[0], window[1])
    expected_registration = [['oem reboot-recovery', base + 0x28f89, 1, 0]] if recovery else [['reboot-bootloader', base + 0x29215, 1, 0]]
    if registration != expected_registration:
        raise ValueError('Recovery command registration changed')

    phase = 'handler'
    window = (base + 0x28f88, base + 0x28fb6) if recovery else (base + 0x29214, base + 0x29242)
    # This GOT slot names the RTC helper; zero exercises the unsupported branch.
    enabled_slot = base + 0x1acf0c
    if recovery and struct.unpack('<I', cpu.mem_read(enabled_slot, 4))[0] != base + 0xd041:
        raise ValueError('Recovery helper binding changed')
    handlers = []
    for enabled in ((False, True) if recovery else (True,)):
        if recovery:
            cpu.mem_write(enabled_slot, struct.pack('<I', base + 0xd041 if enabled else 0))
        trace = execute(window[0])
        if enabled:
            expected = ([['rtc-recovery', 1], ['okay', ''], ['reset', 1]] if recovery else
                        [['log'], ['okay', ''], ['usb-disconnect'], ['delay-ms', 800], ['rtc-fastboot', 1], ['reset', 1]])
            if trace != expected:
                raise ValueError('Recovery handler changed its operation order')
        elif len(trace) != 1 or trace[0][0] != 'fail':
            raise ValueError('Unsupported recovery handler attempted a reset')
        handlers.append({'enabled': enabled, 'calls': trace})

    phase = 'rtc'
    window = (base + 0xd040, base + 0xd08a) if recovery else (base + 0xcf7c, base + 0xcfbe)
    bit = 0x10 if recovery else 0x2000
    cases = []
    for rtc_before in (0, 0x10, 0x2000, 0xffff):
        cpu.reg_write(R0, 1)
        trace = execute(window[0])
        expected = [['unlock'], ['read', 0xa34], ['write', 0xa34, rtc_before | bit], ['commit']]
        if recovery: expected.append(['log'])
        if trace != expected:
            raise ValueError('Recovery flag no longer preserves the other RTC fields')
        cases.append({'before': rtc_before, 'after': rtc_before | bit, 'calls': trace})
    return {'schema': 1, 'kind': 'exact-lk-' + destination + '-maintenance-contract',
        'device': 'mt6763-tablet', 'lk_sha256': ram_image.LK_SHA256,
        'registration': registration, 'handler_cases': handlers, 'rtc_cases': cases,
        'passed': True, 'device_mutations': False, 'hardware_tested': False,
        'rtc_transport_and_reset_stubbed': True}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bootloader-image', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--destination', choices=('recovery', 'fastboot'), default='recovery')
    args = parser.parse_args()
    result = run(args.bootloader_image.read_bytes(), args.destination)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2) + '\n')
    print('MAINTENANCE_CONTRACT_VERIFIED — offline only; no hardware charging proof')
