"""Exact original RTC busy deadline oracle; synthetic nanoseconds and PMIC IO."""
import sys
import struct
import port
import touch_check
from rng_check import original_kernel

def run(snapshot):
    _,raw=original_kernel(snapshot);base=touch_check.VIRTUAL_BASE
    names={n:at for n,_k,at in touch_check.symbols(raw)}
    if names['rtc_busy_wait']!=0x47de34 or names['sched_clock']!=0xc4d34:raise ValueError('RTC wait ABI changed')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE
    from unicorn.arm64_const import UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_SP,UC_ARM64_REG_LR,UC_ARM64_REG_PC
    cases=[]
    for ready_at in (30_000_000,200_000_000,None):
        cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM);cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
        scratch=0x60000000;cpu.mem_map(scratch,65536);exit_at=base+0x3fff000
        cpu.reg_write(UC_ARM64_REG_SP,scratch+0xf000);cpu.reg_write(UC_ARM64_REG_LR,exit_at)
        now=0;reads=[];logs=0;finished=False
        def arg(r=UC_ARM64_REG_X0):return cpu.reg_read(r)
        def returned(v=0):cpu.reg_write(UC_ARM64_REG_X0,v);cpu.reg_write(UC_ARM64_REG_PC,arg(UC_ARM64_REG_LR))
        def instruction(_cpu,address,_size,_data):
            nonlocal now,logs,finished
            if address==exit_at:finished=True;cpu.emu_stop();return
            at=address-base
            if at==names['sched_clock']:now+=5_000_000;returned(now);return
            if at==names['pwrap_read']:
                register=arg()
                if register not in (0xa08,0xa30,0xa32,0xa12):raise ValueError('Unexpected RTC wait read')
                reads.append(register)
                value=(0x4341 if ready_at is None or now<ready_at else 0x4301)if register==0xa08 else 0
                cpu.mem_write(arg(UC_ARM64_REG_X1),struct.pack('<I',value));returned();return
            if at==names['printk']:logs+=1;returned();return
            if not 0x47de34<=at<0x47df44:raise ValueError('RTC wait left its exact instruction window')
        cpu.hook_add(UC_HOOK_CODE,instruction)
        cpu.emu_start(base+0x47de34,exit_at,timeout=1_000_000,count=20000)
        if not (finished or arg(UC_ARM64_REG_PC)==exit_at):raise ValueError('RTC wait oracle did not return')
        if ready_at is None:
            if not 500_000_000<now<=515_000_000 or logs!=1:raise ValueError('Original RTC timeout is not 500ms')
        elif now<ready_at or now>ready_at+5_000_000 or logs:raise ValueError('Original RTC rejects a valid deferred completion')
        cases.append({'ready_at_ns':ready_at,'elapsed_ns':now,'timeout_logged':bool(logs),'pmic_reads':len(reads)})
    return {'kind':'exact-original-rtc-deadline','passed':True,'deadline_ns':500_000_000,
            'device_mutations':False,'native_hardware_tested':False,'cases':cases}
