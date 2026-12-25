"""Board-local CPU oracle for the saved MT6356 status ABI. No USB or MMIO."""
import struct
import sys
import port
import touch_check
from rng_check import original_kernel


def run(snapshot):
    _,raw=original_kernel(snapshot);base=touch_check.VIRTUAL_BASE
    names={name:at for name,_kind,at in touch_check.symbols(raw)}
    expected={'hal_rtc_get_tick_time':0x47e2b0,'pmic_get_register_value':0x4809b4,'ovl_get_address':0x5a4b0c}
    if any(names.get(k)!=v for k,v in expected.items()):raise ValueError('Original status ABI changed')
    # Channel 0: 15-bit conversion, 3:1 divider, request/ready/output flag IDs.
    table=0xffffff8009754210-base
    if struct.unpack_from('<4B3I',raw,table)!=(15,3,0,0,1733,1660,1659):raise ValueError('AP battery ADC descriptor changed')
    flags=0xffffff8008d693a8-base
    fields={i:struct.unpack_from('<H H B',raw,flags+i*12+4)for i in (1733,1660,1659)}
    if fields!={1733:(0x7ec,1,0),1660:(0x7b8,1,15),1659:(0x7b8,0x7fff,0)}:raise ValueError('Battery register descriptor changed')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_SP,UC_ARM64_REG_LR,UC_ARM64_REG_PC
    cases=[]
    for name,argument in [('hal_rtc_get_tick_time',0),('hal_rtc_get_tick_time',1),('pmic_get_register_value',1660),('pmic_get_register_value',1659),('ovl_get_address',0)]:
        cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM);cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
        scratch=0x60000000;cpu.mem_map(scratch,65536);cpu.mem_map(0x14008000,4096)
        cpu.mem_write(0x1400802c,struct.pack('<I',1));cpu.mem_write(0x14008f40,struct.pack('<I',0x7f140000+800*1280*4))
        exit_address=base+0x3fff000;writes=[];reads=[];finished=False
        cpu.reg_write(UC_ARM64_REG_SP,scratch+0xf000);cpu.reg_write(UC_ARM64_REG_LR,exit_address)
        cpu.reg_write(UC_ARM64_REG_X0,scratch if name=='hal_rtc_get_tick_time' else argument);cpu.reg_write(UC_ARM64_REG_X1,scratch)
        values={0xa08:0x4300|argument if name=='hal_rtc_get_tick_time' else 0x4301,0xa48:0,0xa12:17,0xa14:54,0xa16:12,0xa18:8,0xa1c:11,0xa1e:58,0x7b8:0x8000|25000}
        def arg(reg=UC_ARM64_REG_X0):return cpu.reg_read(reg)
        def returned(value=0):cpu.reg_write(UC_ARM64_REG_X0,value);cpu.reg_write(UC_ARM64_REG_PC,arg(UC_ARM64_REG_LR))
        def instruction(_cpu,address,_size,_data):
            nonlocal finished
            at=address-base
            if address==exit_address:finished=True;cpu.emu_stop();return
            if at==names['pwrap_read']:
                register=arg()
                if register not in values:raise ValueError('Unqualified status register read')
                reads.append(register);cpu.mem_write(arg(UC_ARM64_REG_X1),struct.pack('<I',values[register]));returned();return
            if at==names['pwrap_write']:writes.append((arg(),arg(UC_ARM64_REG_X1)));returned();return
            if at in (names['rtc_busy_wait'],names['printk']):returned();return
            if at==names['ddp_get_module_va']:
                if arg()!=0:raise ValueError('Unexpected overlay module')
                returned(0x14008000);return
            if not names[name]<=at<names[name]+0x300:raise ValueError('Status oracle left its bounded entry window')
        def mutation(_cpu,_access,address,_size,_value,_data):
            if 0x14008000<=address<0x14009000:raise ValueError('Read-only overlay oracle tried to write hardware')
        cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_WRITE,mutation)
        cpu.emu_start(base+names[name],exit_address,timeout=1_000_000,count=10000)
        if not (finished or arg(UC_ARM64_REG_PC)==exit_address):raise ValueError('Original status function did not return')
        if name=='hal_rtc_get_tick_time':
            if writes!=[(0xa08,0x4320|argument),(0xa42,1)]*2 or struct.unpack('<6I',cpu.mem_read(scratch,24))!=(17,54,12,8,11,58):raise ValueError('RTC snapshot protocol differs')
        elif name=='pmic_get_register_value':
            if writes or reads!=[0x7b8] or arg()!={1660:1,1659:25000}[argument]:raise ValueError('ADC getter protocol differs')
        elif writes or struct.unpack('<4Q',cpu.mem_read(scratch,32))!=(0x7f140000+800*1280*4,0,0,0):raise ValueError('Overlay source selection differs')
        cases.append({'entry':name,'argument':argument,'reads':reads,'writes':writes})
    import backlight_check
    import rtc_wait_check
    return {'schema':1,'kind':'exact-original-status-and-overlay-abi','passed':True,'device_mutations':False,
            'native_hardware_tested':False,'services_stubbed':True,'adc_scale':{'reference_mv':1800,'divider':3,'bits':15},'cases':cases,
            'backlight':backlight_check.run(snapshot),'rtc_wait':rtc_wait_check.run(snapshot)}
