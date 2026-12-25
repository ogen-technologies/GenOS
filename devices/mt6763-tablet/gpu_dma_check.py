"""Exact saved legacy PTE/JM ABI and pinned Mesa descriptor ABI. No USB/DMA."""
import hashlib
import json
import struct
import sys

import port
import gpu_check
import touch_check
from rng_check import original_kernel
from gpu_descriptors import load_v6,pack as pack_fields


def descriptor_reference():
    tree,lock,raw=load_v6()
    def pack(name,values):return pack_fields(tree,name,values)
    if tree.find("struct[@name='Job Header']").attrib.get('align')!='64':raise ValueError('Job alignment changed')
    if tree.find("aggregate[@name='Write Value Job']/section[@name='Payload']").attrib['offset']!='32':raise ValueError('Payload offset changed')
    nonce=0x0123456789abcdef
    values=[nonce^0x4f47454e47505531, ((nonce<<29)|(nonce>>35))&((1<<64)-1)^0xb8aabacc1f2e3d4c]
    words=[]
    for index in range(3):
        header=pack('Job Header',{'Is 64b':1,'Type':1 if index==0 else 2,'Index':index+1,'Suppress Prefetch':1})
        payload=0 if index==0 else pack('Write Value Job Payload',{'Address':0x102000+(index-1)*8,'Type':7,'Immediate Value':values[index-1]})
        words.extend(struct.unpack('<8Q',(header|(payload<<256)).to_bytes(64,'little')))
    golden=[int(v,16) for v in (port.BOARD/'reference/gpu-dma-jobs.hex').read_text().split()]
    if words!=golden:raise ValueError('Rust job fixture differs from the pinned descriptor ABI')
    return {'mesa_commit':lock['commit'],'xml_sha256':hashlib.sha256(raw).hexdigest(),
        'golden_words':[f'{v:016x}' for v in words],'public_nonce':nonce,'results':values}


def run(snapshot):
    _, raw=original_kernel(snapshot)
    gpu_check.inspect(raw,touch_check.symbols(raw))
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE
    from unicorn.arm64_const import (UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_X2,UC_ARM64_REG_X3,
        UC_ARM64_REG_X4,UC_ARM64_REG_SP,UC_ARM64_REG_LR,UC_ARM64_REG_PC)
    base=touch_check.VIRTUAL_BASE;cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
    cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw);cpu.mem_map(0x60000000,0x100000)
    context,atom,mmu,out,exit_pc=0x60001000,0x60008000,0x60010000,0x60050000,base+0x3fff000
    phase='pte';writes=[];reads=[];stop=0;read_value=0;bits=[];issues=[]
    windows=[(0x68bd70,0x68c61c),(0x696cb8,0x696d78),(0x6a4764,0x6a497c),
        (0x6a4aa8,0x6a4abc),(0x6ac1a4,0x6ac284),(0x6abc38,0x6abcec),(0x6a9804,0x6a9b8c)]
    def ret(value=0):
        cpu.reg_write(UC_ARM64_REG_X0,value);cpu.reg_write(UC_ARM64_REG_PC,cpu.reg_read(UC_ARM64_REG_LR))
    def instruction(_cpu,address,_size,_data):
        at=address-base
        if address==exit_pc or at==stop:cpu.emu_stop();return
        if phase in ('features','issues') and at==0x328d00:
            bit=cpu.reg_read(UC_ARM64_REG_X0);dest=cpu.reg_read(UC_ARM64_REG_X1)
            if dest!=context+(0x19f8 if phase=='features' else 0x19e8) or bit>=(30 if phase=='features' else 98):raise ValueError('Unexpected feature/issue setter')
            (bits if phase=='features' else issues).append(bit)
            dest+=(bit//64)*8;word,=struct.unpack('<Q',cpu.mem_read(dest,8))
            cpu.mem_write(dest,struct.pack('<Q',word|(1<<(bit%64))));ret();return
        if phase=='issues' and at==0x3acee8:ret();return
        if at==0x6a290c:
            reg=cpu.reg_read(UC_ARM64_REG_X1);reads.append(reg)
            if (phase=='power' and reg in (0x140,0x144)) or (phase=='flush' and reg==0x2428):ret(read_value);return
            raise ValueError('Unexpected DMA oracle read')
        if at==0x6a280c:
            if phase not in ('submit','power','flush'):raise ValueError('Unexpected DMA oracle write')
            writes.append([cpu.reg_read(UC_ARM64_REG_X1),cpu.reg_read(UC_ARM64_REG_X2)&0xffffffff]);ret();return
        if at==0x6ac864 and phase=='submit':ret(3);return # supplied shader availability, no PM service
        if at==0x3ad6b8 and phase=='flush':ret();return
        if not any(lo<=at<hi for lo,hi in windows):raise ValueError(f'DMA oracle escaped ABI windows: {at:x}')
    cpu.hook_add(UC_HOOK_CODE,instruction)
    def call(at,*args):
        for reg,v in zip((UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_X2,UC_ARM64_REG_X3,UC_ARM64_REG_X4),args):cpu.reg_write(reg,v)
        cpu.reg_write(UC_ARM64_REG_SP,0x600ff000);cpu.reg_write(UC_ARM64_REG_LR,exit_pc)
        cpu.emu_start(base+at,exit_pc,count=3_000_000,timeout=5_000_000)
        if cpu.reg_read(UC_ARM64_REG_PC) not in (exit_pc,base+stop):raise ValueError('DMA oracle exceeded bound')
    leaves=[]
    for address in (0x48015000,0x48016000):
        for flags in (0x32000,0x32004,0x32008,0x3200c):
            call(0x696cb8,out,address,flags)
            value,=struct.unpack('<Q',cpu.mem_read(out,8))
            expected=address|0x4d|((flags&4)<<5)|((flags&8)<<51)
            if value!=expected:raise ValueError('Legacy leaf access/NX attributes differ')
            leaves.append({'address':address,'flags':flags,'pte':value})
    call(0x696d5c,out,0x48012000)
    if struct.unpack('<Q',cpu.mem_read(out,8))[0]!=0x48012003:raise ValueError('Legacy table link differs')
    phase='features';cpu.mem_write(context+0x18ac,struct.pack('<I',0x60a00002));call(0x68bd70,context)
    if 26 in bits or not {0,22,23}<=set(bits):raise ValueError('Exact job feature selection differs')
    phase='issues';call(0x68bf50,context)
    if cpu.reg_read(UC_ARM64_REG_X0)!=0:raise ValueError('GPU revision issues were not identified')
    phase='submit';stop=0x6a497c
    # Original code intersects availability with the per-slot policy array at
    # 0x110 + slot*8. Supply the same observed two-core mask for JS0 and JS1.
    cpu.mem_write(context+0x110,struct.pack('<2Q',3,3));cpu.mem_write(context+0x1da0,b'\4') # full flushes, reduction disabled
    cpu.mem_write(atom+0x38,struct.pack('<Q',mmu))
    submissions=[]
    for index in range(3):
        writes.clear();cpu.mem_write(atom+0xc8,struct.pack('<Q',0x100000+index*64))
        call(0x6a4764,context,atom,0)
        cfg=0x83b00 if index%2==0 else 0x83300
        expected=[[0x1840,0x100000+index*64],[0x1844,0],[0x1850,3],[0x1854,0],[0x1858,cfg],[0x1870,0]]
        if writes!=expected:raise ValueError(f'Exact JM submission prefix differs: {writes!r}')
        stop=0x6a4abc;call(0x6a4aa8)
        if writes[-1]!=[0x1860,1]:raise ValueError('Exact START command differs')
        submissions.append(list(writes));stop=0x6a497c
    vertex_submissions=[]
    for index,head in enumerate((0x100040,0x100100)):
        writes.clear();cpu.mem_write(atom+0xc8,struct.pack('<Q',head))
        call(0x6a4764,context,atom,1)
        cfg=0x83b00 if index==0 else 0x83300
        expected=[[0x18c0,head],[0x18c4,0],[0x18d0,3],[0x18d4,0],[0x18d8,cfg],[0x18f0,0]]
        if writes!=expected:raise ValueError(f'Exact JS1 submission prefix differs: {writes!r}')
        stop=0x6a4abc;call(0x6a4aa8)
        if writes[-1]!=[0x18e0,1]:raise ValueError('Exact JS1 START command differs')
        vertex_submissions.append(list(writes));stop=0x6a497c
    phase='power';stop=0;power=[]
    for op,reg in ((0x80,0x180),(0xc0,0x1c0)):
        writes.clear();reads.clear();call(0x6ac1a4,context,0x100,3,op)
        if writes!=[[reg,3]] or reads!=[0x140,0x144]:raise ValueError('Shader mask power command differs')
        power.append(list(writes))
    phase='flush';writes.clear();reads.clear();call(0x6a9804,context,mmu,0x100,4,5)
    if writes!=[[0x2410,0x10000d],[0x2414,0],[0x2418,2],[0x2418,5]]:raise ValueError(f'Exact AS flush differs: {writes!r}')
    return {'schema':1,'kind':'exact-original-gpu-dma-abi','passed':True,'device_mutations':False,
        'native_hardware_tested':False,'registers_synthetic':True,'kernel_sha256':gpu_check.KERNEL_SHA256,
        'leaf_cases':leaves,'table_link':0x48012003,'issue_bits':issues,'submission_cases':submissions,'shader_commands':power,
        'as_flush_commands':writes,'vertex_submission_cases':vertex_submissions,
        'scheduler_services_executed':False,'descriptor_abi':descriptor_reference(),
        'native_strategy':'three bounded JS0 jobs; no shader; no address supplied by applications',
        'dma_verified':False,'accelerated_ready':False}


if __name__=='__main__':
    import argparse
    from pathlib import Path
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--snapshot',required=True,type=Path)
    print(json.dumps(run(p.parse_args().snapshot),indent=2))
