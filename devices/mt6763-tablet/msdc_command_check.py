"""Execute exact original MSDC command/PIO fragments on synthetic MMIO only.

No Android/Linux code is linked into OGEN. The model establishes instruction
operands and register accesses, not physical card behavior or timing.
"""
import struct
import sys

import port
import touch_check
from rng_check import original_kernel


def run(snapshot, *, include_writes=False):
    _, raw = original_kernel(snapshot)
    names = {offset: name for name, _kind, offset in touch_check.symbols(raw)}
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2,
        UC_ARM64_REG_X19, UC_ARM64_REG_X20, UC_ARM64_REG_X21, UC_ARM64_REG_X22,
        UC_ARM64_REG_X23, UC_ARM64_REG_X26, UC_ARM64_REG_X27, UC_ARM64_REG_X29,
        UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)

    base = touch_check.VIRTUAL_BASE
    host, cmd, stack, mmio = 0x60000000, 0x60001000, 0x62008000, 0x11230000
    reports = []

    def execute(label, start, stop, registers, words, *, fifo_words=(), memory=()):
        cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
        for address, size in ((base, 0x4000000), (host, 0x10000),
                              (stack & ~0xffff, 0x10000), (mmio, 0x10000)):
            cpu.mem_map(address, size)
        cpu.mem_write(base, raw)
        cpu.mem_write(host + 0x78, struct.pack('<Q', mmio))
        cpu.mem_write(host + 0x70, struct.pack('<I', 512))
        reads, writes, calls = [], [], []
        fifo = iter(fifo_words)
        for address, size, value in words:
            cpu.mem_write(address, int(value).to_bytes(size, 'little'))
        for address, data in memory:
            cpu.mem_write(address,data)

        def step(_cpu, address, _size, _user):
            if address == base + stop:
                cpu.emu_stop()
                return
            name = names.get(address - base)
            if name and address != base + start:
                if name not in ('_raw_spin_lock_irqsave', '_raw_spin_unlock_irqrestore', 'mmc_cmd_log'):
                    raise ValueError('Unexpected original MSDC dependency: ' + name)
                calls.append(name)
                cpu.reg_write(UC_ARM64_REG_X0, 0)
                cpu.reg_write(UC_ARM64_REG_PC, cpu.reg_read(UC_ARM64_REG_LR))

        def access(_cpu, mode, address, size, value, _user):
            if not mmio <= address < mmio + 0x10000:
                return
            if size != 4:
                raise ValueError('Original MSDC model used a non-word access')
            if mode == 16:
                reads.append(address - mmio)
                if address == mmio + 0x1c:
                    try:
                        cpu.mem_write(address, struct.pack('<I', next(fifo)))
                    except StopIteration as error:
                        raise ValueError('Original PIO read exceeded its FIFO fixture') from error
            else:
                writes.append((address - mmio, value))

        cpu.hook_add(UC_HOOK_CODE, step)
        cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, access)
        for register, value in {UC_ARM64_REG_SP: stack, UC_ARM64_REG_LR: base + 0x3fff000,
                                **registers}.items():
            cpu.reg_write(register, value)
        cpu.emu_start(base + start, base + stop + 4, count=30000, timeout=2_000_000)
        if cpu.reg_read(UC_ARM64_REG_PC) != base + stop:
            raise ValueError('Original MSDC fragment did not reach its bounded stop')
        report = {'id': label, 'reads': reads, 'writes': writes, 'stubbed_calls': calls}
        reports.append(report)
        return cpu, report

    for flags in (0x35, 0xb5):
        _, issued = execute('ext-csd-command-' + hex(flags), 0x94c1ec, 0x94c520,
            {UC_ARM64_REG_X0: host, UC_ARM64_REG_X1: cmd, UC_ARM64_REG_X2: 10000},
            [(cmd, 4, 8), (cmd + 4, 4, 0), (cmd + 0x18, 4, flags)])
        if issued['writes'] != [(0x10, 0), (0x38, 0), (0x34, 0x02000888)]:
            raise ValueError('Original one-block CMD8 encoding differs')

    for argument in (0,1,61071359):
        _, issued = execute('read-single-sector-' + str(argument), 0x94c1ec, 0x94c520,
            {UC_ARM64_REG_X0:host,UC_ARM64_REG_X1:cmd,UC_ARM64_REG_X2:10000},
            [(cmd,4,17),(cmd+4,4,argument),(cmd+0x18,4,0xb5)])
        if issued['writes'] != [(0x10,0),(0x38,argument),(0x34,0x02000891)]:
            raise ValueError('Original one-block CMD17 encoding/address differs')

    _, blocks = execute('single-block-count', 0x94f3a8, 0x94f3b8,
        {UC_ARM64_REG_X21: cmd, UC_ARM64_REG_X22: mmio}, [(cmd + 0xc, 4, 1)])
    if blocks['writes'] != [(0x50, 1)]:
        raise ValueError('Original block count register differs')

    for interrupt in (0x100, 0x200, 0x400):
        _, response = execute('command-interrupt-' + hex(interrupt), 0x94c82c, 0x94c9b8,
            {UC_ARM64_REG_X0: host, UC_ARM64_REG_X1: cmd, UC_ARM64_REG_X2: 10000},
            [(mmio + 0xc, 4, interrupt)])
        if response['writes'] != [(0xc, interrupt)]:
            raise ValueError('Original command completion/error acknowledgment differs')

    pattern = tuple(0x10203040 + index for index in range(16))
    cpu, burst = execute('pio-64-byte-read', 0x94d590, 0x94d638,
        {UC_ARM64_REG_X22: 512, UC_ARM64_REG_X23: mmio + 0x1c,
         UC_ARM64_REG_X26: host + 0x2000, UC_ARM64_REG_X29: stack},
        [(stack - 0x58, 8, mmio + 0x14), (mmio + 0x14, 4, 64)], fifo_words=pattern)
    if (burst['writes'] or burst['reads'] != [0x14] + [0x1c] * 16
            or bytes(cpu.mem_read(host + 0x2000, 64)) != struct.pack('<16I', *pattern)):
        raise ValueError('Original FIFO read width/order differs')

    for interrupt in (0x1000, 0x4000, 0x8000):
        _, data = execute('data-interrupt-' + hex(interrupt), 0x94d27c, 0x94d2a4,
            {UC_ARM64_REG_X20: host, UC_ARM64_REG_X27: mmio + 0xc},
            [(mmio + 0xc, 4, interrupt)])
        if data['writes'] != [(0xc, interrupt)]:
            raise ValueError('Original PIO completion/error acknowledgment differs')

    if include_writes:
        for argument in (0,1,61071359):
            _, issued=execute('write-single-sector-'+str(argument),0x94c1ec,0x94c520,
                {UC_ARM64_REG_X0:host,UC_ARM64_REG_X1:cmd,UC_ARM64_REG_X2:10000},
                [(cmd,4,24),(cmd+4,4,argument),(cmd+0x18,4,0xb5)])
            if issued['writes']!=[(0x10,0),(0x38,argument),(0x34,0x02002898)]:
                raise ValueError('Original one-block CMD24 encoding/address differs')
        for flags in (0x15,0x95):
            _, issued=execute('card-status-'+hex(flags),0x94c1ec,0x94c520,
                {UC_ARM64_REG_X0:host,UC_ARM64_REG_X1:cmd,UC_ARM64_REG_X2:10000},
                [(cmd,4,13),(cmd+4,4,0x10000),(cmd+0x18,4,flags)])
            if issued['writes']!=[(0x10,0),(0x38,0x10000),(0x34,0x0200008d)]:
                raise ValueError('Original CMD13 encoding/relative address differs: '+repr(issued['writes']))
        pattern=tuple(0x40506070+index for index in range(32))
        from unicorn.arm64_const import UC_ARM64_REG_X24
        _, burst=execute('pio-128-byte-write',0x94de20,0x94de54,
            {UC_ARM64_REG_X22:512,UC_ARM64_REG_X24:mmio+0x18,
             UC_ARM64_REG_X27:host+0x2000,UC_ARM64_REG_X29:stack},
            [(stack-0x60,8,mmio+0x14),(mmio+0x14,4,0)],
            memory=[(host+0x2000,struct.pack('<32I',*pattern))])
        if burst['reads']!=[0x14] or burst['writes']!=[(0x18,word) for word in pattern]:
            raise ValueError('Original TX FIFO width, count mask or word order differs')
    return {'schema': 1, 'kind': 'original-msdc-bounded-write-command-model' if include_writes else 'original-msdc-read-only-command-model',
            'original_kernel_sha256': touch_check.KERNEL_SHA256, 'models': reports,
            'physical_controller_verified': False, 'device_mutations': False,
            'card_emulated': False, 'native_card_write_commands': include_writes}
