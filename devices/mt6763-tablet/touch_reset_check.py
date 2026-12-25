"""Replay the exact original GSL reset routine with synthetic bus/delay calls."""
import sys
import port
import touch_check
from rng_check import original_kernel


def run(snapshot):
    _,raw=original_kernel(snapshot);touch_check.symbols(raw)
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UcError,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE
    from unicorn.arm64_const import (UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_X2,
                                    UC_ARM64_REG_X3,UC_ARM64_REG_SP,UC_ARM64_REG_LR,UC_ARM64_REG_PC)
    base=touch_check.VIRTUAL_BASE;exit_address=base+0x3fff000;scratch=0x60000000
    cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM);cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
    cpu.mem_map(scratch,65536)
    for register,value in ((UC_ARM64_REG_X0,scratch),(UC_ARM64_REG_SP,scratch+0xf000),(UC_ARM64_REG_LR,exit_address)):
        cpu.reg_write(register,value)
    operations=[];window=(0x8a955c,0x8a964c);stop=exit_address;prefix=False
    def returned():
        cpu.reg_write(UC_ARM64_REG_X0,0);cpu.reg_write(UC_ARM64_REG_PC,cpu.reg_read(UC_ARM64_REG_LR))
    def step(_cpu,address,_size,_user):
        if address==stop:cpu.emu_stop();return
        offset=address-base
        if offset==0x8bc734:
            register=cpu.reg_read(UC_ARM64_REG_X1);size=cpu.reg_read(UC_ARM64_REG_X2);pointer=cpu.reg_read(UC_ARM64_REG_X3)
            if size not in (1,4) or not scratch<=pointer<=scratch+65536-size:
                raise ValueError('Original reset bus call exceeds its scratch contract')
            operations.append({'write':register,'data':bytes(cpu.mem_read(pointer,size)).hex()});returned()
        elif prefix and offset==0x8bc680:
            register=cpu.reg_read(UC_ARM64_REG_X1);size=cpu.reg_read(UC_ARM64_REG_X2);pointer=cpu.reg_read(UC_ARM64_REG_X3)
            if register!=0xf0 or size!=1 or not scratch<=pointer<scratch+65536:
                raise ValueError('Original register self-test read exceeds its contract')
            operations.append({'read':register,'bytes':size});cpu.mem_write(pointer,b'\x12');returned()
        elif prefix and offset==0x8a65ac:
            pin=cpu.reg_read(UC_ARM64_REG_X0);value=cpu.reg_read(UC_ARM64_REG_X1)
            if pin!=0 or value not in (0,1):raise ValueError('Unexpected original self-test reset')
            operations.append({'reset_level':value});returned()
        elif prefix and offset==0x9a2c4:returned()
        elif offset==0xb44e4:
            duration=cpu.reg_read(UC_ARM64_REG_X0)
            if duration>100:raise ValueError('Unexpected original reset delay')
            operations.append({'delay_ms':duration});returned()
        elif not window[0]<=offset<window[1]:
            raise ValueError('Original reset left its established instruction window')
    cpu.hook_add(UC_HOOK_CODE,step)
    try:cpu.emu_start(base+0x8a955c,exit_address,timeout=2_000_000,count=100_000)
    except UcError as error:raise ValueError('Original GSL reset model failed') from error
    expected=[{'write':0xe0,'data':'88'},{'delay_ms':20},{'write':0xe4,'data':'04'},
              {'delay_ms':10},{'write':0xbc,'data':'00000000'},{'delay_ms':10},
              {'write':0xf0,'data':'0000fe01'},{'write':0x78,'data':'05000080'},{'delay_ms':5}]
    if operations!=expected or cpu.reg_read(UC_ARM64_REG_PC)!=exit_address:
        raise ValueError('Original GSL reset differs from the complete native sequence')
    reset_operations=operations;operations=[];prefix=True;window=(0x8a9700,0x8a97fc);stop=base+window[1]
    for register,value in ((UC_ARM64_REG_X0,scratch),(UC_ARM64_REG_SP,scratch+0xf000),(UC_ARM64_REG_LR,exit_address)):
        cpu.reg_write(register,value)
    try:cpu.emu_start(base+window[0],stop+4,timeout=2_000_000,count=100_000)
    except UcError as error:raise ValueError('Original register self-test model failed') from error
    expected=[{'reset_level':0},{'delay_ms':20},{'reset_level':1},{'delay_ms':20},
              {'read':0xf0,'bytes':1},{'delay_ms':2},{'write':0xf0,'data':'12'},
              {'delay_ms':2},{'read':0xf0,'bytes':1}]
    if operations!=expected or cpu.reg_read(UC_ARM64_REG_PC)!=stop:
        raise ValueError('Original register self-test differs from the native diagnostic')
    return {'original_kernel_sha256':touch_check.KERNEL_SHA256,'operations':reset_operations,
            'register_test_prefix':operations,
            'native_sequence_matched':True,'physical_controller_verified':False,'device_mutations':False}
