"""Legacy Recovery partition comparison, not an SP Flash Tool installation map.

The exact checker compares ordered names and START byte offsets through userdata.
Its reads of sysfs and its temporary extraction are simulated here. There is no
storage writer, bypass flag, empty map or user-provided partition layout.
"""
import hashlib
import re
import struct
import sys
import port
if str(port.ROOT/'scripts') not in sys.path:
    sys.path.insert(0,str(port.ROOT/'scripts'))
from device_support.discovery.bundle import read

RECOVERY_EXECUTABLE_SHA='0f0815ba760e97dd208a44767720b31ea88491a42e27b36de84be021f255e712'
# Independent native dual-GPT capture, never the counterfeit Fastboot sizes.
GPT_ARRAY_SHA='6a577d56353affad96bdc9c668b2606624f3127f9a3d2a8466eb24632201de33'
SCATTER_NAME='scatter.txt'


def partitions():
    path=port.ROOT/'state/devices/mt6763-tablet/diagnostics/gpt-reference-20261107T232300Z/primary-array.bin'
    raw=read(path,16384)
    if len(raw)!=16384 or hashlib.sha256(raw).hexdigest()!=GPT_ARRAY_SHA:
        raise ValueError('Exact native GPT capture required for reference comparison')
    rows=[];names=set();end=63
    for i in range(35):
        row=raw[i*128:(i+1)*128]
        start,last=struct.unpack_from('<QQ',row,32)
        name=row[56:128].decode('utf-16le').rstrip('\0')
        if (not re.fullmatch('[a-z0-9_]{1,31}',name) or name in names
                or start!=end+1 or last<start):raise ValueError('Noncanonical reference partition geometry')
        names.add(name);end=last;rows.append((name,start,last-start+1))
    if rows[23]!=('boot',811008,65536) or rows[33]!=('userdata',16515072,44523487):
        raise ValueError('Known BOOT/userdata boundaries changed')
    return tuple(rows)


def content():
    # The firmware stops at userdata; flashinfo is deliberately outside this ABI.
    return ''.join(f'{name} 0x{start*512:x}\n' for name,start,_ in partitions()[:34]).encode('ascii')


def execute(raw, scatter, *, present=True, device_rows=None):
    if hashlib.sha256(raw).hexdigest()!=RECOVERY_EXECUTABLE_SHA:
        raise ValueError('Exact reference Recovery executable required')
    if len(scatter)>4096:raise ValueError('Bounded partition comparison metadata required')
    rows=partitions() if device_rows is None else device_rows
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0 as X0,UC_ARM64_REG_X1 as X1,
        UC_ARM64_REG_X2 as X2,UC_ARM64_REG_X3 as X3,UC_ARM64_REG_X4 as X4,UC_ARM64_REG_X5 as X5,
        UC_ARM64_REG_SP as SP,UC_ARM64_REG_LR as LR,UC_ARM64_REG_PC as PC,UC_ARM64_REG_TPIDR_EL0 as TLS)
    cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
    cpu.mem_map(0x400000,0x260000);cpu.mem_write(0x400000,raw)
    scratch=0x70000000;cpu.mem_map(scratch,0x400000)
    stop=0x71000000;cpu.mem_map(stop,4096)
    stack=scratch+0x3f0000;heap=scratch+0x10000
    cpu.reg_write(SP,stack);cpu.reg_write(LR,stop);cpu.reg_write(TLS,scratch+0x1000)
    cpu.reg_write(X0,123)  # Only this synthetic ZIP archive can be opened.
    cpu.mem_write(0x6403e0,struct.pack('<ii',1,1))  # Exact known eMMC/GPT classification.
    cpu.mem_write(0x63ef68,struct.pack('<Q',scratch+0x2000))
    cpu.mem_write(scratch+0x2000,struct.pack('<Q',scratch+0x2100))
    cpu.mem_write(scratch+0x2100,struct.pack('<Q',scratch+0x2200))
    cpu.mem_write(scratch+0x2260,struct.pack('<Q',stop+4))  # UI print callback.
    paths={'/tmp/scatter':scatter}
    for index,(name,start,count) in enumerate(rows,1):
        prefix=f'/sys/class/block/mmcblk0p{index}'
        paths.update({prefix+'/uevent':f'PARTNAME={name}\n'.encode(),
                      prefix+'/start':f'{start}\n'.encode(),prefix+'/size':f'{count}\n'.encode()})
    files={};opened=[];temporary=[];logs=[];allocations={};freed=set();zip_names={}
    def text(address,maximum=4096):
        data=bytes(cpu.mem_read(address,maximum));end=data.find(b'\0')
        if end<0:raise ValueError('Unbounded reference string')
        return data[:end]
    def returned(value=0):cpu.reg_write(X0,value&((1<<64)-1));cpu.reg_write(PC,cpu.reg_read(LR))
    def instruction(_cpu,address,_size,_data):
        nonlocal heap
        if address==stop:cpu.emu_stop();return
        a=[cpu.reg_read(r) for r in (X0,X1,X2,X3,X4,X5)]
        if address==stop+4:
            logs.append(text(a[1],256).decode());returned();return
        if address==0x54f9f0: # memset
            if a[2]>4096:raise ValueError('Oversized reference memset')
            cpu.mem_write(a[0],bytes([a[1]&255])*a[2]);returned(a[0]);return
        if address==0x460f08:
            if text(a[1])!=b'scatter.txt':raise ValueError('Foreign ZIP member')
            zip_names[a[0]]=b'scatter.txt';returned(a[0]);return
        if address==0x45ff30:
            if a[0]!=123 or zip_names.get(a[1])!=b'scatter.txt':raise ValueError('Foreign ZIP lookup')
            returned(0 if present else -1);return
        if address==0x460c80:
            if a[0]!=123 or a[2]!=40:raise ValueError('Foreign ZIP extraction')
            temporary.append('extract-to-ram');returned();return
        if address in (0x554d28,0x552cf8):
            if text(a[0])!=b'/tmp/scatter':raise ValueError('Unexpected reference write path')
            temporary.append('unlink-in-ram' if address==0x554d28 else 'create-in-ram')
            returned(0 if address==0x554d28 else 40);return
        if address==0x550aa0:
            if a[0]!=40:raise ValueError('Foreign temporary descriptor')
            returned();return
        if address==0x56a250:
            path=text(a[0]).decode();mode=text(a[1])
            if mode!=b'r' or not (path=='/tmp/scatter' or re.fullmatch(r'/sys/class/block/mmcblk0p[0-9]+/(uevent|start|size)',path)):
                raise ValueError('Reference attempted a non-read-only stream')
            opened.append(path)
            if path not in paths:returned();return
            fd=100+len(opened);files[fd]=iter(paths[path].splitlines(keepends=True));returned(fd);return
        if address==0x5552e8:
            if a[1]!=256 or a[3]!=256 or a[2] not in files:raise ValueError('Unexpected reference line read')
            line=next(files[a[2]],None)
            if line is None:returned();return
            if len(line)>=a[1]:raise ValueError('Reference line exceeds its buffer')
            cpu.mem_write(a[0],line+b'\0');returned(a[0]);return
        if address==0x56a890:
            if a[0] not in files:raise ValueError('Unknown reference stream')
            del files[a[0]];returned();return
        if address==0x5710d8:
            if a[0] not in (72,256,4096):raise ValueError('Unexpected reference allocation')
            result=heap;heap=(heap+a[0]+15)&~15
            if heap>=scratch+0x300000:raise ValueError('Reference allocator exceeded model budget')
            allocations[result]=a[0];cpu.mem_write(result,bytes(a[0]));returned(result);return
        if address==0x5710c0:
            if a[0] not in allocations or a[0] in freed:raise ValueError('Invalid reference free')
            freed.add(a[0]);returned();return
        if address in (0x54fcc0,0x561e38):
            left,right=text(a[0]),text(a[1])
            if address==0x561e38:left,right=left.lower(),right.lower()
            returned((left>right)-(left<right));return
        if address==0x562050:
            where=text(a[0]).find(text(a[1]));returned(0 if where<0 else a[0]+where);return
        if address==0x555980:
            value=text(a[1]);n=a[2]
            if n!=4095 or len(value)!=a[4]-1:raise ValueError('Unexpected reference path copy')
            cpu.mem_write(a[0],value+bytes(n-len(value)));returned(a[0]);return
        if address==0x451780:
            fmt=text(a[3]);value=text(a[4])
            if fmt==b'%s':result=value
            elif fmt in (b'%s%d/uevent',b'%s%d/start',b'%s%d/size'):
                result=(fmt.decode()%(value.decode(),a[5])).encode()
            else:raise ValueError('Unknown reference formatter')
            if len(result)>=min(a[1],a[2]):raise ValueError('Reference formatted path overflow')
            cpu.mem_write(a[0],result+b'\0');returned(len(result));return
        if address==0x56c0e8:
            fmt=text(a[1]);value=text(a[0])
            if fmt==b'%31s %31s':
                values=value.split()
                if len(values)!=2 or any(len(x)>31 for x in values):raise ValueError('Invalid scatter row')
                cpu.mem_write(a[2],values[0]+b'\0');cpu.mem_write(a[3],values[1]+b'\0');returned(2)
            elif fmt==b'PARTNAME=%63s' and value.startswith(b'PARTNAME='):
                cpu.mem_write(a[2],value[9:].strip()+b'\0');returned(1)
            elif fmt==b'%255s':cpu.mem_write(a[2],value.strip()+b'\0');returned(1)
            else:raise ValueError('Unknown reference scanner')
            return
        if address==0x553d40:
            if a[1] or a[2]!=10:raise ValueError('Unexpected reference integer conversion')
            returned(int(text(a[0]),10));return
        if address in (0x56bc68,0x56bb68):logs.append(text(a[0],256).decode());returned();return
        if not (0x419b60<=address<0x419dc4 or 0x476260<=address<0x47717c):
            raise ValueError(f'Unmodeled reference call {address:x}; no host I/O is forwarded')
    def written(_cpu,_access,address,size,_value,_data):
        if not (scratch<=address<address+size<=scratch+0x400000
                or 0x642994<=address<address+size<=0x6429b4):
            raise ValueError('Reference checker attempted an unexpected memory write')
    cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_WRITE,written)
    cpu.emu_start(0x419b60,stop,timeout=5_000_000,count=500_000)
    if cpu.reg_read(PC)!=stop or files or len(allocations)!=len(freed):
        raise ValueError('Reference partition checker did not terminate cleanly')
    return {'returncode':cpu.reg_read(X0),'read_paths':opened,'temporary_ram_operations':temporary,
            'log_messages':logs,'flash_write_requested':False,'native_hardware_tested':False}


def check(raw):
    scatter=content();rows=partitions()
    cases={}
    variants=(('exact',scatter,{}),('missing',scatter,{'present':False}),('empty',b'',{}),
              ('changed-offset',scatter.replace(b'boot_para 0x8000',b'boot_para 0x8200'),{}),
              ('changed-name',scatter.replace(b'boot_para',b'boot_fake'),{}),
              ('device-drift',scatter,{'device_rows':((*rows[0][:1],rows[0][1]+1,rows[0][2]),*rows[1:])}))
    for name,payload,kwargs in variants:
        result=execute(raw,payload,**kwargs)
        if result['returncode']!=(0 if name=='exact' else 1):raise ValueError('Partition preflight accepted mismatched metadata')
        cases[name]=result
    return {'schema':1,'kind':'ogen-reference-scatter-preflight','recovery_sha256':RECOVERY_EXECUTABLE_SHA,
            'gpt_array_sha256':GPT_ARRAY_SHA,'scatter_sha256':hashlib.sha256(scatter).hexdigest(),
            'compared_field':'partition-start-byte-offset','partition_count':34,'cases':cases,
            'device_mutations':False,'native_hardware_tested':False}
