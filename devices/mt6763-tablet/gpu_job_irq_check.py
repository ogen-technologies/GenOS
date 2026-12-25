"""Execute the saved GPU JOB IRQ entry/mask ABI on synthetic registers only."""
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
    if any(entries.get(name) != offset for name, offset in {
        'kbase_job_irq_handler': 0x6a351c,
        'kbase_pm_enable_interrupts': 0x6ab0bc,
        'kbase_pm_disable_interrupts_nolock': 0x6ab168,
    }.items()):
        raise ValueError('Exact JOB interrupt routines required')
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2,
        UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)
    base = touch_check.VIRTUAL_BASE
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000)
    cpu.mem_write(base, raw)
    cpu.mem_map(0x60000000, 0x10000)
    context, exit_pc = 0x60001000, base + 0x3fff000
    reads, writes, deliveries = [], [], []
    mode, status = 'irq', 0
    windows = [(0x6a351c, 0x6a35e4), (0x6ab0bc, 0x6ab1e4)]

    def ret(value=0):
        cpu.reg_write(UC_ARM64_REG_X0, value)
        cpu.reg_write(UC_ARM64_REG_PC, cpu.reg_read(UC_ARM64_REG_LR))

    def instruction(_cpu, address, _size, _data):
        at = address - base
        if address == exit_pc:
            cpu.emu_stop()
            return
        if at in (0xc56420, 0xc565fc):
            ret()
            return
        if mode == 'irq' and at == 0x6a290c:
            register = cpu.reg_read(UC_ARM64_REG_X1)
            if register != 0x100c:
                raise ValueError('JOB handler read another peripheral source')
            reads.append(register)
            ret(status)
            return
        if mode == 'irq' and at == 0x6a4ba4:
            if cpu.reg_read(UC_ARM64_REG_X0) != context:
                raise ValueError('JOB handler changed its owner')
            deliveries.append(cpu.reg_read(UC_ARM64_REG_X1))
            ret()
            return
        if mode != 'irq' and at == 0x6a280c:
            writes.append([cpu.reg_read(UC_ARM64_REG_X1), cpu.reg_read(UC_ARM64_REG_X2) & 0xffffffff])
            ret()
            return
        if not any(low <= at < high for low, high in windows):
            raise ValueError(f'JOB IRQ oracle escaped reviewed code: {at:x}')

    cpu.hook_add(UC_HOOK_CODE, instruction)

    def call(offset):
        cpu.reg_write(UC_ARM64_REG_X0, 292 if mode == 'irq' else context)
        cpu.reg_write(UC_ARM64_REG_X1, context)
        cpu.reg_write(UC_ARM64_REG_SP, 0x6000f000)
        cpu.reg_write(UC_ARM64_REG_LR, exit_pc)
        cpu.emu_start(base + offset, exit_pc, count=20000, timeout=1_000_000)
        if cpu.reg_read(UC_ARM64_REG_PC) != exit_pc:
            raise ValueError('JOB interrupt routine exceeded its bound')
        return cpu.reg_read(UC_ARM64_REG_X0)

    cases = []
    for active in (False, True):
        for status in (0, 1, 0x10000, 0x10001, 2, 0x20000, 0x20002):
            cpu.mem_write(context + 0x1f0, bytes([active]))
            reads.clear()
            deliveries.clear()
            result = call(0x6a351c)
            if (reads != ([0x100c] if active else [])
                    or deliveries != ([status] if active and status else [])
                    or result != int(active and status != 0)):
                raise ValueError('Original JOB IRQ status/delivery changed')
            cases.append({'powered': active, 'status': status, 'handled': result})
    commands = {}
    for mode, offset, expected in (
        ('enable', 0x6ab0bc, [[0x24,0x10581],[0x28,0x10581],[0x1004,0xffffffff],
                            [0x1008,0xffffffff],[0x2004,0xffffffff],[0x2008,0xffffffff]]),
        ('disable', 0x6ab168, [[0x28,0],[0x24,0x10581],[0x1008,0],
                             [0x1004,0xffffffff],[0x2008,0],[0x2004,0xffffffff]]),
    ):
        writes.clear()
        call(offset)
        if writes != expected:
            raise ValueError('Original GPU interrupt mask/clear ABI changed')
        commands[mode] = list(writes)
    return {'schema':1, 'kind':'original-gpu-job-irq-abi', 'passed':True,
        'kernel_sha256':gpu_check.KERNEL_SHA256, 'cases':cases, 'commands':commands,
        'native_job_mask':0x10001, 'native_intid':292, 'native_ack':1,
        'vertex_job_mask':0x20002,'vertex_ack':2,
        'handler_services_emulated':False, 'registers_synthetic':True,
        'device_mutations':False, 'native_hardware_tested':False, 'accelerated_ready':False}


if __name__ == '__main__':
    import argparse
    from pathlib import Path
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--snapshot', type=Path, required=True)
    print(json.dumps(run(parser.parse_args().snapshot), indent=2))
