"""Execute only inspected LK PHY/boot-policy routines on synthetic memory.

No USB or device write. Environment persistence/USB services are explicit stubs;
this proves the calling convention and register sequence, not physical USB.
"""
import hashlib
import struct
import sys
import port
import ram_image


def download_power(lk):
    """Exact LK admission decision with a stubbed voltage acquisition.

    No PMIC, charger, fuel gauge or USB is emulated. This only verifies the
    comparison used by download, including both sides of its 3.5 V boundary.
    It does not make battery getvars fresh or qualify charging on the board.
    """
    if hashlib.sha256(lk).hexdigest()!=ram_image.LK_SHA256:
        raise ValueError('Exact inspected LK required for power admission')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM,UC_MODE_THUMB,UC_HOOK_CODE,UC_HOOK_MEM_READ,UC_HOOK_MEM_WRITE
    from unicorn.arm_const import UC_ARM_REG_R0 as R0,UC_ARM_REG_SP as SP,UC_ARM_REG_LR as LR,UC_ARM_REG_PC as PC
    base=0x56000000;entry=base+0x2d6cc;exit=base+0x3e0000;stack=base+0x3d0000
    cpu=Uc(UC_ARCH_ARM,UC_MODE_THUMB);cpu.mem_map(base,0x400000);cpu.mem_write(base,lk[512:])
    samples=[];voltage=0
    def instruction(_c,address,_size,_data):
        if address==exit:cpu.emu_stop();return
        if address==base+0xc6ec:
            if cpu.reg_read(R0)!=5:raise ValueError('Power admission call argument changed')
            samples.append(voltage);cpu.reg_write(R0,voltage);cpu.reg_write(PC,cpu.reg_read(LR));return
        if not entry<=address<entry+0x18:raise ValueError('Power oracle left inspected comparison')
    def access(_c,_access,address,size,_value,_data):
        if size!=4 or not stack-8<=address<=stack-4:
            raise ValueError('Power oracle accessed memory outside its bounded stack')
    cpu.hook_add(UC_HOOK_CODE,instruction)
    cpu.hook_add(UC_HOOK_MEM_READ,access);cpu.hook_add(UC_HOOK_MEM_WRITE,access)
    cases=[]
    for voltage in (3000,3499,3500,3520,3700,4200):
        samples.clear();cpu.reg_write(SP,stack);cpu.reg_write(LR,exit|1)
        cpu.emu_start(entry|1,exit,count=32,timeout=1_000_000)
        admitted=cpu.reg_read(R0)
        if cpu.reg_read(PC)!=exit or samples!=[voltage] or admitted!=int(voltage>=3500):
            raise ValueError('Original download power comparison changed')
        cases.append({'voltage_mv':voltage,'admitted':bool(admitted)})
    return {'lk_sha256':ram_image.LK_SHA256,'cases':cases,
            'voltage_acquisition_stubbed':True,'hardware_tested':False}


def qmu_fields(snapshot):
    """Replay the exact kernel's two EP1 disable RMWs, not whole driver code.

    Clock-ready context and register contents are synthetic. This proves the
    selected bit masks and preservation, never quiescence of a physical queue.
    """
    import touch_check
    from rng_check import original_kernel
    _,raw=original_kernel(snapshot)
    if hashlib.sha256(raw).hexdigest()!=touch_check.KERNEL_SHA256:
        raise ValueError('Exact original kernel required for the USB queue contract')
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE,UC_HOOK_MEM_READ,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import UC_ARM64_REG_X26,UC_ARM64_REG_X27,UC_ARM64_REG_X28,UC_ARM64_REG_PC
    cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
    cpu.mem_map(0x532000,4096);cpu.mem_write(0x532000,raw[0x532000:0x533000])
    context=0x60000000;mac=0x11200000;global_register=mac+0xb00
    cpu.mem_map(context,4096);cpu.mem_write(context+0x6c8,b'\1')
    cpu.mem_map(mac,4096)
    reads=[];writes=[];window=(0,0)
    def instruction(_c,address,_size,_data):
        if not window[0]<=address<window[1]:raise ValueError('Queue reference left its reviewed instruction window')
    def read_register(_c,_access,address,size,_value,_data):
        if address==global_register and size==4:reads.append(address)
        elif address!=context+0x6c8 or size!=1:raise ValueError('Unexpected queue-reference read')
    def write_register(_c,_access,address,size,value,_data):
        if address!=global_register or size!=4:raise ValueError('Unexpected queue-reference write')
        writes.append(value)
    cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_READ,read_register)
    cpu.hook_add(UC_HOOK_MEM_WRITE,write_register)
    cases=[]
    for window,mask in (((0x532378,0x5323a4),0x10000),((0x5324e4,0x532510),1)):
        for before in (0,0x8000,0x10001,0x18001):
            reads.clear();writes.clear();cpu.mem_write(global_register,struct.pack('<I',before))
            cpu.reg_write(UC_ARM64_REG_X26,context);cpu.reg_write(UC_ARM64_REG_X27,mac+0x800)
            cpu.reg_write(UC_ARM64_REG_X28,0) # EP1 index
            cpu.emu_start(window[0],window[1],count=32,timeout=1_000_000)
            if cpu.reg_read(UC_ARM64_REG_PC)!=window[1] or reads!=[global_register] or writes!=[before&~mask]:
                raise ValueError('Original EP1 disable mask/preservation differs')
            cases.append({'before':before,'clear_mask':mask,'after':writes[0]})
    return {'kernel_sha256':touch_check.KERNEL_SHA256,'register':global_register,
            'cases':cases,'clock_ready_context_stubbed':True,'hardware_tested':False}


def ep0_release(snapshot):
    """Verify SETUP release precedes IN data in the exact original kernel.

    Only the FIFO-direction handshake executes. Clock-ready context, CSR0's
    eventual completion and the delay primitive are synthetic, not hardware.
    """
    import touch_check
    from rng_check import original_kernel
    _,raw=original_kernel(snapshot)
    if hashlib.sha256(raw).hexdigest()!=touch_check.KERNEL_SHA256:
        raise ValueError('Exact original kernel required for EP0 handoff')
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE,UC_HOOK_MEM_READ,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import UC_ARM64_REG_X0,UC_ARM64_REG_X24,UC_ARM64_REG_X27,UC_ARM64_REG_LR,UC_ARM64_REG_PC
    cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
    cpu.mem_map(0x508000,4096);cpu.mem_write(0x508000,raw[0x508000:0x509000])
    context=0x19bb000;mac=0x11200000;csr=mac+0x12
    cpu.mem_map(context,4096);cpu.mem_write(context+0x6c8,b'\1');cpu.mem_map(mac,4096)
    cpu.mem_map(0x329000,4096) # delay stub, not a clock/USB implementation
    writes=[];reads=[];delays=[];pending=0
    def instruction(_c,address,_size,_data):
        if address==0x3297b8:
            if cpu.reg_read(UC_ARM64_REG_X0)!=0x418958:raise ValueError('EP0 delay argument changed')
            delays.append(1);cpu.reg_write(UC_ARM64_REG_PC,cpu.reg_read(UC_ARM64_REG_LR));return
        if not 0x50812c<=address<0x508170:raise ValueError('EP0 reference left its reviewed instruction window')
    def read(_c,_access,address,size,_value,_data):
        if address==csr and size==2:
            if writes!=[0x40]:raise ValueError('EP0 read before release')
            value=int(len(reads)<pending);reads.append(value);cpu.mem_write(csr,struct.pack('<H',value))
        elif address!=context+0x6c8 or size!=1:raise ValueError('Unexpected EP0-reference read')
    def write(_c,_access,address,size,value,_data):
        if address!=csr or size!=2 or value!=0x40:raise ValueError('Unexpected EP0-reference write')
        writes.append(value)
    cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_READ,read);cpu.hook_add(UC_HOOK_MEM_WRITE,write)
    cases=[]
    for pending in (0,1,7):
        writes.clear();reads.clear();delays.clear()
        cpu.reg_write(UC_ARM64_REG_X24,mac+0x10);cpu.reg_write(UC_ARM64_REG_X27,context)
        cpu.emu_start(0x50812c,0x508224,count=512,timeout=1_000_000)
        if (cpu.reg_read(UC_ARM64_REG_PC)!=0x508224 or writes!=[0x40]
                or reads!=[1]*pending+[0] or len(delays)!=pending):
            raise ValueError('Original EP0 release/readback order changed')
        cases.append({'pending_reads':pending,'csr_writes':list(writes),'csr_reads':list(reads)})
    return {'kernel_sha256':touch_check.KERNEL_SHA256,'cases':cases,
            'completion_and_delay_stubbed':True,'hardware_tested':False}


def run(lk, snapshot, *, fixture=True):
    if hashlib.sha256(lk).hexdigest()!=ram_image.LK_SHA256:
        raise ValueError('Exact inspected LK required for USB handoff')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM,UC_MODE_THUMB,UC_HOOK_CODE,UC_HOOK_MEM_READ,UC_HOOK_MEM_WRITE
    from unicorn.arm_const import UC_ARM_REG_R0 as R0,UC_ARM_REG_R1 as R1,UC_ARM_REG_R2 as R2,UC_ARM_REG_SP as SP,UC_ARM_REG_LR as LR,UC_ARM_REG_PC as PC
    base=0x56000000;phy=0x11f40000;exit=0x563e0000
    cpu=Uc(UC_ARCH_ARM,UC_MODE_THUMB);cpu.mem_map(base,0x400000);cpu.mem_write(base,lk[512:]);cpu.mem_map(phy,4096)
    values={r:0xa5a50000|r for r in (0x818,0x81c,0x820,0x868,0x86c)}
    writes=[];delays=[];environment=[];phase='phy';charging=0
    def returned(value=0):cpu.reg_write(R0,value);cpu.reg_write(PC,cpu.reg_read(LR))
    def string(address):return bytes(cpu.mem_read(address,128)).split(b'\0',1)[0]
    def code(_c,address,_s,_d):
        if address==exit:cpu.emu_stop();return
        if address==0x560526fc:
            delays.append(cpu.reg_read(R0));returned();return
        if phase=='charger':
            if address==0x5602095c:returned(0);return # no key/RTC override
            if address==0x56020938:returned(charging);return # environment read
            if address==0x5600c478:returned(1);return # cable present
            if address==0x5603f848:returned();return
            if not 0x560209e0<=address<0x56020a4a:raise ValueError('Charger path left inspected routine')
            return
        if phase=='policy':
            if address==0x56040920:returned(len(string(cpu.reg_read(R0))));return
            if address==0x56040990:
                n=cpu.reg_read(R2)
                if n>4:raise ValueError('Unbounded policy compare')
                returned(int(bytes(cpu.mem_read(cpu.reg_read(R0),n))!=bytes(cpu.mem_read(cpu.reg_read(R1),n))));return
            if address==0x5604044c:
                if cpu.reg_read(R0)!=4:raise ValueError('Unexpected policy allocation')
                returned(0x56310000);return
            if address==0x5604070c:
                if cpu.reg_read(R0)!=0x56310000 or cpu.reg_read(R2)!=4:raise ValueError('Unexpected policy memory')
                cpu.mem_write(0x56310000,bytes(4));returned(0x56310000);return
            if address==0x5604042c:
                if string(cpu.reg_read(R1))!=b'%d' or cpu.reg_read(R2)>1:raise ValueError('Unexpected policy value')
                cpu.mem_write(cpu.reg_read(R0),str(cpu.reg_read(R2)).encode()+b'\0');returned(1);return
            if address==0x56051190:
                environment.append([string(cpu.reg_read(R0)).decode(),string(cpu.reg_read(R1)).decode()]);returned();return
            if address in (0x56040480,0x5602832c,0x56028554,0x5603f848):returned();return
        allowed=((0x5600d2ec,0x5600d368),(0x5600d414,0x5600d4d8)) if phase=='phy' else ((0x56029018,0x5602906a),(0x56028fc4,0x56029006),(0x560208dc,0x56020922))
        if not any(a<=address<b for a,b in allowed):raise ValueError('USB oracle left its inspected code windows')
    def read(_c,_a,address,size,_v,_d):
        if phy<=address<phy+4096:
            if size!=4 or address-phy not in values:raise ValueError('Unexpected USB PHY read')
            cpu.mem_write(address,struct.pack('<I',values[address-phy]))
    def write(_c,_a,address,size,value,_d):
        if phy<=address<phy+4096:
            if size!=4 or address-phy not in values:raise ValueError('Unexpected USB PHY write')
            values[address-phy]=value;writes.append([address-phy,value])
    cpu.hook_add(UC_HOOK_CODE,code);cpu.hook_add(UC_HOOK_MEM_READ,read);cpu.hook_add(UC_HOOK_MEM_WRITE,write)
    def execute(entry):
        cpu.reg_write(SP,0x563d0000);cpu.reg_write(LR,exit|1)
        cpu.emu_start(entry|1,exit,count=3000,timeout=1_000_000)
        if cpu.reg_read(PC)!=exit:raise ValueError('USB oracle exceeded its instruction bound')
    execute(0x5600d2ec);execute(0x5600d414)
    trace=''.join(f'{r:04x},{v:08x}\n'for r,v in writes)
    if delays!=[800,800]:raise ValueError('PHY stabilization delays changed')
    if fixture and (port.BOARD/'reference/usb-phy-trace.txt').read_text()!=trace:
        raise ValueError('Rust PHY golden fixture differs from exact LK')
    # Registered OEM handler, not an arbitrary symbol guessed from a string.
    if struct.unpack_from('<I',lk,512+0x1aca8c+0x4a4)[0]!=0x56029019:
        raise ValueError('Boot-policy command registration changed')
    phase='policy';cases=[]
    for argument,expected in ((b' 0',[['off-mode-charge','0']]),(b' 1',[['off-mode-charge','1']]),(b' invalid',[]),(b'',[])):
        environment.clear();cpu.mem_write(0x56300000,argument+b'\0'+bytes(32));cpu.reg_write(R0,0x56300000)
        execute(0x56029018)
        if environment!=expected:raise ValueError('OEM boot-policy scope changed')
        cases.append({'argument':argument.decode(),'environment_calls':list(environment)})
    phase='charger';boot_cases=[]
    got=(0x56020a28+struct.unpack_from('<I',lk,512+0x20a58)[0])&0xffffffff
    mode=struct.unpack('<I',bytes(cpu.mem_read(got,4)))[0]
    for charging in (0,1):
        cpu.mem_write(mode,struct.pack('<I',7));execute(0x560209e0)
        observed=struct.unpack('<I',bytes(cpu.mem_read(mode,4)))[0]
        if observed!=(8 if charging else 0) or cpu.reg_read(R0)!=charging:
            raise ValueError('Cable-present charger policy no longer selects the expected boot mode')
        boot_cases.append({'off_mode_charge':charging,'usb_present':True,'boot_mode':observed})
    import battery_check
    return {'lk_sha256':ram_image.LK_SHA256,'phy_writes':len(writes),'phy_trace':trace,
            'battery_getvar_contract':battery_check.run(lk),
            'download_power_admission':download_power(lk),
            'qmu_disable_fields':qmu_fields(snapshot),
            'ep0_release':ep0_release(snapshot),
            'delays_us':delays,'policy_cases':cases,'cable_boot_cases':boot_cases,
            'hardware_tested':False,'environment_service_stubbed':True}
