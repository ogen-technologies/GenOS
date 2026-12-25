"""Exact saved I2C1/CCF/pin declaration before implementing native charging.

Offline only. Source tables describe wiring, not inherited register state,
bus frequency, successful I2C transactions, cell current or native protection.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import sys

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/'scripts'))

import touch_check
from rng_check import original_kernel
from device_support.discovery.bundle import read
from device_support.discovery.dtb import parse


def declaration(nodes):
    bus=nodes['/i2c@11014000'];provider=nodes['/infracfg_ao@10001000']
    chip=nodes['/i2c@11014000/eta696x@6b']
    expected={
        'compatible':b'mediatek,mt6763-i2c\0',
        'reg':struct.pack('>8I',0,0x11014000,0,4096,0,0x11000380,0,128),
        'clocks':struct.pack('>6I',5,73,5,43,5,72),
        'clock-names':b'main\0dma\0arb\0',
        'clock-div':struct.pack('>I',5),
        'interrupts':struct.pack('>3I',0,131,8),
    }
    if (any(bus.get(k)!=v for k,v in expected.items())
            or provider.get('compatible')!=b'mediatek,infracfg_ao\0syscon\0'
            or provider.get('reg')!=struct.pack('>4I',0,0x10001000,0,4096)
            or provider.get('phandle')!=struct.pack('>I',5)
            or chip.get('compatible')!=b'mediatek,eta696x\0'
            or chip.get('reg')!=struct.pack('>I',0x6b)):
        raise ValueError('Exact saved charger I2C/clock declaration required')


def run(snapshot):
    _,raw=original_kernel(snapshot)
    if hashlib.sha256(raw).hexdigest()!=touch_check.KERNEL_SHA256:
        raise ValueError('Exact saved charger pin/clock tables required')
    tree=parse(read(snapshot/'runtime.dtb',0x80000))
    declaration(tree.nodes)
    if raw[0xd567a8:0xd567af]!=bytes.fromhex('02010101010100'):
        raise ValueError('Original I2C v1 compatibility flags differ')
    base=touch_check.VIRTUAL_BASE
    clocks=[]
    # CCF ID is not a register bit. I2C1 uses bank2, distinct from touch I2C0.
    for name,at,number,bit,bank,offsets in (
            ('main',0x112f368,73,22,0xd6aef8,(0xac,0xa8,0xa4)),
            ('dma',0x112edc8,43,18,0xd6aeec,(0x94,0x8c,0x88)),
            ('arb',0x112f338,72,21,0xd6aef8,(0xac,0xa8,0xa4))):
        row=struct.unpack_from('<6Q',raw,at)
        if (row[0]!=number or row[3]!=base+bank or row[4]!=bit or row[5]!=base+0xd6a800
                or struct.unpack_from('<3I',raw,bank)!=offsets):
            raise ValueError('Exact saved charger clock descriptor differs')
        clocks.append({'name':name,'clock_id':number,'gate_bit':bit,
                       'status_offset':offsets[0],'clear_offset':offsets[1],'set_offset':offsets[2]})
    pins=[]
    for pin,label,table,shift in ((81,b'SDA1\0',0x16a81c8,4),(84,b'SCL1\0',0x16a8258,16)):
        pointer=struct.unpack_from('<Q',raw,0x16a4778+pin*40+32)[0]-base
        if pointer!=table:raise ValueError('Charger pin-function table moved')
        name,mode=struct.unpack_from('<QI',raw,pointer+16);name-=base
        if not 0<=name<=len(raw)-len(label)or raw[name:name+len(label)]!=label or mode!=1:
            raise ValueError('Charger pin does not declare the expected I2C function')
        fields={}
        for key,field,expected in (
                ('mode',0x30,(0x3a0,shift,3,0)),
                ('direction',0xa0,(0x120,pin-64,1,0)),
                ('input',0xc0,(0x20,pin-64,1,0)),
                ('output',0xb0,(0x220,pin-64,1,0))):
            pointer=struct.unpack_from('<Q',raw,0xcc69c8+field)[0]-base
            count=struct.unpack_from('<I',raw,0xcc69c8+field+8)[0]
            if count!=152 or not 0<=pointer<=len(raw)-count*12:
                raise ValueError('Charger pin field table is out of bounds')
            rows=[struct.unpack_from('<IIBBBB',raw,pointer+i*12)for i in range(count)
                  if struct.unpack_from('<I',raw,pointer+i*12)[0]==pin]
            if len(rows)!=1 or rows[0][1:5]!=expected:
                raise ValueError('Charger pin-field descriptor differs')
            fields[key]={'offset':expected[0],'shift':expected[1],'width':expected[2]}
        pins.append({'pin':pin,'function':label[:-1].decode('ascii'),'mode':mode,'fields':fields})
    return {'schema':1,'kind':'exact-reference-charger-bus-topology',
            'device':'mt6763-tablet','kernel_sha256':touch_check.KERNEL_SHA256,
            'runtime_dtb_sha256':hashlib.sha256(read(snapshot/'runtime.dtb',0x80000)).hexdigest(),
            'i2c_base':0x11014000,'i2c_bytes':4096,'i2c_register_version':1,
            'unused_dma_base':0x11000380,'address_7bit':0x6b,'declared_clock_divider':5,
            'clock_provider_base':0x10001000,'clock_descriptors':clocks,'pin_descriptors':pins,
            'source_structure_verified':True,'native_hardware_tested':False,'device_mutations':False,
            'native_register_access_allowed':False,'charging_qualified':False,
            'missing':['native scoped I2C1 owner and live inherited state',
                       'native charger identity and transaction success',
                       'cell current/temperature calibration and protection',
                       'native charging/lifecycle/soak and independent rescue']}


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--snapshot',required=True,type=Path)
    args=parser.parse_args()
    print(json.dumps(run(args.snapshot),indent=2))
