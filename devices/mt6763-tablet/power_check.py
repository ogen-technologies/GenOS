"""Execute exact original power/PMIC getter instructions offline; never USB."""
import struct
import sys
import port
sys.path.insert(0,str(port.ROOT/'scripts'))
import touch_check
from rng_check import original_kernel

def run(snapshot):
    _,raw=original_kernel(snapshot);symbols=touch_check.symbols(raw)
    names={name:at for name,_kind,at in symbols};base=touch_check.VIRTUAL_BASE
    required={'rtc_bbpu_pwrdown':0x47efc8,'PMIC_POWER_HOLD':0x48ca74,
              'mt6356_upmu_get_pwrkey_deb':0x48ed98,'mt6356_upmu_get_rgs_chrdet':0x49a528}
    if any(names.get(k)!=v for k,v in required.items()):raise ValueError('Original PMIC power ABI differs')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE
    from unicorn.arm64_const import UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_X2,UC_ARM64_REG_X3,UC_ARM64_REG_SP,UC_ARM64_REG_LR,UC_ARM64_REG_PC
    cases=[]
    for name in required:
        if name=='PMIC_POWER_HOLD':continue
        cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM);cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
        scratch=0x60000000;cpu.mem_map(scratch,65536);exit_address=base+0x3fff000
        cpu.reg_write(UC_ARM64_REG_SP,scratch+0xf000);cpu.reg_write(UC_ARM64_REG_LR,exit_address)
        cpu.reg_write(UC_ARM64_REG_X0,0);calls=[];finished=False
        def arg(reg=UC_ARM64_REG_X0):return cpu.reg_read(reg)
        def returned(value=0):cpu.reg_write(UC_ARM64_REG_X0,value);cpu.reg_write(UC_ARM64_REG_PC,arg(UC_ARM64_REG_LR))
        def instruction(_cpu,address,_size,_data):
            nonlocal finished
            at=address-base
            if address==exit_address:finished=True;cpu.emu_stop();return
            if at==names['printk']:returned();return
            if at==names['rtc_write']:calls.append(('rtc',arg(),arg(UC_ARM64_REG_X1)));returned();return
            if at==names['rtc_write_trigger']:calls.append(('trigger',0xa42,1));returned();return
            if at==names['pmic_config_interface_nolock']:
                calls.append(('field-write',arg(),arg(UC_ARM64_REG_X1),arg(UC_ARM64_REG_X2),arg(UC_ARM64_REG_X3)));returned();return
            if at==names['pmic_read_interface']:
                calls.append(('field-read',arg(),arg(UC_ARM64_REG_X2),arg(UC_ARM64_REG_X3)))
                cpu.mem_write(arg(UC_ARM64_REG_X1),bytes(4));returned();return
            if at==names['upmu_get_reg_value']:returned(0);return
            if not any(base+names[n]<=address<base+names[n]+size for n,size in [(name,100),('PMIC_POWER_HOLD',200)]):
                raise ValueError(f'Original power flow left its bounded code at {at:x}')
        cpu.hook_add(UC_HOOK_CODE,instruction)
        cpu.emu_start(base+names[name],exit_address,timeout=1_000_000,count=10000)
        finished=finished or arg(UC_ARM64_REG_PC)==exit_address
        expected={'rtc_bbpu_pwrdown':[('rtc',0xa08,0x4301),('trigger',0xa42,1),('field-write',0x346,0,1,0)],
                  'mt6356_upmu_get_pwrkey_deb':[('field-read',0x26,1,1)],
                  'mt6356_upmu_get_rgs_chrdet':[('field-read',0x3c8,1,4)]}[name]
        if not finished or calls!=expected:raise ValueError('Original supply/key contract differs: '+str((name,calls)))
        cases.append({'entry':name,'calls':calls})
    return {'schema':1,'kind':'exact-original-pmic-power-abi','passed':True,'device_mutations':False,
            'native_hardware_tested':False,'power_off_executed':False,'services_stubbed':True,'cases':cases}
