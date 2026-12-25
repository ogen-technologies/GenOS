"""Exact saved MT6356 gauge getter and DTS calibration, offline CPU oracle.

The final PWRAP read, SSPM message transport, DTB services and logging are
stubs. Direct/field register wrappers execute unchanged. This proves addresses,
code/rounding/ordering, not physical sensor calibration or native transactions.
"""
from pathlib import Path
import hashlib
import struct
import sys
import re
import subprocess

import port
import touch_check
from rng_check import original_kernel
from device_support.discovery.bundle import read
from device_support.discovery.dtb import parse
sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))


def cpu_for(raw):
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM
    cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
    cpu.mem_map(touch_check.VIRTUAL_BASE,0x4000000)
    cpu.mem_write(touch_check.VIRTUAL_BASE,raw)
    cpu.mem_map(0x60000000,65536)
    return cpu


def calibration(raw,key,argument):
    from unicorn import UC_HOOK_CODE,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0 as X0,UC_ARM64_REG_X1 as X1,
        UC_ARM64_REG_X2 as X2,UC_ARM64_REG_X3 as X3,UC_ARM64_REG_X19 as X19,
        UC_ARM64_REG_SP as SP,UC_ARM64_REG_LR as LR,UC_ARM64_REG_PC as PC)
    base=touch_check.VIRTUAL_BASE;cpu=cpu_for(raw);scratch=0x60000000;stack=scratch+0xf000
    begin,end,field={'R_FG_VALUE':(0x8d4918,0x8d4984,0x58),
                     'CAR_TUNE_VALUE':(0x8d4cbc,0x8d4d28,0x4c)}[key]
    calls=[]
    def returned(value):cpu.reg_write(X0,value);cpu.reg_write(PC,cpu.reg_read(LR))
    def instruction(_cpu,address,_size,_data):
        at=address-base
        if at==0x987820:
            text=bytes(cpu.mem_read(cpu.reg_read(X1),64)).split(b'\0')[0]
            if text!=key.encode()or cpu.reg_read(X0)!=scratch or cpu.reg_read(X3)!=1:
                raise ValueError('Gauge calibration property ABI differs')
            cpu.mem_write(cpu.reg_read(X2),struct.pack('<I',argument));calls.append(key);returned(0)
        elif at==0x8c4b0c:returned(0)
        elif at==0x9a2c4:returned(0)
        elif not begin<=at<end:raise ValueError('Gauge calibration left its bounded original window')
    def write(_cpu,_access,address,size,_value,_data):
        if not (stack<=address<=stack+32-size or address==base+0x1d19c90+field and size==4):
            raise ValueError('Gauge calibration mutated unrelated state')
    cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_WRITE,write)
    cpu.reg_write(SP,stack);cpu.reg_write(X19,scratch)
    cpu.emu_start(base+begin,base+end,count=2048,timeout=1_000_000)
    if cpu.reg_read(PC)!=base+end or calls!=[key]:raise ValueError('Gauge calibration did not complete')
    return struct.unpack('<I',cpu.mem_read(base+0x1d19c90+field,4))[0]


def current(raw,word,rfg,tune):
    from unicorn import UC_HOOK_CODE,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0 as X0,UC_ARM64_REG_X1 as X1,
        UC_ARM64_REG_X2 as X2,UC_ARM64_REG_X3 as X3,UC_ARM64_REG_SP as SP,
        UC_ARM64_REG_LR as LR,UC_ARM64_REG_PC as PC,UC_ARM64_REG_SP_EL0 as SP_EL0)
    base=touch_check.VIRTUAL_BASE;cpu=cpu_for(raw)
    scratch=0x60000000;stack=scratch+0xf000;stop=base+0x3fff000
    device=scratch;config=scratch+0x1000;sign=scratch+0x2000;value=sign+4
    cpu.mem_write(device+0x308,struct.pack('<Q',config))
    cpu.mem_write(config+0x58,struct.pack('<I',rfg));cpu.mem_write(config+0x4c,struct.pack('<I',tune))
    command=0;reads=[];writes=[]
    # Execute both wrappers rather than interpreting their arguments in the
    # hook: read/config_interface use a direct register, get_register_value
    # resolves a flag through the saved firmware table. Only the final PWRAP
    # read and SSPM message boundary are simulated.
    windows=((0x488358,0x488644),(0x48050c,0x480780),
             (0x4809b4,0x480abc),(0x484f54,0x484fb0))
    def returned(result=0):cpu.reg_write(X0,result);cpu.reg_write(PC,cpu.reg_read(LR))
    def instruction(_cpu,address,_size,_data):
        nonlocal command
        at=address-base
        if address==stop:cpu.emu_stop();return
        if at==0x484c80:
            message=struct.unpack('<5I',cpu.mem_read(cpu.reg_read(X0),20))
            if message not in ((0x201,0x508,1,15,0),(0x201,0x508,8,15,0),(0x201,0x508,0,15,0)):
                raise ValueError('Gauge getter tried an unrelated PMIC write message')
            command=message[2];writes.append(command);returned()
        elif at==0x4eecf4:
            address=cpu.reg_read(X0)
            if address not in (0x508,0x514):raise ValueError('Gauge physical read address differs')
            value=word if address==0x514 else 0x8000 if command==1 else 0
            cpu.mem_write(cpu.reg_read(X1),struct.pack('<I',value))
            reads.append(address);returned()
        elif at in (0x8c4b0c,0x9a2c4):returned()
        elif not any(begin<=at<end for begin,end in windows):
            raise ValueError(f'Gauge getter left its bounded original windows: {at:x}')
    def write(_cpu,_access,address,size,_value,_data):
        if not (stack-0x1000<=address<=stack-size or sign<=address<=value+4-size):
            raise ValueError('Gauge getter mutated unrelated state')
    cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_WRITE,write)
    for reg,number in ((SP,stack),(LR,stop),(X0,device),(X1,sign),(X2,value)):cpu.reg_write(reg,number)
    cpu.reg_write(SP_EL0,scratch+0x3000)
    cpu.emu_start(base+0x488358,stop,count=8192,timeout=1_000_000)
    if (cpu.reg_read(PC)!=stop or cpu.reg_read(X0)!=0 or writes!=[1,8,0]
            or reads!=[0x508,0x514,0x508]):raise ValueError('Gauge latch/get/release sequence differs')
    return {'raw':word,'charging':bool(bytes(cpu.mem_read(sign,1))[0]),
            'deci_milliamps':struct.unpack('<i',cpu.mem_read(value,4))[0]}


def run(snapshot):
    _,raw=original_kernel(snapshot)
    if hashlib.sha256(raw).hexdigest()!=touch_check.KERNEL_SHA256:raise ValueError('Exact gauge firmware required')
    names={name:at for name,_,at in touch_check.symbols(raw)}
    if any(names.get(k)!=v for k,v in {'fgauge_read_current':0x488358,
            'fg_custom_init_from_dts':0x8d4360}.items()):raise ValueError('Original gauge entry changed')
    nodes=parse(read(snapshot/'runtime.dtb',0x80000)).nodes
    if nodes['/mt6356_gauge'].get('compatible')!=b'mediatek,mt6356_gauge\0':
        raise ValueError('Exact gauge node required')
    flags=0xffffff8008d693a8-touch_check.VIRTUAL_BASE
    for number,expected in ((0x4d9,(0x514,0xffff,0)),):
        if struct.unpack_from('<H H B',raw,flags+number*12+4)!=expected:
            raise ValueError('Gauge PMIC register descriptor differs')
    inputs={key:struct.unpack('>I',nodes['/battery'][key])[0]for key in ('R_FG_VALUE','CAR_TUNE_VALUE')}
    if inputs!={'R_FG_VALUE':10,'CAR_TUNE_VALUE':93}:raise ValueError('Selected board gauge calibration changed')
    converted={key:calibration(raw,key,value)for key,value in inputs.items()}
    if converted!={'R_FG_VALUE':100,'CAR_TUNE_VALUE':930}:raise ValueError('Original calibration scaling differs')
    words=[0,1,2,3,31,255,1023,2054,0x1234,0x4000,0x7ffe,0x7fff,
           0x8000,0x8001,0xbfff,0xedcb,0xfffe,0xffff]
    cases=[current(raw,word,100,930)for word in words]
    expected_fixture='\n'.join(f"{c['raw']:04x} {c['deci_milliamps']*100*(1 if c['charging']else -1)}"for c in cases)+'\n'
    if read(port.BOARD/'reference/gauge-current.hex',8192)!=expected_fixture.encode():
        raise ValueError('Native current fixtures differ from the exact getter')
    adc=[];table=0xffffff8009754210-touch_check.VIRTUAL_BASE
    for index,expected in ((0,(15,3,0,0,1733,1660,1659)),(2,(12,2,3,0,1736,1616,1615)),
                           (4,(12,2,11,0,1744,1632,1631))):
        if struct.unpack_from('<4B3I',raw,table+index*16)!=expected:
            raise ValueError('Exact battery/thermistor ADC descriptors differ')
        actual=[struct.unpack_from('<H H B',raw,flags+n*12+4)for n in expected[4:]]
        reference={0:[(0x7ec,1,0),(0x7b8,1,15),(0x7b8,0x7fff,0)],
                   2:[(0x7ec,1,3),(0x78c,1,15),(0x78c,0xfff,0)],
                   4:[(0x7ec,1,11),(0x79c,1,15),(0x79c,0xfff,0)]}[index]
        if actual!=reference:raise ValueError('Exact ADC measurement registers differ')
        adc.append({'index':index,'descriptor':expected,'fields':actual})
    # The saved compiler encodes mov w0,#2 as ORR-immediate (not MOVZ).
    if names.get('pmic_get_v_bat_temp')!=0x4eeae0 or raw[0x4eeae8:0x4eeaec]!=bytes.fromhex('e0031f32'):
        raise ValueError('Thermistor getter no longer requests ADC index2')
    return {'schema':1,'kind':'exact-reference-gauge-current-oracle','kernel_sha256':touch_check.KERNEL_SHA256,
            'dts_calibration':inputs,'driver_calibration':converted,'control_address':0x508,'current_address':0x514,
            'direct_and_field_api_wrappers_executed':True,'write_transport':'simulated-SSPM-message',
            'command_mask':15,'latch_ready_mask':0x8000,'command_order':[1,8,0],
            'cases':cases,'adc_descriptors':adc,'device_mutations':False,'pmic_reads_and_writes_simulated':True,
            'native_sensor_tested':False,'physical_calibration_qualified':False,'native_charging_qualified':False}


def models():
    try:
        result=subprocess.run(['cargo','test','--offline','--locked','--manifest-path',
            str(port.BOARD/'port/Cargo.toml'),'--test','gauge_current','--test','analog'],
            capture_output=True,check=True,timeout=120)
    except subprocess.SubprocessError as error:raise ValueError('Native metrology models failed')from error
    counts=re.findall(rb'test result: ok\. (\d+) passed; 0 failed; 0 ignored;',result.stdout)
    if sorted(map(int,counts))!=[5,5]:raise ValueError('Full gauge and ADC model coverage required')
    return {'schema':1,'model_cases':10,'owner_max_bytes':160,'current_total_deadline_us':100_000,
            'adc_total_deadline_us':50_000,'poll_limit':4096,'device_mutations':False,
            'physical_calibration_qualified':False,'native_charging_qualified':False}
