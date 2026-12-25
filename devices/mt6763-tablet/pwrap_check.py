"""Execute the exact original WACS2 reader offline with bounded stubbed I/O.

The four PMIC responses are synthetic test values. Only original CPU protocol
instructions run; this does not emulate or validate a physical PMIC.
"""
import struct
import sys

import port
import touch_check
from rng_check import original_kernel


def run(snapshot):
    _, raw = original_kernel(snapshot)
    touch_check.symbols(raw)  # Exact original digest, not a caller-provided ABI.
    sys.path.insert(0, str(port.ROOT / ".tools" / "t40-analysis"))
    from unicorn import Uc, UcError, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE, UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2,
                                    UC_ARM64_REG_X3, UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)
    base, mmio, scratch = touch_check.VIRTUAL_BASE, 0x1000d000, 0x60000000
    exit_address = base + 0x3fff000
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000)
    cpu.mem_map(mmio, 4096)
    cpu.mem_map(scratch, 65536)
    cpu.mem_write(base, raw)
    cpu.mem_write(base + 0x19bb1b8, struct.pack('<Q', mmio))
    idle = 1 << 21
    # Values exercise the protocol only; they are never hardware observations.
    values = {8: 0x5630, 0x1060: 1, 0x1070: 0x8000, 0x126e: 0x900}
    writes = []
    allow_enable_writes = False

    def returned(value=0):
        cpu.reg_write(UC_ARM64_REG_X0, value)
        cpu.reg_write(UC_ARM64_REG_PC, cpu.reg_read(UC_ARM64_REG_LR))

    def instruction(_cpu, address, _size, _user):
        if address == exit_address:
            cpu.emu_stop()
        elif address - base in (0xc56420, 0xc565fc, 0x9a2c4, 0x3590ec):
            returned()  # Host-only lock/log calls, no hardware or OS runtime.
        elif not base + 0x4eeee4 <= address < base + 0x4ef1dc:
            raise ValueError('Original PMIC model left its established instruction window')

    def write(_cpu, _access, address, size, value, _user):
        if not mmio <= address < mmio + 4096:
            return
        writes.append({'offset': address-mmio, 'bytes': size, 'value': value})
        if size != 4:
            raise ValueError('Unexpected original PMIC access width')
        if address == mmio + 0xc20:
            register = ((value >> 16) & 0x7fff) << 1
            if value & (1 << 31):
                if not allow_enable_writes or register != 0x1060 or value & 0xffff not in (0,1):
                    raise ValueError('Original model tried an unestablished PMIC write')
                values[register] = value & 0xffff
                cpu.mem_write(mmio + 0xc24, struct.pack('<I', idle))
                return
            if value & 0xffff or register not in values:
                raise ValueError('Original read model tried a PMIC write or another register')
            response = idle | (6 << 16) | values[register]
            cpu.mem_write(mmio + 0xc24, struct.pack('<I', response))
        elif address == mmio + 0xc28 and value == 1:
            cpu.mem_write(mmio + 0xc24, struct.pack('<I', idle))
        else:
            raise ValueError('Original model wrote an unestablished PWRAP register')

    cpu.hook_add(UC_HOOK_CODE, instruction)
    cpu.hook_add(UC_HOOK_MEM_WRITE, write)
    results = []
    for register, expected in values.items():
        cpu.mem_write(mmio + 0xc24, struct.pack('<I', idle))
        cpu.mem_write(scratch, bytes(4))
        for reg, value in ((UC_ARM64_REG_X0,0), (UC_ARM64_REG_X1,register),
                           (UC_ARM64_REG_X2,0), (UC_ARM64_REG_X3,scratch),
                           (UC_ARM64_REG_SP,scratch+0xf000), (UC_ARM64_REG_LR,exit_address)):
            cpu.reg_write(reg, value)
        writes.clear()
        try:
            cpu.emu_start(base+0x4eeee4, exit_address, timeout=2_000_000, count=100_000)
        except UcError as error:
            raise ValueError('Original WACS2 reader model failed') from error
        result = struct.unpack('<I',cpu.mem_read(scratch,4))[0]
        if (cpu.reg_read(UC_ARM64_REG_PC) != exit_address or cpu.reg_read(UC_ARM64_REG_X0) != 0
                or result != expected or writes != [
                    {'offset':0xc20,'bytes':4,'value':(register>>1)<<16},
                    {'offset':0xc28,'bytes':4,'value':1}]):
            raise ValueError('Original WACS2 instruction trace differs from the read-only contract')
        results.append({'register':register,'read_command':(register>>1)<<16,'protocol_matched':True})
    allow_enable_writes = True
    for value in (1,0):
        cpu.mem_write(mmio+0xc24, struct.pack('<I',idle))
        for register,argument in ((UC_ARM64_REG_X0,1),(UC_ARM64_REG_X1,0x1060),
                                  (UC_ARM64_REG_X2,value),(UC_ARM64_REG_X3,0),
                                  (UC_ARM64_REG_SP,scratch+0xf000),(UC_ARM64_REG_LR,exit_address)):
            cpu.reg_write(register,argument)
        writes.clear()
        try:
            cpu.emu_start(base+0x4eeee4,exit_address,timeout=2_000_000,count=100_000)
        except UcError as error:
            raise ValueError('Original bounded enable-bit transport model failed') from error
        if (cpu.reg_read(UC_ARM64_REG_PC)!=exit_address or cpu.reg_read(UC_ARM64_REG_X0)!=0
                or writes!=[{'offset':0xc20,'bytes':4,'value':0x88300000|value}]):
            raise ValueError('Original touch-enable transport differs from the established command')
    return {'schema':1,'original_kernel_sha256':touch_check.KERNEL_SHA256,
            'original_cpu_instructions_executed':True,'stubbed_pwrap_responses':True,
            'physical_pmic_verified':False,'device_mutations':False,'results':results,
            'controlled_enable_write_protocol_matched':True}
