"""Exact saved GPU format/configuration/L2 ABI on synthetic registers. No USB."""
import json
import struct
import sys
from pathlib import Path

import port
import gpu_check
import touch_check
from rng_check import original_kernel


def run(snapshot):
    _, raw = original_kernel(snapshot)
    gpu_check.inspect(raw, touch_check.symbols(raw))
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2,
        UC_ARM64_REG_X3, UC_ARM64_REG_X19, UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)
    base = touch_check.VIRTUAL_BASE
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000); cpu.mem_write(base, raw)
    cpu.mem_map(0x60000000, 0x20000)
    context, table, setup, exit_pc = 0x60001000, 0x60006000, 0x60007000, base + 0x3fff000
    phase = 'features'; bits = []; reads = []; writes = []; busy = 0; timeout_seen = False
    windows = [(0x68bd70, 0x68bf50), (0x675e74, 0x675e90),
        (0x696bcc, 0x696c88), (0x696d6c, 0x696e3c), (0x6a965c, 0x6a9804),
        (0x6ac1a4, 0x6ac284), (0x6abc38, 0x6abcec)]

    def ret(value=0):
        cpu.reg_write(UC_ARM64_REG_X0, value)
        cpu.reg_write(UC_ARM64_REG_PC, cpu.reg_read(UC_ARM64_REG_LR))

    def instruction(_cpu, address, _size, _data):
        nonlocal timeout_seen
        at = address - base
        if address == exit_pc or phase == 'selection' and at == 0x675e90 or phase == 'flush' and at == 0x6abcb4:
            cpu.emu_stop(); return
        if at == 0x328d00 and phase == 'features':
            bit = cpu.reg_read(UC_ARM64_REG_X0); destination = cpu.reg_read(UC_ARM64_REG_X1)
            if bit >= 30 or destination != context + 0x19f8:raise ValueError('Unexpected feature-bit mutation')
            bits.append(bit)
            value, = struct.unpack('<Q', cpu.mem_read(destination, 8))
            cpu.mem_write(destination, struct.pack('<Q', value | (1 << bit)))
            ret(); return
        if at == 0x6a290c:
            offset = cpu.reg_read(UC_ARM64_REG_X1); reads.append(offset)
            if phase in ('configure', 'disable'):
                if offset != 0x2428:raise ValueError('Unexpected MMU status register')
                ret(int(len(reads) <= busy)); return
            if phase == 'l2' and offset in (0x160, 0x164):ret(0); return
            if phase == 'flush' and offset == 0x20:
                ret(0x20000 if len(reads) > busy else 0); return
            raise ValueError('Unexpected original GPU read')
        if at == 0x6a280c:
            offset = cpu.reg_read(UC_ARM64_REG_X1); value = cpu.reg_read(UC_ARM64_REG_X2) & 0xffffffff
            if phase not in ('configure', 'disable', 'l2', 'flush'):raise ValueError('Unexpected original GPU write')
            writes.append([offset, value]); ret(); return
        if at == 0x3ad6b8 and phase in ('configure', 'disable'):
            timeout_seen = True; ret(); return
        if not any(lo <= at < hi for lo, hi in windows):
            raise ValueError(f'MMU oracle escaped exact instruction windows: {at:x}')

    cpu.hook_add(UC_HOOK_CODE, instruction)

    def call(at, *args):
        for reg, value in zip((UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2, UC_ARM64_REG_X3), args):
            cpu.reg_write(reg, value)
        cpu.reg_write(UC_ARM64_REG_SP, 0x6001f000); cpu.reg_write(UC_ARM64_REG_LR, exit_pc)
        cpu.emu_start(base + at, exit_pc, count=2_000_000, timeout=5_000_000)
        if cpu.reg_read(UC_ARM64_REG_PC) not in (exit_pc, base + 0x675e90, base + 0x6abcb4):
            raise ValueError('Original GPU oracle did not terminate within its bound')

    cpu.mem_write(context + 0x18ac, struct.pack('<I', 0x60a00002))
    call(0x68bd70, context)
    if 26 in bits or len(bits) != 22:raise ValueError('Observed GPU legacy MMU feature selection differs')
    phase = 'selection'; cpu.reg_write(UC_ARM64_REG_X19, context)
    call(0x675e74)
    mode, = struct.unpack('<Q', cpu.mem_read(context + 0x790, 8))
    if mode != base + 0xd0d060:raise ValueError('Exact GPU MMU format selection differs')
    getter, disable = struct.unpack('<QQ', cpu.mem_read(mode + 8, 16))
    if (getter-base, disable-base) != (0x696c3c, 0x696c64):raise ValueError('MMU callbacks differ')
    phase = 'setup'; root = 0x48001000
    cpu.mem_write(table + 0x30, struct.pack('<Q', root))
    call(getter-base, table, setup)
    values = struct.unpack('<QQQ', cpu.mem_read(setup, 24))
    if values != (root | 7, 0x8d884d4f48, 0):raise ValueError('Legacy table configuration differs')
    # The alternative constructor is deliberately distinguished, not selected
    # merely because the CPU is AArch64 or the GPU is marketed as Bifrost.
    call(0x696de8, table, setup)
    alternate = struct.unpack('<QQQ', cpu.mem_read(setup, 24))
    if alternate != (root, 0x4c8d888d8f88, 6):raise ValueError('Alternate MMU ABI differs')
    call(0x696d6c, setup)
    invalid, = struct.unpack('<Q', cpu.mem_read(setup, 8))
    if invalid != 2:raise ValueError('Legacy invalid descriptor differs')
    as_context = context + 0x798
    cases = []
    for busy in (0, 3, 100_000):
        phase = 'configure'; reads.clear(); writes.clear(); timeout_seen = False
        cpu.mem_write(as_context, struct.pack('<I', 0))
        cpu.mem_write(as_context + 0x70, struct.pack('<QQQ', *values))
        call(0x6a965c, context, as_context)
        expected = [[0x2400, root | 7], [0x2404, 0], [0x2408, 0x884d4f48], [0x240c, 0x8d]]
        if busy < 100_000:expected.append([0x2418, 1])
        if writes != expected or timeout_seen != (busy == 100_000):
            raise ValueError('Original MMU update sequence/timeout differs')
        cases.append({'busy_reads': busy, 'reads': len(reads), 'writes': list(writes), 'timeout': timeout_seen})
    phase = 'disable'; busy = 0; reads.clear(); writes.clear(); timeout_seen = False
    call(disable-base, context, 0)
    if writes != [[0x2400, 0], [0x2404, 0], [0x2408, 0x884d4f48], [0x240c, 0x8d], [0x2418, 1]]:
        raise ValueError('Original address-space revocation differs')
    disabled = list(writes)
    phase = 'l2'; cases_l2 = []
    for command, register in ((0x80, 0x1a0), (0xc0, 0x1e0)):
        reads.clear(); writes.clear()
        call(0x6ac1a4, context, 0x120, 1, command)
        if reads != [0x160, 0x164] or writes != [[register, 1]]:
            raise ValueError('Original L2 mask command differs')
        cases_l2.append({'command': command, 'reads': list(reads), 'writes': list(writes)})
    # Execute only the cache-clean command/poll prefix, stopping BEFORE the
    # original secure-world/coherency call. OGEN does not call that firmware ABI.
    phase = 'flush'; flush_cases = []
    cpu.mem_write(context + 0x1d48, b'\x01')
    cpu.mem_write(context + 0x1d50, struct.pack('<I', 1))
    for busy in (0, 3, 100_000):
        reads.clear(); writes.clear()
        call(0x6abc38, context)
        if writes != [[0x30, 8]] or reads != [0x20] * min(busy + 1, 100_000):
            raise ValueError('Original cache-clean command/poll prefix differs')
        flush_cases.append({'busy_reads': busy, 'reads': len(reads), 'writes': list(writes),
                            'completion_supplied': busy < 100_000})
    return {'schema': 1, 'kind': 'exact-original-gpu-memory-abi', 'passed': True,
        'kernel_sha256': gpu_check.KERNEL_SHA256, 'device_mutations': False,
        'native_hardware_tested': False, 'registers_synthetic': True, 'format': 'mali-legacy-4k',
        'feature_bits': bits, 'atomic_feature_set_stubbed': True, 'table_root': root,
        'memattr': values[1], 'transtab_flags': 7, 'unmapped_transtab': 0, 'invalid_descriptor': invalid,
        'alternate_aarch64_setup': list(alternate), 'aarch64_selected': False,
        'configure_cases': cases, 'disable_writes': disabled, 'l2_cases': cases_l2,
        'cache_clean_prefix_cases': flush_cases, 'secure_coherency_call_executed': False,
        'native_strategy': 'empty AS0 only; no job submission or leaf descriptor',
        'cpu_gpu_visibility_verified': False, 'dma_verified': False}


if __name__ == '__main__':
    import argparse
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--snapshot', required=True, type=Path)
    print(json.dumps(run(p.parse_args().snapshot), indent=2))
