"""Bounded original-driver configuration models for short I2C transactions.

Execution stops before hardware START. Clocks/locks/logging are explicit host
stubs; no physical controller, slave acknowledgement or DMA is simulated.
"""
import struct
import sys

import port
import touch_check
from rng_check import original_kernel


def configure(raw, symbols, message, *, combined_read=False, charger=False, inherited_state=None):
    if (type(charger)is not bool or charger and not combined_read and message != b'\x01\x0b'
            or inherited_state is not None and (not isinstance(inherited_state,tuple)
                or len(inherited_state)!=5 or any(type(v)is not int or not 0<=v<=0xffff for v in inherited_state))):
        raise ValueError('Typed, bounded original-controller model required')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UcError,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_X2,
                                    UC_ARM64_REG_SP,UC_ARM64_REG_LR,UC_ARM64_REG_PC)
    base=touch_check.VIRTUAL_BASE
    cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
    for address,size in ((base,0x4000000),(0x60000000,65536),(0x61000000,65536),
                         (0x62000000,65536),(0x63000000,65536),(0x11007000,4096),(0x11000000,4096)):
        cpu.mem_map(address,size)
    cpu.mem_write(base,raw)
    if inherited_state is not None:
        for offset,value in zip((8,0x24,0x10,0x20,0x70),inherited_state,strict=True):
            cpu.mem_write(0x11007000+offset,struct.pack('<H',value))
    for offset,value in ((0x3a8,0x11007000),(0x3b0,0x11000100),(0x3c0,0x63000000),(0x470,base+0xd567a8)):
        cpu.mem_write(0x60000000+offset,struct.pack('<Q',value))
    cpu.mem_write(0x600003fc,struct.pack('<II',400000,5))
    slave=0x6b if charger else 0x40
    data=struct.pack('<HHH2xQ',slave,0,len(message),0x61001000)
    if combined_read:data+=struct.pack('<HHH2xQ',slave,1,1 if charger else 4,0x61001010)
    cpu.mem_write(0x61000000,data);cpu.mem_write(0x61001000,message)
    for register,value in ((UC_ARM64_REG_X0,0x60000000),(UC_ARM64_REG_X1,0x61000000),
                           (UC_ARM64_REG_X2,2 if combined_read else 1),
                           (UC_ARM64_REG_SP,0x6200f000),(UC_ARM64_REG_LR,base+0x3fff000)):
        cpu.reg_write(register,value)
    names={offset:name for name,kind,offset in symbols}
    writes,calls=[],[]
    def returned(value=0):
        cpu.reg_write(UC_ARM64_REG_X0,value);cpu.reg_write(UC_ARM64_REG_PC,cpu.reg_read(UC_ARM64_REG_LR))
    def instruction(_cpu,address,_size,_user):
        offset=address-base
        if address==base+0x3fff000:cpu.emu_stop();return
        if offset==0x329ac0:
            dst,src,count=(cpu.reg_read(r) for r in (UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_X2))
            if count>4096:raise ValueError('Unbounded original-driver copy')
            cpu.mem_write(dst,bytes(cpu.mem_read(src,count)));returned(dst)
        elif offset==0x9a9624:returned(68_250_000)  # Modeled input, not a native clock measurement.
        elif offset in names and offset not in (0x8bec0c,0x8c0858,0x8c0bb0):
            calls.append(names[offset]);returned()
    def write(_cpu,_access,address,size,value,_user):
        if 0x11007000<=address<0x11008000:
            writes.append({'offset':address-0x11007000,'bytes':size,'value':value})
            if address==0x11007024:cpu.emu_stop()
    cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_WRITE,write)
    try:cpu.emu_start(base+0x8bec0c,base+0x3fff000,count=2_000_000,timeout=2_000_000)
    except UcError as error:raise ValueError('Original I2C configuration model failed') from error
    if not writes or writes[-1]!={'offset':0x24,'bytes':2,'value':1}:
        raise ValueError('Original short I2C model did not reach START')
    return {'writes':writes,'stubbed_calls':sorted(set(calls))}


def run(snapshot):
    _,raw=original_kernel(snapshot);symbols=touch_check.symbols(raw)
    results=[]
    for name,message,combined,charger in (('register-read',b'\xb0',True,False),('reset-write',b'\xe0\x88',False,False),
                                  ('page-write',b'\xf0\x02\0\0\0',False,False),('word-write',b'\x00\x01\x02\x03\x04',False,False),
                                  ('charger-inherited-register-read',b'\x0b',True,True),
                                  ('charger-policy-disable-write',b'\x01\x0b',False,True)):
        inherited=(248,2,56,534,4)if charger else None
        configuration=configure(raw,symbols,message,combined_read=combined,charger=charger,inherited_state=inherited)
        writes=configuration['writes'];values={w['offset']:w['value'] for w in writes}
        fifo=bytes(w['value'] for w in writes if w['offset']==0)
        expected={0x10:0x3a if combined else 0x28,4:0xd6 if charger else 0x80,0x14:len(message),0x18:2 if combined else 1}
        expected.update({0x6c:1 if charger else 4} if combined else {0x1c:2})
        if any(values.get(offset)!=value for offset,value in expected.items()) or fifo!=message or any(w['bytes']!=2 for w in writes):
            raise ValueError('Original I2C short-transfer contract differs from the native protocol')
        if charger and values.get(8)!=15:raise ValueError('Original charger IRQ configuration differs')
        results.append({'id':name,'native_field_contract_matched':True,'inherited_state':inherited,**configuration})
    return {'schema':1,'kind':'original-i2c-configuration-models',
            'original_kernel_sha256':touch_check.KERNEL_SHA256,'input_clock_hz_modeled':68_250_000,
            'native_hardware_verified':False,'device_mutations':False,'results':results}
