"""Bounded execution of the saved MMU IRQ/kill ABI; no device or firmware call."""
import json
import struct
import sys

import gpu_check
import port
import touch_check
from rng_check import original_kernel


def run(snapshot):
    _, raw = original_kernel(snapshot)
    symbols = touch_check.symbols(raw)
    gpu_check.inspect(raw, symbols)
    entries = {name: offset for name, _, offset in symbols}
    expected = {'kbase_mmu_irq_handler': 0x6a35e4,
        'kbase_mmu_report_fault_and_kill': 0x67b2ec,
        'kbase_mmu_disable': 0x67c218, 'kbase_mmu_hw_clear_fault': 0x6a9b8c,
        'kbasep_job_slot_soft_or_hard_stop_do_action': 0x6a4fd8,
        'kbase_exception_name': 0x67d1e8}
    if any(entries.get(k) != v for k, v in expected.items()):
        raise ValueError('Exact MMU fault routines required')
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2,
        UC_ARM64_REG_X3, UC_ARM64_REG_X4, UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)
    base = touch_check.VIRTUAL_BASE
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000)
    cpu.mem_write(base, raw)
    cpu.mem_map(0x60000000, 0x80000)
    context, owner, atom = 0x60001000, 0x60010000, 0x60050000
    as_context, exit_pc = context + 0x798, base + 0x3fff000
    windows = [(0x6a35e4, 0x6a371c), (0x67b2ec, 0x67b580),
        (0x67c218, 0x67c2d0), (0x696c64, 0x696c88), (0x6a965c, 0x6a9804),
        (0x6a9b8c, 0x6a9c24), (0x6a4fd8, 0x6a5128), (0x67d1e8, 0x67d3bc),
        (0x68bd70, 0x68bf50)]
    phase, status = 'features', 0
    events, reads, writes, deliveries, bits, access_names = [], [], [], [], [], []

    def ret(value=0):
        cpu.reg_write(UC_ARM64_REG_X0, value)
        cpu.reg_write(UC_ARM64_REG_PC, cpu.reg_read(UC_ARM64_REG_LR))

    def instruction(_cpu, address, _size, _data):
        at = address - base
        if address == exit_pc:
            cpu.emu_stop()
            return
        if at == 0x3ad6b8 and phase == 'kill':
            # Capture the original decoded access name, not a reimplementation
            # of the bit meanings (legacy WRITE=3, READ=2, EXECUTE=1).
            sp = cpu.reg_read(UC_ARM64_REG_SP)
            access, = struct.unpack('<I', cpu.mem_read(sp + 8, 4))
            pointer, = struct.unpack('<Q', cpu.mem_read(sp + 16, 8))
            name = bytes(cpu.mem_read(pointer, 32)).split(b'\0', 1)[0].decode('ascii')
            access_names.append([access, name])
            ret()
            return
        if at in (0xc56420, 0xc565fc, 0xc532e4, 0xc5355c):
            ret()
            return
        if phase == 'features' and at == 0x328d00:
            bit, destination = cpu.reg_read(UC_ARM64_REG_X0), cpu.reg_read(UC_ARM64_REG_X1)
            if bit >= 30 or destination != context + 0x19f8:
                raise ValueError('Unexpected GPU feature mutation')
            bits.append(bit)
            value, = struct.unpack('<Q', cpu.mem_read(destination, 8))
            cpu.mem_write(destination, struct.pack('<Q', value | (1 << bit)))
            ret()
            return
        if at == 0x6a290c:
            register = cpu.reg_read(UC_ARM64_REG_X1)
            reads.append(register)
            if (phase == 'irq' and register != 0x200c
                    or phase == 'kill' and register != 0x2428
                    or phase not in ('irq', 'kill')):
                raise ValueError('Unreviewed MMU source read')
            ret(status if phase == 'irq' else 0)
            return
        if at == 0x6a280c:
            write = [cpu.reg_read(UC_ARM64_REG_X1), cpu.reg_read(UC_ARM64_REG_X2) & 0xffffffff]
            writes.append(write)
            events.append(['write', *write])
            ret()
            return
        if phase == 'irq' and at == 0x6a93d4:
            if cpu.reg_read(UC_ARM64_REG_X0) != context:
                raise ValueError('MMU IRQ owner changed')
            deliveries.append(cpu.reg_read(UC_ARM64_REG_X1))
            ret()
            return
        if phase == 'kill' and at in (0x6a5128, 0x6a9804, 0x6a9c24):
            if at == 0x6a5128:
                if cpu.reg_read(UC_ARM64_REG_X0) != owner:
                    raise ValueError('MMU kill owner changed')
                events.append(['kill-jobs'])
            elif at == 0x6a9804:
                args = [cpu.reg_read(r) for r in (UC_ARM64_REG_X0, UC_ARM64_REG_X1,
                    UC_ARM64_REG_X2, UC_ARM64_REG_X3, UC_ARM64_REG_X4)]
                if args != [context, as_context, 0, 0xffffffff, 5]:
                    raise ValueError('MMU drain operation changed')
                events.append(['flush-memory'])
            else:
                if cpu.reg_read(UC_ARM64_REG_X2) != 3:
                    raise ValueError('Unexpected fault source reenable')
                events.append(['reenable-page-fault'])
            ret()
            return
        if not any(lo <= at < hi for lo, hi in windows):
            raise ValueError(f'MMU oracle escaped reviewed code: {at:x}')

    cpu.hook_add(UC_HOOK_CODE, instruction)

    def call(offset, *args):
        for reg, value in zip((UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2,
                              UC_ARM64_REG_X3, UC_ARM64_REG_X4), args):
            cpu.reg_write(reg, value)
        cpu.reg_write(UC_ARM64_REG_SP, 0x6007f000)
        cpu.reg_write(UC_ARM64_REG_LR, exit_pc)
        cpu.emu_start(base + offset, exit_pc, count=30000, timeout=1_000_000)
        if cpu.reg_read(UC_ARM64_REG_PC) != exit_pc:
            raise ValueError('MMU oracle exceeded its bound')
        return cpu.reg_read(UC_ARM64_REG_X0)

    cpu.mem_write(context + 0x18ac, struct.pack('<I', 0x60a00002))
    call(0x68bd70, context)
    if 0 not in bits or len(bits) != 22:
        raise ValueError('Measured chain disambiguation feature changed')
    phase = 'irq'
    irq_cases = []
    for powered in (False, True):
        for status in (0, 1, 0x10000, 0x10001):
            cpu.mem_write(context + 0x1f0, bytes([powered]))
            reads.clear(); deliveries.clear()
            handled = call(0x6a35e4, 291, context)
            if (reads != ([0x200c] if powered else [])
                    or deliveries != ([status] if powered and status else [])
                    or handled != int(powered and status != 0)
                    or cpu.mem_read(context + 0x1d30, 4) != bytes(4)):
                raise ValueError('MMU IRQ dispatch ABI changed')
            irq_cases.append({'powered':powered, 'status':status, 'handled':handled})
    phase = 'stop'
    commands = []
    for chain, command in ((False, 5), (True, 7)):
        cpu.mem_write(atom + 0x154, struct.pack('<I', 8 if chain else 0))
        writes.clear()
        call(0x6a4fd8, context, 0, 3, 0, atom)
        if writes != [[0x1820, command]]:
            raise ValueError('Chain-specific HARD_STOP differs')
        commands.append({'chain':chain, 'writes':list(writes)})
    phase = 'kill'
    cpu.mem_write(owner + 8, struct.pack('<Q', context))
    cpu.mem_write(context + 0x790, struct.pack('<Q', base + 0xd0d060))
    issue_bits = (35,49,67,84,85,86,87,88,89,90,91,92,95)
    issues = sum(1 << bit for bit in issue_bits)
    cpu.mem_write(context + 0x19e8, issues.to_bytes(16, 'little'))
    cpu.mem_write(as_context + 0x70, struct.pack('<QQQ', 0x48011007, 0x8d884d4f48, 0))
    cpu.mem_write(as_context + 0x60, struct.pack('<Q', 0x101000))
    expected_flow = [['kill-jobs'], ['flush-memory'], ['write',0x2400,0],
        ['write',0x2404,0], ['write',0x2408,0x884d4f48], ['write',0x240c,0x8d],
        ['write',0x2418,1], ['write',0x2004,1], ['reenable-page-fault']]
    for access, name in ((0,'UNKNOWN'), (1,'EXECUTE'), (2,'READ'), (3,'WRITE')):
        # Include the observed JS0 source ID rather than zero-only fixtures.
        cpu.mem_write(as_context + 0x58, struct.pack('<I', 0x7c0000c3 | (access << 8)))
        events.clear(); writes.clear()
        call(0x67b2ec, owner, as_context, base + 0xf57000)
        if events != expected_flow or access_names[-1:] != [[access,name]]:
            raise ValueError(f'MMU access/retirement ABI differs: {events}, {access_names}')
    phase = 'names'
    names = {}
    for code, expected_name in ((4, 'TERMINATED'), (0x43, 'JOB_WRITE_FAULT'),
                               (0xc3, 'TRANSLATION_FAULT'), (0xc8, 'PERMISSION_FAULT')):
        address = call(0x67d1e8, context, code)
        name = bytes(cpu.mem_read(address, 64)).split(b'\0', 1)[0].decode('ascii')
        if name != expected_name:
            raise ValueError('Exact exception ABI changed')
        names[f'{code:02x}'] = name
    return {'schema':1, 'kind':'original-gpu-fault-abi', 'passed':True,
        'kernel_sha256':gpu_check.KERNEL_SHA256, 'irq_cases':irq_cases,
        'hard_stop':commands, 'retirement_order':events, 'exception_names':names,
        'access_types':access_names,
        'feature_bits':bits, 'issue_bits':list(issue_bits),
        'kernel_services_stubbed':True, 'registers_synthetic':True,
        'device_mutations':False, 'native_hardware_tested':False, 'accelerated_ready':False}


if __name__ == '__main__':
    import argparse
    from pathlib import Path
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--snapshot', type=Path, required=True)
    print(json.dumps(run(parser.parse_args().snapshot), indent=2))
