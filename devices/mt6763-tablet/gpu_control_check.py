"""Exact saved reset/property ABI on synthetic registers. No USB or native IRQ."""
import json
import struct
import sys

import port
import gpu_check
import touch_check
from rng_check import original_kernel


def run(snapshot):
    _, raw = original_kernel(snapshot)
    symbols = touch_check.symbols(raw)
    gpu_check.inspect(raw, symbols)
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2,
        UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)
    base = touch_check.VIRTUAL_BASE
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000);cpu.mem_write(base, raw)
    stack = 0x60000000;cpu.mem_map(stack, 65536)
    context, output, exit_pc = stack+0x1000, stack+0x5000, base+0x3fff000
    offsets = [int(v,16) for v in (port.BOARD/'reference/gpu-control-properties.txt').read_text().splitlines()]
    if len(offsets)!=41 or len(set(offsets))!=41:raise ValueError('Bounded capability reference required')
    phase='properties';reads=[];writes=[];timers=[];mode='normal';hard_reset=False
    windows=[(0x6a2c7c,0x6a2f28),(0x6abdf4,0x6abfe4),(0x6a2a08,0x6a2b00),(0x6ab1e4,0x6ab28c)]
    def ret(value=0):
        cpu.reg_write(UC_ARM64_REG_X0,value);cpu.reg_write(UC_ARM64_REG_PC,cpu.reg_read(UC_ARM64_REG_LR))
    def instruction(_cpu,address,_size,_data):
        nonlocal hard_reset
        at=address-base
        if address==exit_pc:cpu.emu_stop();return
        if at==0x6a290c:
            offset=cpu.reg_read(UC_ARM64_REG_X1);reads.append(offset)
            if phase=='properties':
                if offset not in offsets:raise ValueError('Unexpected property register')
                ret(0xb0000000+offset);return
            if phase!='reset' or offset!=0x20:raise ValueError('Unexpected reset status read')
            ret(0x100 if mode=='late-bit' else 0);return
        if at==0x6a280c:
            offset,value=cpu.reg_read(UC_ARM64_REG_X1),cpu.reg_read(UC_ARM64_REG_X2)&0xffffffff
            if phase=='mask' and offset==0x1008:cpu.emu_stop();return
            if phase=='reset' and (offset,value)==(0x30,2):
                # Observe the original's fallback, never copy it into the native
                # probe. A failed soft reset must return an unqualified result.
                hard_reset=True;cpu.emu_stop();return
            if (offset,value) not in ((0x30,1),(0x28,0x100),(0x24,0x100),(0x28,0),(0x24,0x10581)):
                raise ValueError('Unexpected GPU control mutation')
            writes.append([offset,value]);ret();return
        if at==0xb50b0 and phase=='reset':
            timers.append(cpu.reg_read(UC_ARM64_REG_X1))
            timer=cpu.reg_read(UC_ARM64_REG_X0)
            cpu.mem_write(timer+0x40,bytes([mode!='normal']))
            cpu.mem_write(context+0x165,b'\1');ret();return
        if phase=='reset' and at in (0xb5934,0xb57d0,0x3ad6b8):ret();return
        if phase=='ack' and at==0x6abd08:ret();return
        if phase=='mask' and at==0xc56420:ret();return
        if not any(lo<=at<hi for lo,hi in windows):
            raise ValueError(f'GPU control oracle escaped exact CPU windows: {at:x}')
    cpu.hook_add(UC_HOOK_CODE,instruction)
    def call(at,arg=0):
        cpu.reg_write(UC_ARM64_REG_X0,context);cpu.reg_write(UC_ARM64_REG_X1,arg)
        cpu.reg_write(UC_ARM64_REG_SP,stack+0xf000);cpu.reg_write(UC_ARM64_REG_LR,exit_pc)
        cpu.emu_start(base+at,exit_pc,count=20000,timeout=1_000_000)
        return cpu.reg_read(UC_ARM64_REG_PC)==exit_pc
    if not call(0x6a2c7c,output) or len(reads)!=41 or set(reads)!=set(offsets):
        raise ValueError('Original full property getter did not complete exactly')
    actual=struct.unpack('<41I',cpu.mem_read(output,164))
    if list(actual)!=[0xb0000000+x for x in offsets]:raise ValueError('Property ABI differs from native canonical layout')
    property_order=list(reads)
    phase='reset';cases=[]
    for mode in ('normal','late-bit','timeout'):
        reads.clear();writes.clear();timers.clear();hard_reset=False
        cpu.mem_write(context+0x165,b'\0')
        completed=call(0x6abdf4)
        result=cpu.reg_read(UC_ARM64_REG_X0)&0xffffffff
        if writes!=[[0x30,1],[0x28,0x100]] or timers!=[500_000_000]:
            raise ValueError('Original soft reset command/deadline changed')
        if (completed != (mode!='timeout') or hard_reset != (mode=='timeout')
                or (mode=='normal' and (result!=0 or reads))
                or (mode=='late-bit' and (result!=0xffffffea or reads!=[0x20]))):
            raise ValueError('Original reset completion/timeout interpretation changed')
        cases.append({'mode':mode,'completed':completed,'writes':list(writes),
            'reads':list(reads),'deadline_ns':timers[0],'hard_reset_reached_but_not_executed':hard_reset})
    phase='ack';writes.clear()
    if not call(0x6a2a08,0x100) or writes!=[[0x24,0x100]]:
        raise ValueError('Reset-completed acknowledgement differs')
    phase='mask';writes.clear()
    if call(0x6ab1e4) or writes!=[[0x28,0],[0x24,0x10581]]:
        raise ValueError('Original masking prefix differs')
    return {'schema':1,'kind':'exact-original-gpu-control-abi','passed':True,
        'kernel_sha256':gpu_check.KERNEL_SHA256,'device_mutations':False,
        'native_hardware_tested':False,'irq_delivery_tested':False,'services_stubbed':True,
        'acknowledgements_synthetic':True,'property_offsets':offsets,'original_property_read_order':property_order,
        'reset_cases':cases,'reset_command':1,'reset_completed_bit':8,
        'native_interrupt_mask':0,'native_hard_reset_allowed':False,
        'native_strategy':'bounded masked polling; no job/MMU pages mapped'}


if __name__=='__main__':
    import argparse
    from pathlib import Path
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--snapshot',required=True,type=Path)
    args=p.parse_args();print(json.dumps(run(args.snapshot),indent=2))
