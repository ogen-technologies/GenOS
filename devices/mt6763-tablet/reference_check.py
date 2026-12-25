"""Execute the exact AArch64 reference collector with simulated Linux syscalls.

No syscall from the emulated program reaches the host or USB. This proves ABI,
parsing, hashing and fail-closed behavior, not the stock kernel's seccomp support.
"""
import hashlib
from pathlib import Path
import struct
import sys

import port


def load_segments(raw):
    if raw[:8] != b'\x7fELF\x02\x01\x01\x00' or len(raw) > 1024**2:
        raise ValueError('Bounded static AArch64 ELF required')
    kind, machine, version, entry, phoff = struct.unpack_from('<HHIQQ', raw, 16)
    size, count = struct.unpack_from('<HH', raw, 54)
    if (kind, machine, version, size) != (2,183,1,56) or not 1 <= count <= 8:
        raise ValueError('Static reference collector ABI differs')
    segments = []
    stack = False
    for index in range(count):
        ptype, flags, off, va, _pa, filesz, memsz, align = struct.unpack_from('<IIQQQQQQ', raw, phoff+index*size)
        if ptype in (2,3): raise ValueError('Dynamic loading is forbidden')
        if ptype == 0x6474e551:
            if flags != 6: raise ValueError('Executable stack forbidden')
            stack = True
        if ptype != 1 or memsz == 0: continue
        if (flags not in (4,5,6) or filesz > memsz or off+filesz > len(raw)
                or not 0x400000 <= va < va+memsz <= 0x500000 or align != 4096):
            raise ValueError('Reference ELF extent/permissions changed')
        lo, hi = va&~4095, (va+memsz+4095)&~4095
        if any(lo < b and a < hi for a,b,*_ in segments): raise ValueError('Overlapping ELF pages')
        segments.append((lo,hi,va,raw[off:off+filesz],flags))
    if not stack or not any(a<=entry<b and flags==5 for a,b,_,_,flags in segments):
        raise ValueError('Missing executable entry or non-executable stack')
    return entry, segments


def filter_decision(code, nr, args, arch=0xc00000b7):
    data = struct.pack('<iIQQQQQQQ', nr, arch, 0, *args)
    acc, pc = 0, 0
    for _ in range(256):
        op, yes, no, value = code[pc]; pc += 1
        if op == 0x20:
            if value % 4 or value+4 > len(data): raise ValueError('Invalid seccomp data load')
            acc = struct.unpack_from('<I',data,value)[0]
        elif op == 0x15: pc += yes if acc == value else no
        elif op == 0x06: return value
        else: raise ValueError('Unsupported seccomp instruction')
    raise ValueError('Unbounded seccomp program')


def execute(raw, boot, *, session, deny_filter=False, wrong_partition=False, missing_power=False,
            charger=False, missing_charger=False, foreign_fs=False, deny_second_filter=False,
            charger_io_error=False, charger_log=False, log_error=0, log_missing=False,
            log_stale=False, log_truncated=False, log_periodic=False, log_wait_error=False,
            log_initial_partial=False,
            log_inflight=False, retained_session=None,retained_missing=False,
            retained_foreign=False,retained_split=False):
    sys.path.insert(0,str(port.ROOT/'.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_INTR
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2,
        UC_ARM64_REG_X3, UC_ARM64_REG_X4, UC_ARM64_REG_X5, UC_ARM64_REG_X8,
        UC_ARM64_REG_SP, UC_ARM64_REG_PC)
    entry, segments = load_segments(raw)
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    for lo,hi,va,data,flags in segments:
        cpu.mem_map(lo,hi-lo,(flags&4)>>2 | (flags&2) | (flags&1)<<2)
        cpu.mem_write(va,data)
    base = 0x7f000000; cpu.mem_map(base,0x100000)
    sp = base+0x80000; position = base+0x90000
    argv = []
    for arg in (b'/tmp/update-binary',b'3',b'4',b'/sideload/package.zip'):
        cpu.mem_write(position,arg+b'\0');argv.append(position);position+=128
    cpu.mem_write(sp,struct.pack('<6Q',4,*argv,0)); cpu.reg_write(UC_ARM64_REG_SP,sp)
    paths = {'/sys/class/power_supply/battery/voltage_now':b'3763000\n',
             '/sys/class/power_supply/battery/current_now':b'150000\n',
             '/sys/class/power_supply/battery/temp':b'270\n',
             '/sys/class/power_supply/battery/status':b'Charging\n',
             '/sys/class/power_supply/battery/health':b'Good\n',
             '/sys/class/power_supply/usb/online':b'1\n',
             '/sys/class/block/mmcblk0p24/start':b'0\n' if wrong_partition else b'811008\n',
             '/sys/class/block/mmcblk0p24/size':b'65536\n',
             '/dev/block/mmcblk0p24':boot}
    if retained_session is not None:
        nonce=bytes.fromhex('11'*16 if retained_foreign else retained_session)
        a,b=struct.unpack('<QQ',nonce)
        def record(stage,a,b):
            return f'OGEN_BOOT_V1 id=00050001 stage={stage:08x} a={a:016x} b={b:016x}\n'.encode()
        content=(b'private unrelated kernel content\n'+record(1,a,b)
            +record(0x4f0,1,660)+record(0x31,545,0)+record(0x491,180_000_000,2)
            +record(0x492,360_000_000,3)+record(0x493,540_000_000,4)
            +record(0x498,2,545_000_000)+record(0x498,7,0))
        if not retained_missing:paths['/sys/fs/pstore/console-ramoops-0']=content
    if missing_power: paths = {k:v for k,v in paths.items() if '/power_supply/' not in k}
    files = {}; filters = []; output = bytearray(); reads = 0; opens = []; exit_code = None
    deadlines = []; sleeps = []; prefiltered = []
    selector_path = '/sys/bus/platform/devices/eta696x/eta696x_access'
    selections = []; rewinds = []; charger_registers = {11:20, 4:128, 8:44, 1:27, 5:143}
    log_reads=[]; log_buffers=[]
    deadline=75 if charger_log else 45
    def elapsed():
        return sum(sec for sec,ns in sleeps if not (log_wait_error and sec==1))

    def immutable(address, data):
        return any(flags == 4 and va <= address and address+len(data) <= va+len(content)
                   and content[address-va:address-va+len(data)] == data
                   for _lo,_hi,va,content,flags in segments)
    regs = (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2, UC_ARM64_REG_X3, UC_ARM64_REG_X4, UC_ARM64_REG_X5)

    def interrupt(_cpu, exception, _data):
        nonlocal reads, exit_code
        if exception != 2: raise ValueError(f'Unexpected CPU exception {exception}')
        nr = cpu.reg_read(UC_ARM64_REG_X8); a = [cpu.reg_read(r) for r in regs]
        if any(filter_decision(code,nr,a) != 0x7fff0000 for code in filters):
            raise ValueError(f'Collector attempted filtered syscall {nr}')
        if not filters:
            prefiltered.append(nr)
            if nr not in (80,57,134,135,103,167,277,94): raise ValueError('I/O before sandbox')
        result = 0
        if nr == 80:
            if a[0] != 4: raise ValueError('Wrong recovery output FD')
            cpu.mem_write(a[1],bytes(16)+struct.pack('<I',0o010600)+bytes(124))
        elif nr == 57: files.pop(a[0],None)
        elif nr == 134:
            if a[:1] != [14] or a[3] != 8 or bytes(cpu.mem_read(a[1],32)) != bytes(32):
                raise ValueError('SIGALRM must be restored')
        elif nr == 135:
            if a[0] != 1 or a[3] != 8 or struct.unpack('<Q',cpu.mem_read(a[1],8))[0] != 1<<13:
                raise ValueError('SIGALRM must be unblocked')
        elif nr == 103:
            timer = struct.unpack('<4q',cpu.mem_read(a[1],32)); deadlines.append(timer)
            if a[0] or timer != (0,0,deadline,0): raise ValueError('Process deadline required')
        elif nr == 167:
            if a[:5] != [38,1,0,0,0]: raise ValueError('No-new-privileges ABI differs')
        elif nr == 277:
            if a[:2] != [1,0]: raise ValueError('Seccomp filter ABI differs')
            n = struct.unpack('<H',cpu.mem_read(a[2],2))[0]
            address = struct.unpack('<Q',cpu.mem_read(a[2]+8,8))[0]
            if not 1<=n<=256: raise ValueError('Unbounded filter')
            loaded = [struct.unpack('<HBBI',cpu.mem_read(address+8*i,8)) for i in range(n)]
            if deny_filter or deny_second_filter and filters: result = -22
            else: filters.append(loaded)
        elif nr == 56:
            path = bytes(cpu.mem_read(a[1],128)).split(b'\0')[0].decode('ascii'); opens.append(path)
            if a[2] == 0xa0002:
                if (not charger or len(filters) != 1 or path != selector_path
                        or not immutable(a[1], path.encode()+b'\0') or 0 in files):
                    raise ValueError('Foreign writable open attempted')
                if missing_charger: result = -2
                else: files[0] = [b'',0,path]; result = 0
            elif a[2] != 0x80000: raise ValueError('Writable open attempted')
            elif path not in paths: result = -2
            else:
                result = next(i for i in range(64) if i != 4 and i not in files)
                files[result] = [paths[path],0,path]
        elif nr == 63:
            data, offset, path = files[a[0]]; part=data[offset:offset+a[2]]
            if retained_split and path.startswith('/sys/fs/pstore/'):
                part=part[:13]
            if a[2]>4096: raise ValueError('Unbounded read')
            if path == '/dev/block/mmcblk0p24': reads += len(part)
            cpu.mem_write(a[1],part); files[a[0]][1]+=len(part);result=len(part)
        elif nr == 64:
            if a[0] == 0:
                token = bytes(cpu.mem_read(a[1],a[2]))
                if (not charger or len(filters) != 2 or missing_charger or foreign_fs
                        or a[2] != 1 or token not in (b'b',b'4',b'8',b'1',b'5')
                        or not immutable(a[1],token) or files[0][2] != selector_path):
                    raise ValueError('Unreviewed sysfs write')
                register = int(token,16); selections.append(register)
                files[0][0] = f'{charger_registers[register]}\n'.encode()
                files[0][1] = 1
                result = -5 if charger_io_error else 1
            else:
                if a[0]!=4 or a[2]>192: raise ValueError('Non-pipe or oversized write')
                output.extend(cpu.mem_read(a[1],a[2]));result=a[2]
                if len(output)>4096: raise ValueError('Unbounded report')
        elif nr == 44:
            if not charger or a[0] != 0 or files[0][2] != selector_path:
                raise ValueError('Foreign filesystem inspection')
            cpu.mem_write(a[1],struct.pack('<Q',0xef53 if foreign_fs else 0x62656572)+bytes(112))
        elif nr == 62:
            if a[:3] != [0,0,0] or files[0][2] != selector_path:
                raise ValueError('Non-selector seek')
            files[0][1] = 0; rewinds.append(0)
        elif nr == 29:
            if a[1]!=0x80081272 or files[a[0]][2]!='/dev/block/mmcblk0p24': raise ValueError('Mutable ioctl')
            cpu.mem_write(a[2],struct.pack('<Q',32*1024**2))
        elif nr == 101:
            delay=struct.unpack('<2q',cpu.mem_read(a[0],16)); sleeps.append(delay)
            if (delay not in (((10,0),(1,0)) if charger_log else ((10,0),))
                    or sleeps.count((10,0))>2 or sleeps.count((1,0))>40):
                raise ValueError('Unbounded sleep')
            if log_wait_error and delay==(1,0):result=-4
        elif nr == 113:
            if not charger_log or a[0]!=1:raise ValueError('Wrong collector clock')
            cpu.mem_write(a[1],struct.pack('<2q',124+elapsed(),123456000))
        elif nr == 116:
            if not charger_log or a[0]!=3 or a[2]!=65536:
                raise ValueError('Only bounded non-consuming log snapshots are allowed')
            log_reads.append(3);log_buffers.append(a[1])
            if len(log_reads)>43:raise ValueError('Unbounded charger-log retry')
            age=(12+elapsed())%20 if log_periodic else 32 if log_stale else 1
            stamp=124+elapsed()-age
            content=f'<6>[ {stamp}.123456] [eta696x] '.encode()
            for i in range(12):
                content+=f'<6>[ {stamp}.123457] [0x{i:x}]=0x{i*17:x} '.encode()
            if log_missing:content=b'unrelated private kernel message'
            if log_truncated or log_inflight and age==0 or log_initial_partial and elapsed()<18:
                content+=f'\n<6>[ {stamp}.123456] [eta696x] [0x0]=0x0 '.encode()
            if log_error:result=log_error
            else:cpu.mem_write(a[1],content);result=len(content)
        elif nr == 94: exit_code=a[0];cpu.emu_stop()
        else: raise ValueError(f'Unmodeled syscall {nr}')
        cpu.reg_write(UC_ARM64_REG_X0,result & ((1<<64)-1))

    cpu.hook_add(UC_HOOK_INTR,interrupt)
    cpu.emu_start(entry,0,timeout=20_000_000,count=100_000_000)
    if exit_code is None: raise ValueError(f'Collector did not exit at PC {cpu.reg_read(UC_ARM64_REG_PC):x}')
    lines=output.decode('ascii').splitlines()
    if any(not line.startswith('ui_print ') for line in lines): raise ValueError('Unexpected Recovery command')
    if deny_filter:
        if exit_code != 82 or opens or reads or output: raise ValueError('Sandbox failure did not refuse all I/O')
    elif retained_session is not None:
        if exit_code!=0 or sleeps or reads or deadlines!=[(0,0,45,0)]:
            raise ValueError('Retained diagnostic must be read-only and immediate')
        if lines[-1]!=f'ui_print OGEN TRACE FINAL {session}' or len(lines)!=8:
            raise ValueError('Retained projection must fit in eight visible lines')
        found=not(retained_missing or retained_foreign)
        expected='ui_print Erreur 498 2 545000000' if found else 'ui_print Erreur 0 0 0'
        if expected not in lines or b'private unrelated' in output:
            raise ValueError('Wrong trace selection or private text exposed')
        if any(path not in ('/sys/fs/pstore/console-ramoops','/sys/fs/pstore/console-ramoops-0',
                           '/proc/last_kmsg') for path in opens):
            raise ValueError('Retained reader opened an unrelated source')
    elif deny_second_filter:
        if exit_code != 84 or selections or reads or output:
            raise ValueError('Final sandbox failure did not refuse selector I/O')
    else:
        retries=3 if log_wait_error else 40 if log_stale or log_truncated else 18 if log_initial_partial else (29 if log_inflight else 28) if log_periodic else 0
        expected_sleeps=([(1,0)]*(9 if log_inflight else 8)+[(10,0)]+[(1,0)]*10+[(10,0)]+[(1,0)]*10 if log_periodic
            else [(1,0)]*retries+[(10,0)]*2 if not log_wait_error and (log_stale or log_truncated or log_initial_partial)
            else [(1,0)]*(retries//3)+[(10,0)]+[(1,0)]*(retries//3)+[(10,0)]+[(1,0)]*(retries//3))
        if exit_code != 0 or deadlines != [(0,0,deadline,0)] or sleeps != expected_sleeps:
            raise ValueError('Collector lifecycle differs')
        if not lines or lines[-1]!=f'ui_print OGEN REF FINAL {session}':
            raise ValueError('Final visible session changed')
        visible=lines[-9:]
        required=('ui_print Sandbox:','ui_print BOOT match:',
                  'ui_print S0:','ui_print S1:','ui_print S2:')
        if not wrong_partition:required+=('ui_print SHA A:','ui_print SHA B:')
        if any(not any(line.startswith(prefix) for line in visible) for prefix in required):
            raise ValueError('The complete protected report must fit in the nine-line visible tail')
        expected = b'BOOT match: 0' if wrong_partition else b'BOOT match: 1'
        if expected not in output or reads != (0 if wrong_partition else len(boot)):
            raise ValueError('Readback comparison differs')
        if not wrong_partition:
            digest=hashlib.sha256(boot).hexdigest()
            if f'SHA A: {digest[:32]}'.encode() not in output or f'SHA B: {digest[32:]}'.encode() not in output:
                raise ValueError('Digest differs from independent host implementation')
        for i in range(3):
            text='- - - - - -' if missing_power else '3763000 150000 270 1 1 1'
            if charger:
                text += ' | C: '+('- - - - - - -' if missing_charger or foreign_fs or charger_io_error
                                  else '20 128 44 27 143 128 20')
                text += ' | E: '+('1 -2' if missing_charger else '3 61267' if foreign_fs
                                 else '5 -5' if charger_io_error else '9 0')
            if charger_log:
                unavailable=log_error or log_missing or log_stale or log_truncated
                text+=' | H: '+('--'*12+' -' if unavailable else
                                '00112233445566778899aabb '+('0' if log_periodic and not log_inflight else '1000'))
                text+=' | E: '+(f'1 {log_error}' if log_error else '2 -61' if log_missing
                               else '4 -4' if log_wait_error else '3 -116' if log_stale else '2 -74' if log_truncated else '9 0')
            if f'ui_print S{i}: {text}' not in lines: raise ValueError('Raw measurements changed')
        expected_selectors = [11,4,8,1,5,4,11]*3 if charger and not (missing_charger or foreign_fs) else []
        if selections != expected_selectors:
            raise ValueError('Unexpected number or ordering of read selectors')
        if len(rewinds) != len(selections)*(1 if charger_io_error else 2):
            raise ValueError('Unbounded selector seek')
        expected_reads=3 if log_wait_error else 3+retries
        if log_reads != ([3]*expected_reads if charger_log else []):raise ValueError('Unbounded log reads')
        if any(bytes(cpu.mem_read(address,65536))!=bytes(65536) for address in log_buffers):
            raise ValueError('Private kernel log text was retained')
    return {'exit_code':exit_code,'boot_bytes_read':reads,'opened_paths':sorted(set(opens)),
            'sandbox_installed':bool(filters),'sandbox_filter_count':len(filters),'public_report':lines,
            'charger_read_selectors':selections,
            'kernel_log_snapshots':len(log_reads),
            'device_mutations':False,'native_hardware_tested':False}
