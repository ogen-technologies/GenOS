"""Execute only the saved board's PWM setter in an offline CPU oracle.

Synthetic inherited registers, fixed stubbed services, no USB, no OS linkage.
Offsets are this exact firmware's protocol, not a generic MediaTek assumption.
"""
import struct
import sys
import port
import touch_check
from rng_check import original_kernel
from device_support.discovery.dtb import parse


def run(snapshot):
    _,raw=original_kernel(snapshot);base=touch_check.VIRTUAL_BASE
    names={n:at for n,_k,at in touch_check.symbols(raw)}
    entry=names['disp_pwm_set_backlight_cmdq']
    if entry!=0x6520f0:raise ValueError('Original PWM entry changed')
    tree=parse((snapshot/'runtime.dtb').read_bytes())
    if (tree.nodes['/disp_pwm0@1100e000']['compatible']!=b'mediatek,disp_pwm0\0'
        or tree.nodes['/disp_pwm0@1100e000']['reg']!=struct.pack('>4I',0,0x1100e000,0,4096)
        or tree.nodes['/odm/led@6']['led_mode']!=struct.pack('>I',5)):
        raise ValueError('Saved backlight binding changed')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_X2,UC_ARM64_REG_SP,UC_ARM64_REG_LR,UC_ARM64_REG_PC
    cases=[]
    for level,old,on in [(0,600,1),(400,0,0)]:
        cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM);cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
        scratch=0x60000000;pwm=0x1100e000;exit_at=base+0x3fff000
        cpu.mem_map(scratch,65536);cpu.mem_map(pwm,4096)
        control=0xa00003ff|(600 if on else 1)<<16
        cpu.mem_write(pwm,struct.pack('<I',0x80|on));cpu.mem_write(pwm+0x1c,struct.pack('<I',control))
        for at,value in [(0x17ed2f8,old),(0x17ed3c4,on),(0x1a16564,1)]:cpu.mem_write(base+at,struct.pack('<I',value))
        cpu.reg_write(UC_ARM64_REG_SP,scratch+0xf000);cpu.reg_write(UC_ARM64_REG_LR,exit_at)
        cpu.reg_write(UC_ARM64_REG_X0,1);cpu.reg_write(UC_ARM64_REG_X1,level);cpu.reg_write(UC_ARM64_REG_X2,0)
        writes=[];finished=False
        def arg(r=UC_ARM64_REG_X0):return cpu.reg_read(r)
        def returned(value=0):cpu.reg_write(UC_ARM64_REG_X0,value);cpu.reg_write(UC_ARM64_REG_PC,arg(UC_ARM64_REG_LR))
        def instruction(_cpu,address,_size,_data):
            nonlocal finished
            if address==exit_at:finished=True;cpu.emu_stop();return
            at=address-base
            if at==names['ddp_get_module_va']:
                if arg()!=35:raise ValueError('Unqualified PWM module')
                returned(pwm);return
            if at in (names['_raw_spin_lock'],names['_raw_spin_unlock'],names['printk']):returned();return
            if at==names['do_gettimeofday']:
                cpu.mem_write(arg(),bytes(16));returned();return
            if at==names['memset']:
                count=arg(UC_ARM64_REG_X2)
                if count>4096 or not scratch<=arg()<scratch+65536-count:raise ValueError('Unbounded scratch memset')
                cpu.mem_write(arg(),bytes([arg(UC_ARM64_REG_X1)&255])*count);returned(arg());return
            if at==names['strlen']:
                s=bytes(cpu.mem_read(arg(),4096));returned(s.index(0));return
            if at==names['sprintf']:returned(0);return
            if not entry<=at<entry+0x6b0:raise ValueError('PWM setter left its bounded entry: '+hex(at))
        def mutation(_cpu,_access,address,size,value,_data):
            if pwm<=address<pwm+4096:
                if size!=4 or address-pwm not in (0,0xc,0x1c):raise ValueError('Unqualified PWM register mutation')
                writes.append((address-pwm,value))
        cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_WRITE,mutation)
        cpu.emu_start(base+entry,exit_at,timeout=1_000_000,count=20000)
        if not (finished or arg(UC_ARM64_REG_PC)==exit_at):raise ValueError('Original PWM setter did not return')
        duty=1 if level==0 else level*600//1000
        expected=[(0x1c,(control&~0x1fff0000)|(duty<<16)),(0,0x80|int(level>0)),(0xc,1),(0xc,0)]
        if writes!=expected:raise ValueError('Original PWM writes differ: '+str(writes))
        cases.append({'level':level,'writes':writes,'returned':arg()})
    return {'schema':1,'kind':'exact-original-backlight-abi','passed':True,
        'device_mutations':False,'native_hardware_tested':False,'services_stubbed':True,'cases':cases}
