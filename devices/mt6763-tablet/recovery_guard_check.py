"""Exact saved-firmware RTC recovery field and native deferred owner, offline.

Kernel field selection/commit instructions execute under Unicorn. Only PMIC,
logging and time are stubbed; the flag is also cross-checked with saved LK.
This is not evidence of a physical watchdog reset or a working Recovery boot.
"""
import struct
import subprocess
import sys
import port
sys.path.insert(0,str(port.ROOT/'scripts'))
import touch_check
from rng_check import original_kernel
from device_support.discovery.bundle import read


def run(snapshot, bootloader):
    import maintenance_check
    lk=maintenance_check.run(read(bootloader,4*1024**2))
    _,raw=original_kernel(snapshot)
    names={name:at for name,_kind,at in touch_check.symbols(raw)}
    base=touch_check.VIRTUAL_BASE
    required={'hal_rtc_set_spare_register':0x47e130,'rtc_busy_wait':0x47de34,
              'pwrap_read':0x4eecf4,'pwrap_write':0x4eed48}
    if any(names.get(name)!=at for name,at in required.items()):
        raise ValueError('Original recovery-field ABI differs')
    if struct.unpack_from('<3H',raw,0xffffff8009750e80-base+2*6)!=(0xa34,3,4):
        raise ValueError('Original recovery field is not the inspected RTC spare bit')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE
    from unicorn.arm64_const import UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_SP,UC_ARM64_REG_LR,UC_ARM64_REG_PC
    cases=[]
    for original in (0,0x10,0x2000,0x2010,0x8543,0xffff):
        for enabled in (0,1):
            expected=(original&~0x30)|(enabled<<4)
            cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
            cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
            scratch=0x60000000;cpu.mem_map(scratch,65536)
            exit_address=base+0x3fff000
            cpu.reg_write(UC_ARM64_REG_X0,2);cpu.reg_write(UC_ARM64_REG_X1,enabled)
            cpu.reg_write(UC_ARM64_REG_SP,scratch+0xf000);cpu.reg_write(UC_ARM64_REG_LR,exit_address)
            values={0xa34:original,0xa08:0};writes=[]
            windows=[(base+names[name],base+names[name]+size) for name,size in
                     (('hal_rtc_set_spare_register',216),('rtc_busy_wait',272))]
            def arg(reg=UC_ARM64_REG_X0):return cpu.reg_read(reg)
            def returned(value=0):
                cpu.reg_write(UC_ARM64_REG_X0,value);cpu.reg_write(UC_ARM64_REG_PC,arg(UC_ARM64_REG_LR))
            def instruction(_cpu,address,_size,_data):
                at=address-base
                if address==exit_address:cpu.emu_stop();return
                if at in (names['printk'],names['sched_clock']):returned();return
                if at==names['pwrap_read']:
                    register=arg()
                    if register not in values:raise ValueError('Unexpected recovery read')
                    cpu.mem_write(arg(UC_ARM64_REG_X1),struct.pack('<I',values[register]));returned();return
                if at==names['pwrap_write']:
                    register,value=arg(),arg(UC_ARM64_REG_X1)
                    if (register,value)not in ((0xa34,expected),(0xa42,1)):
                        raise ValueError('Unexpected recovery write')
                    writes.append((register,value));values[register]=value;returned();return
                if not any(start<=address<end for start,end in windows):
                    raise ValueError(f'Recovery oracle left inspected code at {at:x}')
            cpu.hook_add(UC_HOOK_CODE,instruction)
            cpu.emu_start(base+names['hal_rtc_set_spare_register'],exit_address,timeout=1_000_000,count=10000)
            if arg(UC_ARM64_REG_PC)!=exit_address or writes!=[(0xa34,expected),(0xa42,1)]:
                raise ValueError('Original recovery-field execution did not finish exactly')
            cases.append({'before':original,'enabled':bool(enabled),'after':values[0xa34],'writes':writes,
                          'native_arm_admissible':original&0x2030==0})
    test=subprocess.run(['cargo','test',*port.kit_arguments(),'--test','recovery_guard'],
                        capture_output=True,check=True,timeout=120)
    if b'test result: ok. 5 passed; 0 failed; 0 ignored;'not in test.stdout:
        raise ValueError('Complete deferred recovery guard model coverage required')
    return {'schema':1,'kind':'exact-original-rtc-recovery-guard','kernel_cases':cases,
            'lk_cases':lk['rtc_cases'],'model_tests':5,'owner_bytes_max':192,
            'transaction_deadline_ms':500,'max_polls':8192,'max_mmio_per_poll':2,
            'reset_executed':False,'hardware_tested':False,'device_mutations':False,
            'guard_bit':4,'recovery_field_mask':0x30,'foreign_recovery_field_refused':True,
            'fastboot_flag_modified':False,'passed':True}


if __name__=='__main__':
    import argparse,json
    from pathlib import Path
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--snapshot',type=Path,required=True)
    parser.add_argument('--bootloader',type=Path,required=True)
    args=parser.parse_args()
    print(json.dumps(run(args.snapshot,args.bootloader),indent=2))
