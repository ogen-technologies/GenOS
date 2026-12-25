"""Execute original watchdog mode/period setters in a bounded offline model.

No device writes. IRQ/dual bits and the timeout encoding come from the saved
vendor kernel, not an assumed timeout or a changed watchdog configuration.
"""
import struct
import subprocess
import sys
import port
sys.path.insert(0,str(port.ROOT/'scripts'))
import touch_check
from rng_check import original_kernel


def run(snapshot):
    _, raw = original_kernel(snapshot)
    symbols = {n:a for n,_k,a in touch_check.symbols(raw)}
    if (symbols.get('mtk_wdt_set_time_out_value') != 0x8ee4f8
            or symbols.get('mtk_wdt_mode_config') != 0x8ee548):
        raise ValueError('Original watchdog setter ABI differs')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE, UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import UC_ARM64_REG_X0, UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC
    base=touch_check.VIRTUAL_BASE; stack=0x60000000; rgu=0x70000000; stop=base+0x3fff000
    cases=[]
    for mode in range(32+31):
        period=mode>=32
        args=[mode-31] if period else [(mode>>i)&1 for i in range(5)]
        entry=base+(0x8ee4f8 if period else 0x8ee548)
        end=base+(0x8ee548 if period else 0x8ee64c)
        cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
        cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
        cpu.mem_map(stack,65536);cpu.mem_map(rgu,4096)
        cpu.mem_write(0xffffff8009da9728,struct.pack('<Q',rgu))
        cpu.mem_write(0xffffff800995778a,b'\0')
        before=0x100
        cpu.mem_write(rgu,struct.pack('<I',before))
        for i,value in enumerate(args):cpu.reg_write(UC_ARM64_REG_X0+i,value)
        cpu.reg_write(UC_ARM64_REG_SP,stack+0xf000);cpu.reg_write(UC_ARM64_REG_LR,stop)
        writes=[]
        def instruction(_cpu,address,_size,_data):
            if address==stop:cpu.emu_stop();return
            if address in (0xffffff8008cd639c,0xffffff8008cd65bc):
                cpu.reg_write(UC_ARM64_REG_PC,cpu.reg_read(UC_ARM64_REG_LR));return
            if not entry<=address<end:raise ValueError('Watchdog oracle left inspected code')
        def memory(_cpu,_access,address,size,value,_data):
            if rgu<=address<rgu+4096:writes.append((address-rgu,size,value))
        cpu.hook_add(UC_HOOK_CODE,instruction)
        cpu.hook_add(UC_HOOK_MEM_WRITE,memory,begin=rgu,end=rgu+4095)
        cpu.emu_start(entry,stop,timeout=1_000_000,count=10000)
        expected=(args[0]<<11)|8 if period else before|0x22000030|sum(v<<b for v,b in zip(args,[6,3,2,1,0]))
        if cpu.reg_read(UC_ARM64_REG_PC)!=stop or writes!=[(4 if period else 0,4,expected)]:
            raise ValueError('Original watchdog mode/period execution differs')
        cases.append({'arguments':args,'period':period,'write':writes[0]})
    test=subprocess.run(['cargo','test',*port.kit_arguments(),'--test','watchdog'],
                        capture_output=True,check=True,timeout=120)
    if b'test result: ok. 5 passed; 0 failed; 0 ignored;' not in test.stdout:
        raise ValueError('Complete inherited watchdog model coverage required')
    return {'schema':1,'kind':'original-watchdog-recovery-contract','cases':cases,
            'model_tests':5,'device_mutations':False,'hardware_tested':False,
            'native_configuration_writes':False,'trial_cpu_stop_seconds':45,
            'inherited_watchdog_reset_budget_seconds':20,'maximum_native_seconds':65}
