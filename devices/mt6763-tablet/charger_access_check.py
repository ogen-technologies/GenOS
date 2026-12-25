"""Replay the saved charger's sysfs read-selector, without any hardware I/O.

One-byte hexadecimal requests enter the read branch. Four-byte requests enter
the configuration branch and are deliberately forbidden by the collector.
The reference ignores I2C errors: failure produces zero, never valid identity.
"""
import struct
import sys

import port
import touch_check
from rng_check import original_kernel
from device_support.discovery.dtb import parse
from device_support.discovery.bundle import read

PATH = '/sys/bus/platform/devices/eta696x/eta696x_access'
REGISTERS = (11, 4, 8, 1, 5)


def log_contract(snapshot):
    """Existing firmware dumps, not new bus accesses from the collector.

    The driver can log a stale cached byte after I2C failure. Preserve this
    limitation; a parsed register dump is never hardware attestation.
    """
    _, raw = original_kernel(snapshot)
    if dict((n,a) for n,_,a in touch_check.symbols(raw)).get('eta696x_dump_register') != 0x8e4574:
        raise ValueError('Reference charger logger changed')
    for offset, value in ((0xfe22ae,b'\x016[eta696x] \0'),(0xfe22bb,b'\x016[0x%x]=0x%x \0')):
        if raw[offset:offset+len(value)] != value: raise ValueError('Charger log grammar changed')
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc,UC_ARCH_ARM64,UC_MODE_ARM,UC_HOOK_CODE,UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0 as X0,UC_ARM64_REG_X1 as X1,
        UC_ARM64_REG_X2 as X2,UC_ARM64_REG_SP as SP,UC_ARM64_REG_LR as LR,UC_ARM64_REG_PC as PC)
    base=touch_check.VIRTUAL_BASE;cpu=Uc(UC_ARCH_ARM64,UC_MODE_ARM)
    cpu.mem_map(base,0x4000000);cpu.mem_write(base,raw)
    scratch=0x60000000;stack=scratch+0xf000;stop=base+0x3fff000
    cpu.mem_map(scratch,65536)
    cpu.mem_write(base+0x1d291b8,struct.pack('<Q',scratch))
    cpu.mem_write(scratch+2,struct.pack('<H',0x6b))
    cpu.mem_write(scratch+0x18,struct.pack('<Q',scratch+0x1000))
    cpu.mem_write(base+0x18d7082,b'\0')
    calls=[];printed=[];failed=False

    def returned(result=0):
        cpu.reg_write(X0,result&((1<<64)-1));cpu.reg_write(PC,cpu.reg_read(LR))

    def instruction(_cpu,address,_size,_data):
        at=address-base
        if address==stop:cpu.emu_stop();return
        if at in (0xc532e4,0xc5355c):
            if cpu.reg_read(X0)!=base+0x1836dd0:raise ValueError('Foreign log lock')
            returned();return
        if at==0x9a2c4:
            fmt=cpu.reg_read(X0)-base
            if fmt==0xfe22ae:printed.append('start')
            elif fmt==0xfe22bb:printed.append((cpu.reg_read(X1),cpu.reg_read(X2)))
            elif not (failed and fmt==0xfe2177):raise ValueError('Unexpected charger log call')
            returned();return
        if at==0x8bb45c:
            table=cpu.reg_read(X1)
            if cpu.reg_read(X0)!=scratch+0x1000 or cpu.reg_read(X2)!=2:
                raise ValueError('Unexpected charger dump transfer')
            first=struct.unpack('<HHH2xQ',cpu.mem_read(table,16))
            second=struct.unpack('<HHH2xQ',cpu.mem_read(table+16,16))
            index=len(calls)
            if (index>=12 or first[:3]!=(0x6b,0,1) or second[:3]!=(0x6b,1,1)
                    or not stack-256<=first[3]<stack
                    or bytes(cpu.mem_read(first[3],1))!=bytes([index])
                    or second[3]!=base+0x1d29198+index):
                raise ValueError('Charger dump register ordering changed')
            calls.append(index)
            if not failed:cpu.mem_write(second[3],bytes([index*17]))
            returned(-6 if failed else 2);return
        if not 0x8e4574<=at<0x8e46c4:raise ValueError(f'Unmodeled charger log instruction {at:x}')

    def mutation(_cpu,_access,address,size,_value,_data):
        if not stack-256<=address<=stack-size:raise ValueError('Unmodeled charger dump write')

    cpu.hook_add(UC_HOOK_CODE,instruction);cpu.hook_add(UC_HOOK_MEM_WRITE,mutation)
    for failed in (False,True):
        cpu.mem_write(base+0x1d29198,b'\xa5'*12);calls.clear();printed.clear()
        cpu.reg_write(SP,stack);cpu.reg_write(LR,stop)
        cpu.emu_start(base+0x8e4574,stop,count=2048,timeout=1_000_000)
        expected=['start']+[(i,165 if failed else i*17) for i in range(12)]
        if cpu.reg_read(PC)!=stop or calls!=list(range(12)) or printed!=expected:
            raise ValueError('Original charger log model differs')
    return {'schema':1,'kind':'exact-reference-charger-log','cases':2,'passed':True,
            'kernel_sha256':touch_check.KERNEL_SHA256,'device_mutations':False,
            'hardware_tested':False,'i2c_and_logging_simulated':True,
            'read_errors_can_leave_cached_values':True}


def run(snapshot):
    _, raw = original_kernel(snapshot)
    names = {name: at for name, _, at in touch_check.symbols(raw)}
    if any(names.get(name) != at for name, at in (
            ('eta696x_access_store', 0x8e5f54), ('eta696x_access_show', 0x8e5f00),
            ('eta696x_read_interface', 0x8e3788), ('eta696x_config_interface', 0x8e3944))):
        raise ValueError('Exact reference charger selector required')
    tree = parse(read(snapshot / 'runtime.dtb', 0x80000))
    if tree.nodes['/eta696x']['compatible'] != b'mediatek,eta696x_chg_driver\0':
        raise ValueError('Exact charger platform node required')
    base = touch_check.VIRTUAL_BASE
    attr = struct.unpack_from('<QQQQ', raw, 0x1837278)
    if attr != (base+0xfe2a86, 0o644, base+0x8e5f00, base+0x8e5f54):
        raise ValueError('Charger platform attribute changed')
    # Platform probe attaches this attribute to its own device (not to the
    # similarly named charger-class device or the I2C child).
    if raw[0x8e4944:0x8e4954].hex() != '817a00f021e00991e00314aa7418eb97':
        raise ValueError('Charger attribute registration changed')
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE, UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0 as X0, UC_ARM64_REG_X1 as X1,
        UC_ARM64_REG_X2 as X2, UC_ARM64_REG_X3 as X3, UC_ARM64_REG_SP as SP,
        UC_ARM64_REG_LR as LR, UC_ARM64_REG_PC as PC)
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000); cpu.mem_write(base, raw)
    scratch = 0x60000000; stack = scratch+0xf000
    cpu.mem_map(scratch, 65536)
    cpu.mem_write(base+0x1d291b8, struct.pack('<Q', scratch))
    cpu.mem_write(scratch+2, struct.pack('<H', 0x6b))
    cpu.mem_write(scratch+0x18, struct.pack('<Q', scratch+0x1000))
    cpu.mem_write(base+0x18d700a, b'\0'); cpu.mem_write(base+0x18d7032, b'\0')
    exit_address = base+0x3fff000; cache = base+0x1d291b4
    request = scratch+0x2000; output = scratch+0x3000
    transfers = []
    register, value, failed = 0, 0, False

    def returned(result=0):
        cpu.reg_write(X0, result & ((1 << 64)-1)); cpu.reg_write(PC, cpu.reg_read(LR))

    def instruction(_cpu, address, _size, _data):
        at = address-base
        if address == exit_address:
            cpu.emu_stop(); return
        if at == 0x9a2c4:  # logging only
            returned(); return
        if at == 0x338124:  # bounded snprintf target supplied by sysfs
            if (cpu.reg_read(X0) != output or cpu.reg_read(X1) != base+0xf9978f
                    or raw[0xf9978f:0xf99793] != b'%u\n\0'
                    or cpu.reg_read(X2) != (0 if failed else value)):
                raise ValueError('Charger selector show ABI changed')
            text=f'{cpu.reg_read(X2)}\n'.encode()
            cpu.mem_write(output,text+b'\0'); returned(len(text)); return
        if at in (0xc532e4, 0xc5355c):
            if cpu.reg_read(X0) != base+0x1836dd0:
                raise ValueError('Foreign charger lock')
            returned(); return
        if at == 0x3488d4:  # strict known hexadecimal token, no general parser
            if (cpu.reg_read(X0) != request or cpu.reg_read(X1) != 16
                    or bytes(cpu.mem_read(request, 2)) != f'{register:x}'.encode()+b'\0'):
                raise ValueError('Foreign charger selector')
            destination = cpu.reg_read(X2)
            if not stack-64 <= destination <= stack-4:
                raise ValueError('Foreign selector parser destination')
            cpu.mem_write(destination, struct.pack('<I', register)); returned(); return
        if at == 0x8bb45c:
            table = cpu.reg_read(X1)
            if cpu.reg_read(X0) != scratch+0x1000 or cpu.reg_read(X2) != 2:
                raise ValueError('Selector is not a repeated-start register read')
            first = struct.unpack('<HHH2xQ', cpu.mem_read(table, 16))
            second = struct.unpack('<HHH2xQ', cpu.mem_read(table+16, 16))
            if (first[:3] != (0x6b, 0, 1) or second[:3] != (0x6b, 1, 1)
                    or bytes(cpu.mem_read(first[3], 1)) != bytes([register])
                    or not all(stack-256 <= p < stack for p in (first[3], second[3]))):
                raise ValueError('Unexpected register transfer')
            transfers.append(register)
            if not failed: cpu.mem_write(second[3], bytes([value]))
            returned(-6 if failed else 2); return
        if not (0x8e5f00 <= at < 0x8e60a8 or 0x8e3788 <= at < 0x8e3940):
            raise ValueError(f'Selector reached an unreviewed or writable path: {at:x}')

    def mutation(_cpu, _access, address, size, _value, _data):
        if not (stack-256 <= address <= stack-size or (address, size) == (cache, 1)):
            raise ValueError('Selector wrote outside its stack/software cache')

    cpu.hook_add(UC_HOOK_CODE, instruction); cpu.hook_add(UC_HOOK_MEM_WRITE, mutation)
    for register in REGISTERS:
        for value in range(256):
            for failed in (False, True):
                cpu.mem_write(request, f'{register:x}'.encode()+b'\0')
                cpu.mem_write(cache, b'\xa5'); transfers.clear()
                cpu.reg_write(SP, stack); cpu.reg_write(LR, exit_address)
                cpu.reg_write(X2, request); cpu.reg_write(X3, 1)
                cpu.emu_start(base+0x8e5f54, exit_address, count=256, timeout=1_000_000)
                if (cpu.reg_read(PC) != exit_address or cpu.reg_read(X0) != 1
                        or transfers != [register]
                        or bytes(cpu.mem_read(cache, 1)) != bytes([0 if failed else value])):
                    raise ValueError('Reference read selector result changed')
                cpu.reg_write(SP, stack); cpu.reg_write(LR, exit_address)
                cpu.reg_write(X2, output)
                cpu.emu_start(base+0x8e5f00, exit_address, count=64, timeout=1_000_000)
                text=f'{0 if failed else value}\n'.encode()
                if (cpu.reg_read(PC) != exit_address or cpu.reg_read(X0) != len(text)
                        or bytes(cpu.mem_read(output,len(text))) != text or transfers != [register]):
                    raise ValueError('Reference selector show changed its result or accessed I2C')
    return {'schema': 1, 'kind': 'exact-reference-charger-sysfs-read-selector',
            'kernel_sha256': touch_check.KERNEL_SHA256, 'path': PATH,
            'registers': list(REGISTERS), 'cases': len(REGISTERS)*256*2,
            'passed': True, 'hardware_tested': False, 'device_mutations': False,
            'i2c_logging_parser_and_locks_simulated': True,
            'configuration_write_path_reached': False,
            'read_errors_indistinguishable_from_zero': True}
