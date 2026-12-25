"""Recover the exact RTC fastboot flag from the saved kernel, offline only.

Original CPU instructions select and preserve the RTC field; PMIC I/O, locks,
time and logging are synthetic. Nothing is linked into the OGEN image.
"""
import struct
import sys
import port
sys.path.insert(0,str(port.ROOT/'scripts'))
import touch_check
from rng_check import original_kernel


def run(snapshot):
    _,raw=original_kernel(snapshot);symbols=touch_check.symbols(raw)
    names={name:at for name,_kind,at in symbols};base=touch_check.VIRTUAL_BASE
    required={'arch_reset':0x8eddd0,'rtc_mark_fast':0x47d374,'hal_rtc_set_spare_register':0x47e130,
              'rtc_busy_wait':0x47de34,'pwrap_read':0x4eecf4,'pwrap_write':0x4eed48}
    if any(names.get(name)!=at for name,at in required.items()):raise ValueError('Original RTC reboot ABI differs')
    table=0xffffff8009750e80-base
    if struct.unpack_from('<3H',raw,table+5*6)!=(0xa34,1,13):raise ValueError('RTC fastboot spare field differs')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE
    from unicorn.arm64_const import UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_SP,UC_ARM64_REG_LR,UC_ARM64_REG_PC
    results=[]
    for original in (0,0x8543,0xa543):
        cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM);cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
        scratch=0x60000000;cpu.mem_map(scratch,65536);exit_address=base+0x3fff000
        cpu.mem_write(scratch,b'bootloader\0');cpu.mem_write(0xffffff80098b8168,bytes(8))
        cpu.reg_write(UC_ARM64_REG_X0,0);cpu.reg_write(UC_ARM64_REG_X1,scratch)
        cpu.reg_write(UC_ARM64_REG_SP,scratch+0xf000);cpu.reg_write(UC_ARM64_REG_LR,exit_address)
        values={0xa34:original,0xa08:0};writes=[];visited=set();finished=False
        windows=[(base+names[name],base+names[name]+size) for name,size in
                 (('arch_reset',356),('rtc_mark_fast',80),('hal_rtc_set_spare_register',216),('rtc_busy_wait',272))]
        def arg(reg=UC_ARM64_REG_X0):return cpu.reg_read(reg)
        def returned(value=0):
            cpu.reg_write(UC_ARM64_REG_X0,value);cpu.reg_write(UC_ARM64_REG_PC,arg(UC_ARM64_REG_LR))
        def cstring(address):
            b=bytes(cpu.mem_read(address,128));end=b.find(b'\0')
            if end<0:raise ValueError('Unbounded original reboot command')
            return b[:end]
        def instruction(_cpu,address,_size,_data):
            nonlocal finished
            at=address-base
            if address==exit_address:finished=True;cpu.emu_stop();return
            if at in (names['printk'],names['dump_stack'],names['console_trylock'],names['console_unlock'],
                      names['_raw_spin_lock_irqsave'],names['_raw_spin_unlock_irqrestore']):returned();return
            if at==names['__pi_strcmp']:returned(0 if cstring(arg())==cstring(arg(UC_ARM64_REG_X1)) else 1);return
            if at==names['sched_clock']:returned(0);return
            if at==names['pwrap_read']:
                register=arg()
                if register not in values:raise ValueError('Original reboot requested another PMIC field')
                cpu.mem_write(arg(UC_ARM64_REG_X1),struct.pack('<I',values[register]));returned();return
            if at==names['pwrap_write']:
                register,value=arg(),arg(UC_ARM64_REG_X1)
                if (register==0xa34 and value!=original|0x2000) or (register==0xa42 and value!=1) or register not in (0xa34,0xa42):
                    raise ValueError('Original reboot wrote an unestablished PMIC field')
                writes.append((register,value));values[register]=value;returned();return
            if not any(start<=address<end for start,end in windows):raise ValueError(f'Original reboot left bounded code at {at:x}')
            if at in required.values():visited.add(at)
        cpu.hook_add(UC_HOOK_CODE,instruction)
        cpu.emu_start(base+names['arch_reset'],exit_address,timeout=1_000_000,count=10000)
        finished=finished or arg(UC_ARM64_REG_PC)==exit_address
        if not finished or writes!=[(0xa34,original|0x2000),(0xa42,1)] or names['rtc_mark_fast'] not in visited:
            raise ValueError('Original bootloader reboot did not establish the exact RTC write sequence')
        results.append({'original':original,'prepared':values[0xa34],'writes':[{'address':a,'value':v} for a,v in writes]})
    return {'schema':1,'kind':'exact-original-rtc-fastboot-abi','device_mutations':False,
            'native_hardware_tested':False,'reset_executed':False,'spare_register':0xa34,'bit':13,
            'trigger_register':0xa42,'services_stubbed':True,'cases':results,'passed':True}


if __name__=='__main__':
    import argparse,json
    from pathlib import Path
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--snapshot',type=Path,required=True);args=p.parse_args()
    print(json.dumps(run(args.snapshot),indent=2))
