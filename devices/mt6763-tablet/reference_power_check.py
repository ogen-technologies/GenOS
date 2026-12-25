"""Replay the retained kernel's power-supply ABI, never its physical drivers.

Cached battery fields and the gauge getter are injected. This establishes units,
sign propagation and strings only; it cannot establish charging or sensor health.
"""
import argparse
import hashlib
import struct
import sys

import port
from rng_check import original_kernel
import touch_check
import reference_package
import reference_adc_check
from device_support.boot_image import parse_header
from device_support.discovery.bundle import read
from storage_fixture import save

PROPERTIES = {0:'status',2:'health',4:'online',12:'voltage_now',17:'current_now',46:'temp'}


def run(snapshot):
    _,raw=original_kernel(snapshot)
    recovery=reference_package.pinned(snapshot/'recovery.img',reference_package.RECOVERY_SHA,32*1024**2)
    boot=read(snapshot/'boot.img',32*1024**2)  # Already pinned by original_kernel.
    payloads=[]
    for image in (boot,recovery):
        part=parse_header(image[:1660],len(image))['components']['kernel']
        payloads.append(image[part['offset']:part['offset']+part['bytes']])
    if payloads[0]!=payloads[1]:raise ValueError('Reference Recovery uses a different kernel')
    names={name:at for name,_,at in touch_check.symbols(raw)}
    expected={'battery_get_property':0x8c4e14,'mt_usb_get_property':0x8e344c,
              'gauge_get_current':0x8d3360,'power_supply_get_drvdata':0x8c3b40}
    if any(names.get(name)!=at for name,at in expected.items()):
        raise ValueError('Reference power-supply entry points changed')
    base=touch_check.VIRTUAL_BASE
    def string(pointer):
        offset=pointer-base
        if not 0<=offset<len(raw)-64:raise ValueError('Reference string bounds')
        return raw[offset:offset+64].split(b'\0')[0].decode('ascii')
    for index,name in PROPERTIES.items():
        if string(struct.unpack_from('<Q',raw,0x182a830+32*index)[0])!=name:
            raise ValueError('Power-supply property numbering differs')
    labels={}
    for name,offset,words in (
            ('status',0xd56d68,['Unknown','Charging','Discharging','Not charging','Full']),
            ('health',0xd56db8,['Unknown','Good','Overheat','Dead','Over voltage',
                              'Unspecified failure','Cold','Watchdog timer expire','Safety timer expire'])):
        observed=[string(struct.unpack_from('<Q',raw,offset+8*i)[0]) for i in range(len(words))]
        if observed!=words:raise ValueError('Reference status strings changed')
        labels[name]=observed
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0 as X0,UC_ARM64_REG_X1 as X1,
        UC_ARM64_REG_X2 as X2,UC_ARM64_REG_SP as SP,UC_ARM64_REG_LR as LR,UC_ARM64_REG_PC as PC)
    cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
    cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
    scratch=0x60000000;cpu.mem_map(scratch,65536)
    obj=scratch;data=scratch+4096;out=scratch+8192;stack=scratch+60000
    cpu.mem_write(obj,struct.pack('<Q',data))
    stop=base+0x3fff000;gauge=(0,False);calls=[]
    def instruction(_cpu,address,_size,_data):
        offset=address-base
        if address==stop:cpu.emu_stop();return
        if offset==expected['gauge_get_current']:
            pointer=cpu.reg_read(X0)
            if not stack-64<=pointer<stack:raise ValueError('Gauge scratch escaped')
            cpu.mem_write(pointer,struct.pack('<i',gauge[0]));calls.append('gauge-read-stub')
            cpu.reg_write(X0,int(gauge[1]));cpu.reg_write(PC,cpu.reg_read(LR));return
        if offset==expected['power_supply_get_drvdata']:
            if cpu.reg_read(X0)!=obj:raise ValueError('Foreign power-supply object')
            cpu.reg_write(X0,data);cpu.reg_write(PC,cpu.reg_read(LR));return
        if not (0x8c4e14<=offset<0x8c4f9c or 0x8e344c<=offset<0x8e34c0):
            raise ValueError(f'Unmodeled reference instruction {offset:x}')
    def written(_cpu,_access,address,size,_value,_data):
        if not scratch<=address<address+size<=scratch+65536:
            raise ValueError('Reference callback attempted a non-scratch write')
    cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_WRITE,written)
    cases=[]
    def case(name,prop,value,expected_value,*,usb=False):
        cpu.mem_write(out,b'\xa5'*4);cpu.reg_write(SP,stack);cpu.reg_write(LR,stop)
        cpu.reg_write(X0,obj);cpu.reg_write(X1,prop);cpu.reg_write(X2,out)
        cpu.emu_start(base+(0x8e344c if usb else 0x8c4e14),stop,timeout=1_000_000,count=2048)
        actual=struct.unpack('<i',cpu.mem_read(out,4))[0]
        if cpu.reg_read(PC)!=stop or cpu.reg_read(X0)!=0 or actual!=expected_value:
            raise ValueError('Reference power-supply conversion differs')
        cases.append({'property':name,'injected':value,'output':actual})
    for field,offset,prop,values,factor in (
            ('status',0x68,0,range(5),1),('health',0x6c,2,range(9),1),
            ('voltage_now',0x7c,12,(3450,3700,3763,4200),1000),
            ('temp',0x80,46,(-10,0,27,45,60),10)):
        for value in values:
            cpu.mem_write(data+offset,struct.pack('<i',value));case(field,prop,value,value*factor)
    for magnitude in (0,1,1500,5000):
        for positive in (False,True):
            gauge=(magnitude,positive)
            case('current_now',17,{'gauge_tenths_ma':magnitude,'positive':positive},
                 magnitude*100*(1 if positive else -1))
    for kind in range(8):
        cpu.mem_write(data+0x1a4,struct.pack('<i',kind));case('usb.online',4,kind,int(kind in (1,2)),usb=True)
    if len(calls)!=8:raise ValueError('Gauge access count changed')
    return {'schema':1,'kind':'ogen-t40-reference-power-supply-contract','cases':cases,
            'recovery_kernel_sha256':hashlib.sha256(payloads[1]).hexdigest(),
            'labels':labels,'units':{'voltage_now':'uV','current_now':'uA','temp':'deciC'},
            'positive_gauge_is_positive_current':True,'device_mutations':False,
            'sensors_and_cached_fields_injected':True,'charging_qualified':False,
            'status_producers': producer_contract(raw, names),
            'voltage_conversion': reference_adc_check.run(raw, names)}


def producer_contract(raw, names):
    """Do not mistake firmware UI labels for hardware fault/termination sensors."""
    if any(names.get(name) != address for name, address in (
            ('battery_update', 0x8c4fd4), ('battery_callback', 0x8c8240),
            ('battery_get_bat_voltage', 0x47f334), ('battery_get_bat_temperature', 0x47f468))):
        raise ValueError('Battery status producer changed')
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE, UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0 as X0, UC_ARM64_REG_X1 as X1,
        UC_ARM64_REG_SP as SP, UC_ARM64_REG_LR as LR, UC_ARM64_REG_PC as PC)
    base = touch_check.VIRTUAL_BASE
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000); cpu.mem_write(base, raw)
    scratch = 0x60000000; stack = scratch+0xf000
    cpu.mem_map(scratch, 65536)
    obj = base+0x182b128; stop = base+0x3fff000
    cpu.mem_write(base+0x1d23e80+0x23c, bytes(4))  # logging disabled
    cpu.mem_write(base+0x1d23e80+0x2ab, b'\0')  # no engineering SOC override
    cpu.mem_write(obj+0x60, struct.pack('<Q', scratch))
    calls = []

    def instruction(_cpu, address, _size, _data):
        at = address-base
        if address == stop: cpu.emu_stop(); return
        if at in (0x47f334, 0x47f468, 0x8c2d70, 0x8d35f8, 0x8d5ab0):
            calls.append(at)
            if at == 0x8c2d70 and cpu.reg_read(X0) != scratch:
                raise ValueError('Foreign battery notification')
            cpu.reg_write(X0, {0x47f334:4230, 0x47f468:24}.get(at, 0))
            cpu.reg_write(PC, cpu.reg_read(LR)); return
        if not (0x8c4fd4 <= at < 0x8c5044 or 0x8c8240 <= at < 0x8c8368):
            raise ValueError(f'Unmodeled battery producer instruction {at:x}')

    def mutation(_cpu, _access, address, size, _value, _data):
        if not (stack-256 <= address <= stack-size or obj+0x68 <= address <= obj+0x84-size):
            raise ValueError('Battery producer wrote outside its modeled fields')

    cpu.hook_add(UC_HOOK_CODE, instruction); cpu.hook_add(UC_HOOK_MEM_WRITE, mutation)
    cases = []
    for entry, event, soc, expected_status, expected_health in (
            (0x8c4fd4, 0, 100, 3, 1),
            (0x8c8240, 0, 99, 3, 2),
            (0x8c8240, 0, 100, 4, 1),
            (0x8c8240, 0, 101, 3, 2),
            (0x8c8240, 1, 100, 1, 1),
            (0x8c8240, 2, 100, 2, 1),
            (0x8c8240, 3, 100, 3, 1),
            (0x8c8240, 4, 100, 1, 1)):
        cpu.mem_write(obj+0x68, struct.pack('<7I', 3, 2, 0, 0, soc, 3700, 50))
        calls.clear(); cpu.reg_write(SP, stack); cpu.reg_write(LR, stop)
        cpu.reg_write(X0, obj); cpu.reg_write(X1, event)
        cpu.emu_start(base+entry, stop, count=256, timeout=1_000_000)
        fields = struct.unpack('<7I', cpu.mem_read(obj+0x68, 28))
        if cpu.reg_read(PC) != stop or fields[:2] != (expected_status, expected_health):
            raise ValueError('Battery producer semantics changed')
        if expected_health == 1 and (fields[5:] != (4230, 24)
                or calls.count(0x47f334) != 1 or calls.count(0x47f468) != 1):
            raise ValueError('Battery update sensor model changed')
        cases.append({'entry':entry, 'event':event, 'ui_soc':soc,
                      'status':fields[0], 'health':fields[1]})
    return {'cases':cases, 'health_good_is_constant':True,
            'full_requires_ui_soc_100':True, 'full_event_is_simulated':True,
            'hardware_fault_or_charge_termination_verified':False}


if __name__=='__main__':
    from pathlib import Path
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--snapshot',required=True,type=Path)
    parser.add_argument('--output',required=True,type=Path)
    args=parser.parse_args()
    save(args.output,run(args.snapshot));print(args.output)
