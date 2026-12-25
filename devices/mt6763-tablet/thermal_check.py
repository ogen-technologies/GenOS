"""Exact retained NTC defaults, DTS and temperature conversion on an emulated CPU.

Only logging, property lookup, capacity-table parsing and the live current/ADC
boundary are simulated. This is a firmware equivalence check, not sensor
calibration or a native charging admission.
"""
from pathlib import Path
import hashlib
import struct
import sys
import subprocess
import re
import port
sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
import touch_check
from rng_check import original_kernel
from gauge_current_check import cpu_for
from device_support.discovery.bundle import read
from device_support.discovery.dtb import parse
from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_WRITE
from unicorn.arm64_const import UC_ARM64_REG_X0 as X0, UC_ARM64_REG_X1 as X1, UC_ARM64_REG_X2 as X2, UC_ARM64_REG_X3 as X3, UC_ARM64_REG_X19 as X19, UC_ARM64_REG_X25 as X25, UC_ARM64_REG_SP as SP, UC_ARM64_REG_LR as LR, UC_ARM64_REG_PC as PC

def run(snapshot):
    _, raw = original_kernel(snapshot)
    if not hashlib.sha256(raw).hexdigest() == touch_check.KERNEL_SHA256:
        raise ValueError('Exact retained thermistor ABI differs')
    base = touch_check.VIRTUAL_BASE
    gm = base + 30555776
    config = base + 30514320
    scratch, stack, stop = (1610612736, 1610674176, base + 67104768)
    cpu = cpu_for(raw)
    cpu.reg_write(X19, gm)
    cpu.emu_start(base + 9257772, base + 9257804, count=32)
    defaults = struct.unpack('<4I', cpu.mem_read(gm + 5700, 16))
    if not defaults == (10, 24000, 2800, 16000):
        raise ValueError('Exact retained thermistor ABI differs')
    cpu.mem_write(scratch + 568, struct.pack('<Q', scratch + 4096))
    properties = parse(read(snapshot / 'runtime.dtb', 524288)).nodes['/battery']
    lookups, tables = ([], [])

    def returned(value=0):
        cpu.reg_write(X0, value & 18446744073709551615)
        cpu.reg_write(PC, cpu.reg_read(LR))

    def dts_instruction(_cpu, address, _size, _data):
        at = address - base
        if address == stop:
            cpu.emu_stop()
        elif at == 9992224:
            key = bytes(cpu.mem_read(cpu.reg_read(X1), 128)).split(b'\x00')[0].decode('ascii')
            if not cpu.reg_read(X0) == scratch + 4096:
                raise ValueError('Exact retained thermistor ABI differs')
            if not cpu.reg_read(X3) == 1:
                raise ValueError('Exact retained thermistor ABI differs')
            value = properties.get(key)
            lookups.append(key)
            if value is None:
                returned(-22)
            else:
                if not len(value) == 4:
                    raise ValueError('Exact retained thermistor ABI differs')
                cpu.mem_write(cpu.reg_read(X2), struct.pack('<I', struct.unpack('>I', value)[0]))
                returned()
        elif at == 9262836:
            key = bytes(cpu.mem_read(cpu.reg_read(X1), 128)).split(b'\x00')[0].decode('ascii')
            tables.append(key)
            returned()
        elif at in (9194252, 631492):
            returned()
        elif not 9257824 <= at < 9262836:
            raise ValueError(f'Unexpected DTS call {at:x}')

    def dts_write(_cpu, _access, address, size, _value, _data):
        if not (stack - 512 <= address <= stack - size or base + 30511104 <= address <= base + 30564352 - size):
            raise ValueError(f'Unexpected DTS write {address:x}')
    h1 = cpu.hook_add(UC_HOOK_CODE, dts_instruction)
    h2 = cpu.hook_add(UC_HOOK_MEM_WRITE, dts_write)
    for reg, value in ((SP, stack), (LR, stop), (X0, scratch)):
        cpu.reg_write(reg, value)
    cpu.emu_start(base + 9257824, stop, count=20000, timeout=1000000)
    if not cpu.reg_read(PC) == stop:
        raise ValueError('Exact retained thermistor ABI differs')
    if not struct.unpack('<4I', cpu.mem_read(gm + 5700, 16)) == defaults:
        raise ValueError('Exact retained thermistor ABI differs')
    config_fields = {hex(offset): struct.unpack('<I', cpu.mem_read(config + offset, 4))[0] for offset in (76, 84, 88, 92)}
    cpu.hook_del(h1)
    cpu.hook_del(h2)

    def temperature_instruction(_cpu, address, _size, _data):
        at = address - base
        if address == stop:
            cpu.emu_stop()
        elif at == 631492:
            returned()
        elif not any((a <= at < b for a, b in ((9197248, 9197468), (9196400, 9196980), (4725100, 4725112), (5172216, 5172244), (5166924, 5166932)))):
            raise ValueError(f'Unexpected conversion call {at:x}')

    def temperature_write(_cpu, _access, address, size, _value, _data):
        if not stack - 512 <= address <= stack - size:
            raise ValueError(f'Unexpected temperature mutation {address:x}')
    h1 = cpu.hook_add(UC_HOOK_CODE, temperature_instruction)
    h2 = cpu.hook_add(UC_HOOK_MEM_WRITE, temperature_write)
    curve = [struct.unpack_from('<2i', raw, 25345324 + i * 8) for i in range(21)]
    cases = []
    for supply in (2500, 2800, 2900, 3000):
        cpu.mem_write(base + 23927472, struct.pack('<I', supply))
        for voltage in (100, 300, 600, 819, 820, 1000, 1500, 2000, supply - 1):
            for offset in (-5, 0, 5):
                for reg, value in ((SP, stack), (LR, stop), (X0, voltage), (X1, offset & 4294967295)):
                    cpu.reg_write(reg, value)
                cpu.emu_start(base + 9197248, stop, count=2048, timeout=1000000)
                if not cpu.reg_read(PC) == stop:
                    raise ValueError('Exact retained thermistor ABI differs')
                value = cpu.reg_read(X0) & 4294967295
                if value & 2147483648:
                    value -= 1 << 32
                cases.append([supply, voltage, offset, value])
    cpu.hook_del(h1)
    cpu.hook_del(h2)
    live_voltage, live_current = (0, 0)
    compensated = []

    def compensated_instruction(_cpu, address, size, data):
        at = address - base
        if at == 9197776:
            cpu.emu_stop()
        elif at == 5171936:
            returned(live_voltage)
        elif at == 9224376:
            cpu.mem_write(cpu.reg_read(X1), bytes([int(live_current >= 0)]))
            cpu.mem_write(cpu.reg_read(X2), struct.pack('<i', abs(live_current) // 100))
            returned()
        elif 9197636 <= at < 9197780:
            pass
        else:
            temperature_instruction(_cpu, address, size, data)
    cpu.hook_add(UC_HOOK_CODE, compensated_instruction)

    def compensated_write(_cpu, _access, address, size, _value, _data):
        if not stack - 512 <= address <= stack + 56 - size:
            raise ValueError(f'Unexpected current compensation mutation {address:x}')
    cpu.hook_add(UC_HOOK_MEM_WRITE, compensated_write)
    for supply in (2500, 2800, 3000):
        cpu.mem_write(base + 23927472, struct.pack('<I', supply))
        for live_voltage in (300, 600, 819, 1000, 1500, 2000):
            for live_current in (-2000000, -1000000, -120000, 0, 120000, 1000000, 2000000):
                for reg, value in ((SP, stack), (X25, gm)):
                    cpu.reg_write(reg, value)
                cpu.emu_start(base + 9197636, base + 9197776, count=4096, timeout=1000000)
                if not cpu.reg_read(PC) == base + 9197776:
                    raise ValueError('Exact retained thermistor ABI differs')
                value = cpu.reg_read(X0) & 4294967295
                if value & 2147483648:
                    value -= 1 << 32
                compensated.append([supply, live_voltage, live_current, value])
    report = dict(kernel_sha256=touch_check.KERNEL_SHA256, dtb_properties=lookups, skipped_capacity_tables=tables, defaults=defaults, config_fields=config_fields, curve=curve, cases=cases, compensated=compensated, thermistor_defaults_preserved_by_exact_dts_init=True, original_bif_absence_stub_executed=True, device_mutations=False, physical_temperature_calibration_qualified=False)
    fixture = ''.join((' '.join(map(str, row)) + '\n' for row in compensated))
    if read(port.BOARD / 'reference/thermistor-current.txt', 8192) != fixture.encode():
        raise ValueError('Thermistor fixtures differ from the retained driver')
    return report

def models():
    result = subprocess.run(['cargo', 'test', *port.kit_arguments(), '--test', 'thermal'], cwd=port.ROOT, env=port.environment(), capture_output=True, check=True, timeout=120)
    if not re.search(b'test result: ok\\. 3 passed; 0 failed; 0 ignored;', result.stdout):
        raise ValueError('Complete thermistor model tests required')
    return {'model_cases': 3, 'firmware_compensated_cases': 126, 'device_mutations': False, 'native_charging_qualified': False}
