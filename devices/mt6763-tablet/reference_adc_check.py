"""Exact saved-kernel battery ADC arithmetic with synthetic PMIC samples.

This proves software channel selection/scaling, not analog accuracy, calibration
of the physical PMIC, or the battery's electrical limits. No USB or MMIO.
"""
import struct
import sys

import port
import touch_check


def run(raw, names):
    expected={'battery_get_bat_voltage':0x47f334, 'pmic_get_battery_voltage':0x4ee9a4,
              'is_isense_supported':0x4e18b8, 'is_power_path_supported':0x8db1cc,
              'pmic_get_auxadc_value':0x4ee450, 'mt6356_get_auxadc_value':0x4e2808}
    if any(names.get(name)!=at for name,at in expected.items()):
        raise ValueError('Original ADC entry points changed')
    channels={c:struct.unpack_from('<4B3I',raw,0x16d4210+16*c) for c in (0,10)}
    if channels!={0:(15,3,0,0,1733,1660,1659),10:(15,3,1,0,1734,1664,1663)}:
        raise ValueError('Original battery ADC channel table changed')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0 as X0,UC_ARM64_REG_X1 as X1,
        UC_ARM64_REG_SP as SP,UC_ARM64_REG_LR as LR,UC_ARM64_REG_PC as PC)
    base=touch_check.VIRTUAL_BASE; scratch=0x60000000; stack=scratch+0xf000
    cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
    cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
    cpu.mem_map(scratch,65536)
    cpu.mem_write(base+0x1d29148,struct.pack('<Q',scratch))
    cpu.mem_write(base+0x19bac88,bytes(4))  # diagnostic monitor disabled
    stop=base+0x3fff000; sample=0; channel=0; reads=[]; requests=[]
    windows=((0x47f334,0x47f348),(0x4ee9a4,0x4ee9d8),(0x4e18b8,0x4e18c0),
             (0x8db1cc,0x8db1f0),(0x4ee450,0x4ee470),(0x4e2808,0x4e2ce0),
             (0x4e22f8,0x4e2318),(0x4e2578,0x4e258c))

    def returned(value=0):
        cpu.reg_write(X0,value);cpu.reg_write(PC,cpu.reg_read(LR))

    def instruction(_cpu,address,_size,_data):
        at=address-base
        if address==stop:cpu.emu_stop();return
        if at==0x480908:
            args=(cpu.reg_read(X0),cpu.reg_read(X1))
            if args!=(channels[channel][4],1):raise ValueError('Foreign PMIC request')
            requests.append(args);returned();return
        if at==0x4809b4:
            field=cpu.reg_read(X0);reads.append(field)
            if field==channels[channel][5]:returned(1)
            elif field==channels[channel][6]:returned(sample)
            else:raise ValueError('Foreign PMIC read')
            return
        if at in (0x3c30c8,0x3c2810,0xc532e4,0xc5355c,0x3297b8,0x33384c):
            # Wake lock/mutex/delay/rate-limit only, no physical device model.
            returned();return
        if not any(lo<=at<hi for lo,hi in windows):
            raise ValueError(f'Unmodeled original ADC instruction {at:x}')

    def mutation(_cpu,_access,address,size,_value,_data):
        if not stack-512<=address<=stack-size:
            raise ValueError('ADC oracle wrote outside its stack')

    cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_WRITE,mutation)
    cases=[]
    for power_path,channel in ((False,0),(True,10)):
        cpu.mem_write(scratch+0x390,bytes([int(power_path)]))
        for sample in (0,1,4095,16384,22452,25486,25487,25668,25669,32767):
            reads.clear();requests.clear()
            cpu.reg_write(SP,stack);cpu.reg_write(LR,stop)
            cpu.emu_start(base+expected['battery_get_bat_voltage'],stop,count=512,timeout=1_000_000)
            mv=cpu.reg_read(X0)
            if (cpu.reg_read(PC)!=stop or mv!=sample*5400//32768
                    or reads!=[channels[channel][5],channels[channel][6]]
                    or requests!=[(channels[channel][4],1)]):
                raise ValueError('Original voltage acquisition/scaling differs')
            cases.append({'power_path':power_path,'channel':channel,'raw':sample,'millivolts':mv})
    return {'cases':cases,'formula':'floor(raw * 5400 / 32768)',
            'software_offset_millivolts':0,'pmic_samples_injected':True,
            'analog_accuracy_qualified':False,'cell_rating_qualified':False,
            'device_mutations':False}
