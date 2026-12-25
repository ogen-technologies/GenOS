"""Execute the saved GPU clock/shutdown protocol on synthetic MMIO, never USB."""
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
    gpu_check.dependency_contract(raw, symbols)
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2,
        UC_ARM64_REG_X3, UC_ARM64_REG_X4, UC_ARM64_REG_X5, UC_ARM64_REG_X6,
        UC_ARM64_REG_X7, UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)
    regs = (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2, UC_ARM64_REG_X3,
            UC_ARM64_REG_X4, UC_ARM64_REG_X5, UC_ARM64_REG_X6, UC_ARM64_REG_X7)
    base = touch_check.VIRTUAL_BASE
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000);cpu.mem_write(base, raw)
    stack, mfg = 0x60000000, 0x13000000
    cpu.mem_map(stack, 65536);cpu.mem_map(mfg, 4096)
    context, gate, regmap, exit_pc = stack+0x1000, stack+0x4000, stack+0x5000, base+0x3fff000
    entries = [0x10fef8c, 0x10ff4a8, 0x9b1af8, 0x9b1b28, 0x9b1b54, 0x6ad694]
    windows = [(start,min(at for _name,kind,at in symbols if at>start and kind.lower()=='t')) for start in entries]
    phase = 'descriptor';constructor=[];writes=[];gate_calls=[];values={}
    def ret(value=0):
        cpu.reg_write(UC_ARM64_REG_X0,value);cpu.reg_write(UC_ARM64_REG_PC,cpu.reg_read(UC_ARM64_REG_LR))
    def write_value(offset,value):
        writes.append([offset,value]);values[offset]=value
        if offset==4:values[0]=values.get(0,0)|value
        if offset==8:values[0]=values.get(0,0)&~value
    def instruction(_cpu,address,_size,_data):
        at=address-base
        if address==exit_pc:cpu.emu_stop();return
        if phase=='descriptor':
            if at==0x80b4d8:ret(regmap);return
            if at==0x10ff4a8:constructor.append([cpu.reg_read(r) for r in regs]);ret(gate);return
        if phase=='constructor':
            if at==0x179964:ret(gate);return
            if at==0x9aaabc:
                if cpu.reg_read(UC_ARM64_REG_X1)!=gate:raise ValueError('Unexpected clock registration')
                ret(gate);return
        if at==0x3cb0a0:
            if cpu.reg_read(UC_ARM64_REG_X0)!=regmap:raise ValueError('Foreign regmap')
            offset,value=cpu.reg_read(UC_ARM64_REG_X1),cpu.reg_read(UC_ARM64_REG_X2)
            if offset not in (4,8) or value!=0x400:raise ValueError('Unexpected GPU clock mutation')
            write_value(offset,value);ret();return
        if at==0x3cc1b4:
            if cpu.reg_read(UC_ARM64_REG_X0)!=regmap or cpu.reg_read(UC_ARM64_REG_X1)!=0:
                raise ValueError('Unexpected gate status address')
            cpu.mem_write(cpu.reg_read(UC_ARM64_REG_X2),struct.pack('<I',values[0]));ret();return
        if phase=='shutdown':
            if at in (0x673158,0xc532e4,0x66b064,0x3de53c,0x6733e0,0x9a853c,0x3dc2b0,0xc5355c):
                ret();return
            if at==0x9a8b80:
                if cpu.reg_read(UC_ARM64_REG_X0)!=gate:raise ValueError('Unexpected parent clock')
                gate_calls.append('disable')
                cpu.reg_write(UC_ARM64_REG_PC,base+0x9b1b28);return
        if not any(lo<=at<hi for lo,hi in windows):
            raise ValueError(f'GPU clock oracle left its exact CPU windows: {at:x}')
    def read(_cpu,_access,address,size,_value,_data):
        if mfg<=address<mfg+4096:
            offset=address-mfg
            if size!=4 or offset not in values:raise ValueError('Unexpected MFG read')
            cpu.mem_write(address,struct.pack('<I',values[offset]))
    def write(_cpu,_access,address,size,value,_data):
        if mfg<=address<mfg+4096:
            offset=address-mfg
            if size!=4 or offset not in (0xb0,0x10,0x180):raise ValueError('Unexpected shutdown write')
            write_value(offset,value)
    cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_READ,read);cpu.hook_add(UC_HOOK_MEM_WRITE,write)
    def call(at,args=(),count=20000):
        for r,value in zip(regs,args):cpu.reg_write(r,value)
        cpu.reg_write(UC_ARM64_REG_SP,stack+0xf000);cpu.reg_write(UC_ARM64_REG_LR,exit_pc)
        cpu.emu_start(base+at,exit_pc,count=count,timeout=1_000_000)
        return cpu.reg_read(UC_ARM64_REG_PC)==exit_pc
    cpu.mem_write(context,struct.pack('<Q',stack+0x2000))
    if not call(0x10fef8c,(stack+0x3000,base+0x112fc68,1,context)):
        raise ValueError('Clock descriptor did not register')
    expected=[base+0x1005560,base+0x1004df9,regmap,4,8,0,10,base+0xd6a800]
    if constructor!=[expected]:raise ValueError('Original clock descriptor/bit/operations differ')
    phase='constructor'
    if not call(0x10ff4a8,constructor[0]):raise ValueError('Clock object constructor failed')
    if struct.unpack('<3IB',cpu.mem_read(gate+0x20,13))!=(4,8,0,10):
        raise ValueError('Clock object layout differs')
    phase='gate';values[0]=0x400;writes.clear()
    if not call(0x9b1af8,(gate,)) or writes!=[[8,0x400]]:raise ValueError('Enable sequence differs')
    if not call(0x9b1b54,(gate,)) or cpu.reg_read(UC_ARM64_REG_X0)!=1:raise ValueError('Enabled status polarity differs')
    cpu.mem_write(context,bytes(64));cpu.mem_write(context+0x30,struct.pack('<Q',gate))
    cpu.mem_write(base+0x1a20e30,struct.pack('<Q',context));cpu.mem_write(base+0x1a20e38,struct.pack('<Q',mfg))
    phase='shutdown';cases=[]
    expected_preface=[[0xb0,0x12340000],[0x10,0x40020008],[0x180,0xabcd0003]]
    for idle in (4,0):
        values.clear();values.update({0:0,0xb0:0x12340001,0x10:0x40000008,0x180:0xabcd0055,0x188:idle})
        writes.clear();gate_calls.clear()
        completed=call(0x6ad694)
        expected_writes=expected_preface+([[4,0x400]] if idle else [])
        if completed!=bool(idle) or writes!=expected_writes or gate_calls!=(['disable'] if idle else []):
            raise ValueError('Original idle-before-clock shutdown ordering differs')
        cases.append({'idle_status':idle,'completed':completed,'writes':list(writes),'gate_calls':list(gate_calls)})
    return {'schema':1,'kind':'exact-original-gpu-clock-shutdown','passed':True,
        'kernel_sha256':gpu_check.KERNEL_SHA256,'device_mutations':False,'native_hardware_tested':False,
        'acknowledgements_synthetic':True,'clock_bit':10,'set_offset':4,'clear_offset':8,'status_offset':0,
        'shutdown_preface':expected_preface,'cases':cases}


if __name__=='__main__':
    import argparse
    from pathlib import Path
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--snapshot',type=Path,required=True)
    args=p.parse_args();print(json.dumps(run(args.snapshot),indent=2))
