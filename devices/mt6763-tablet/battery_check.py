"""Replay the inspected LK's battery publication and getvar handler off-device.

Actual Thumb instructions publish and retrieve the variables. Allocation,
formatting, string comparison, voltage acquisition and USB ACK are bounded
host stubs. No PMIC, charger or physical transport is executed.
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
        raise ValueError('Exact inspected LK required for battery semantics')
    if str(port.ROOT / '.tools/t40-analysis') not in sys.path:
        sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM, UC_MODE_THUMB, UC_HOOK_CODE, UC_HOOK_MEM_WRITE
    from unicorn.arm_const import (UC_ARM_REG_R0 as R0, UC_ARM_REG_R1 as R1,
                                   UC_ARM_REG_R2 as R2, UC_ARM_REG_R4 as R4,
                                   UC_ARM_REG_LR as LR, UC_ARM_REG_PC as PC,
                                   UC_ARM_REG_SP as SP)
    base, stop = 0x56000000, 0x563ff000
    stack, heap, request = 0x563f0000, 0x56300000, 0x56301000
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
    cpu.mem_map(base, 0x400000); cpu.mem_write(base, lk[512:])
    word = lambda address: struct.unpack('<I', bytes(cpu.mem_read(address, 4)))[0]
    head = word(base + 0x28050 + word(base + 0x28058))
    cache = 0x561b1c00
    voltage, acquired, allocated, response = 3618, 0, 0, None
    phase = ''

    def string(address):
        if not base <= address <= base+0x400000-80:
            raise ValueError('String outside the emulated firmware')
        raw = bytes(cpu.mem_read(address, 80))
        if b'\0' not in raw: raise ValueError('Unbounded firmware string')
        return raw.split(b'\0')[0].decode('ascii')

    def returned(value=0):
        cpu.reg_write(R0, value); cpu.reg_write(PC, cpu.reg_read(LR))

    def instruction(_cpu, address, _size, _data):
        nonlocal acquired, allocated, response
        if address == stop:
            cpu.emu_stop(); return
        if address == base+0x1f7c0 and phase == 'sample':
            if cpu.reg_read(R0) != 1: raise ValueError('Voltage getter argument changed')
            acquired += 1; returned(voltage); return
        if address == base+0x4042c and phase == 'sample':
            if (cpu.reg_read(R0) != cache or string(cpu.reg_read(R1)) != '%dmV'
                    or cpu.reg_read(R2) != voltage):
                raise ValueError('Cached voltage formatter changed')
            cpu.mem_write(cache, f'{voltage}mV\0'.encode()); returned(); return
        if address == base+0x4044c and phase == 'publish':
            if cpu.reg_read(R0) != 12 or allocated >= 24:
                raise ValueError('Variable allocation escaped its two-node bound')
            pointer = heap+allocated; allocated += 12; returned(pointer); return
        if address == base+0x40834 and phase == 'getvar':
            returned(0 if string(cpu.reg_read(R0)) == string(cpu.reg_read(R1)) else 1); return
        if address == base+0x28554 and phase == 'getvar':
            response = string(cpu.reg_read(R0)); returned(); return
        allowed = ((base+0x27f34, base+0x27f50) if phase == 'sample' else
                   (base+0x28892, base+0x288ac) if phase == 'publish' else
                   (base+0x29130, base+0x291aa))
        if allowed[0] <= address < allowed[1]: return
        if phase == 'publish' and base+0x28038 <= address < base+0x28058: return
        raise ValueError(f'Battery replay left reviewed instructions: {address:x}')

    def write(_cpu, _access, address, size, _value, _data):
        if (stack <= address and address+size <= stack+4096
                or phase == 'publish' and (heap <= address and address+size <= heap+24
                                            or address == head and size == 4)):
            return
        raise ValueError(f'Unexpected firmware write in battery replay: {address:x}')

    cpu.hook_add(UC_HOOK_CODE, instruction)
    cpu.hook_add(UC_HOOK_MEM_WRITE, write)

    def execute(kind, start, end=stop):
        nonlocal phase
        phase = kind
        cpu.reg_write(SP, stack+4096); cpu.reg_write(LR, stop | 1)
        cpu.emu_start(start | 1, end, count=300)
        if cpu.reg_read(PC) != end:
            raise ValueError('Battery replay did not reach its bounded endpoint')

    def getvar(name):
        nonlocal response
        response = None
        cpu.mem_write(request, name.encode()+b'\0'); cpu.reg_write(R0, request)
        execute('getvar', base+0x29130)
        if response is None: raise ValueError('Missing getvar response')
        return response

    execute('sample', base+0x27f34, base+0x27f50)
    cpu.reg_write(R4, 0x561aca8c)
    execute('publish', base+0x28892, base+0x288ac)
    first = getvar('battery-voltage')
    voltage = 4200  # ADC stub changes; the command must still return its cache.
    repeated = [getvar('battery-voltage') for _ in range(3)]
    if first != '3618mV' or repeated != [first]*3 or acquired != 1:
        raise ValueError('Getvar no longer uses the initialization cache')
    cases = []
    for voltage in (3000, 3450, 3618, 4200):
        execute('sample', base+0x27f34, base+0x27f50)
        sample_count = acquired
        value, soc = getvar('battery-voltage'), getvar('battery-soc-ok')
        if value != f'{voltage}mV' or soc != 'yes' or acquired != sample_count:
            raise ValueError('Inspected battery publication contract differs')
        cases.append({'injected_mv': voltage, 'reported_voltage': value, 'reported_soc_ok': soc})
    return {'schema': 1, 'kind': 'exact-lk-battery-getvar-contract',
            'lk_sha256': ram_image.LK_SHA256, 'passed': True,
            'device_mutations': False, 'hardware_tested': False,
            'voltage_semantics': 'cached-at-fastboot-initialization',
            'soc_ok_semantics': 'literal-yes-not-a-health-measurement',
            'getvar_triggers_voltage_acquisition': False,
            'cached_voltage_after_injected_change': repeated,
            'cases': cases, 'charging_qualified': False,
            'stubbed': ['voltage-acquisition', 'formatting', 'allocation', 'strcmp', 'usb-ack']}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bootloader-image', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    result = run(ram_image.read_bounded(args.bootloader_image, 2*1024**2))
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2)+'\n')
    print(json.dumps({'passed': result['passed'], 'hardware_tested': False, 'output': str(args.output)}))
