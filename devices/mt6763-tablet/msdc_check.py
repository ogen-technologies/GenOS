"""Bound the native register snapshot against the exact original dump loop.

Only synthetic MMIO reads execute here. Neither a card nor a block transfer is
emulated. The first original register loop stops before any optional debug IO.
"""
import struct
import sys
import port
import touch_check
from rng_check import original_kernel
from device_support.discovery import dtb
from device_support.discovery.bundle import read

OFFSETS=(0,4,8,0xc,0x10,0x14,0x30,0x3c,0x98,0x110,0x114)

def run(snapshot):
    _,raw=original_kernel(snapshot);symbols=touch_check.symbols(raw)
    nodes=dtb.parse(read(snapshot/'runtime.dtb',0x80000)).nodes
    props=nodes.get('/msdc@11230000',{})
    expected={'compatible':b'mediatek,msdc\0','reg':struct.pack('>QQ',0x11230000,0x10000),
              'bus-width':struct.pack('>I',8),'non-removable':b'','status':b'okay\0',
              'clocks':struct.pack('>IIII',5,32,5,29)}
    if any(props.get(key)!=value for key,value in expected.items()):
        raise ValueError('Exact internal boot eMMC contract differs')
    gates=[]
    for address,identifier,bit,name in ((0x112eb28,29,2,b'infra_msdc0'),(0x112ebb8,32,6,b'infra_msdc0_sck')):
        descriptor=struct.unpack_from('<6Q',raw,address)
        if (descriptor[0]!=identifier or descriptor[3]!=touch_check.VIRTUAL_BASE+0xd6aeec
            or descriptor[4]!=bit or descriptor[5]!=touch_check.VIRTUAL_BASE+0xd6a800
            or struct.unpack_from('<3I',raw,0xd6aeec)!=(0x94,0x8c,0x88)):
            raise ValueError('Original MSDC clock gate contract differs')
        offset=descriptor[1]-touch_check.VIRTUAL_BASE
        if raw[offset:raw.index(b'\0',offset)]!=name:raise ValueError('Original MSDC gate name differs')
        gates.append({'id':identifier,'status_offset':0x94,'bit':bit,'probe_writes':False})
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UcError,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE,UC_HOOK_MEM_READ,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_SP,UC_ARM64_REG_LR,UC_ARM64_REG_PC
    base=touch_check.VIRTUAL_BASE;mmio=0x11230000;scratch=0x60000000;stop=base+0x94a040
    cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
    for address,size in ((base,0x4000000),(scratch,0x10000),(0x62000000,0x10000),(mmio,0x10000)):cpu.mem_map(address,size)
    cpu.mem_write(base,raw);cpu.mem_write(scratch+0x78,struct.pack('<Q',mmio))
    table=[]
    for index in range(256):
        value=struct.unpack_from('<H',raw,0x183d7a8+index*2)[0]
        if value==65535:break
        table.append(value)
    else:raise ValueError('Original MSDC register table is unbounded')
    if not set(OFFSETS)<=set(table) or 0x1c in OFFSETS:
        raise ValueError('Native snapshot includes an unestablished or FIFO data register')
    names={offset:name for name,_kind,offset in symbols};reads=[];calls=[]
    def step(_cpu,address,_size,_user):
        if address==stop:cpu.emu_stop();return
        offset=address-base
        if offset in names and offset!=0x949f1c:
            calls.append(names[offset]);cpu.reg_write(UC_ARM64_REG_X0,0)
            cpu.reg_write(UC_ARM64_REG_PC,cpu.reg_read(UC_ARM64_REG_LR))
    def access(_cpu,access,address,size,value,_user):
        if mmio<=address<mmio+0x10000:
            if access!=16 or size!=4:raise ValueError('Original passive loop attempted a non-read word access')
            reads.append(address-mmio)
    for register,value in ((UC_ARM64_REG_X0,scratch),(UC_ARM64_REG_X1,0),(UC_ARM64_REG_SP,0x6200f000),
                           (UC_ARM64_REG_LR,base+0x3fff000)):cpu.reg_write(register,value)
    cpu.hook_add(UC_HOOK_CODE,step);cpu.hook_add(UC_HOOK_MEM_READ|UC_HOOK_MEM_WRITE,access)
    try:cpu.emu_start(base+0x949f1c,stop+4,count=300000,timeout=2_000_000)
    except UcError as error:raise ValueError('Original passive MSDC loop model failed') from error
    if cpu.reg_read(UC_ARM64_REG_PC)!=stop or reads!=table:
        raise ValueError('Original passive register loop differs from its established table')
    return {'schema':1,'kind':'original-msdc-passive-register-model','original_kernel_sha256':touch_check.KERNEL_SHA256,
            'native_snapshot_offsets':list(OFFSETS),'original_read_offsets':reads,'clock_gates':gates,'stubbed_calls':sorted(set(calls)),
            'physical_controller_verified':False,'card_commands':False,'device_mutations':False}
