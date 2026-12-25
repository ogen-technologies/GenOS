"""Exact saved OVL IRQ acknowledgement, in bounded synthetic host memory.

The original module lookup, logging and software callbacks are replaced by
explicit model stubs. This neither installs an IRQ handler nor qualifies frame
retirement, scanout mapping, polarity or timing on the tablet.
"""
import hashlib
import struct
import sys

import port
import touch_check

ENTRY, END = 0x5f1028, 0x5f23d0
OVL = 0x14008000
STUBS = {
    0x5f2e98: 'ddp_get_module_irq',
    0x5f31a8: 'disp_irq_to_module',
    0x5a305c: 'ovl_to_index',
    0x5a2f1c: 'ovl_base_addr',
    0x5de0f8: 'ddp_debug_irq_log_level',
    0x5f26f4: 'ddp_get_module_name',
    0x5f6c2c: 'dprec_logger_pr',
    0x5f5d80: 'ddp_mmp_get_events',
    0x431c30: 'mmprofile_log_ex',
    0x885b0: '__wake_up',
}


def contract(raw, symbols):
    if hashlib.sha256(raw).hexdigest() != touch_check.KERNEL_SHA256:
        raise ValueError('Exact original display IRQ kernel required')
    names = {at: name for name, _kind, at in symbols}
    if names.get(ENTRY) != 'disp_irq_handler' or any(names.get(at) != name for at, name in STUBS.items()):
        raise ValueError('Original display interrupt layout changed')
    return names


def inspect(raw, symbols):
    contract(raw, symbols)
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import (Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE,
                         UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_WRITE)
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1,
                                    UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)
    base, scratch = touch_check.VIRTUAL_BASE, 0x60000000
    exit_pc = base + 0x3fff000
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000)
    cpu.mem_map(scratch, 65536)
    cpu.mem_map(OVL, 4096)
    reads, writes, calls = [], [], []
    # Linux virtual IRQ numbers are synthetic here, not a native GIC mapping.
    synthetic_irq = 246

    def ret(value=0):
        cpu.reg_write(UC_ARM64_REG_X0, value)
        cpu.reg_write(UC_ARM64_REG_PC, cpu.reg_read(UC_ARM64_REG_LR))

    def instruction(_cpu, address, _size, _data):
        at = address - base
        if address == exit_pc:
            cpu.emu_stop()
            return
        if ENTRY <= at < END:
            return
        name, argument = STUBS.get(at), cpu.reg_read(UC_ARM64_REG_X0)
        calls.append((name, argument))
        if len(calls) > 100:
            raise ValueError('Original display interrupt call budget exceeded')
        if name == 'ddp_get_module_irq':
            if argument not in (0, 32, 33):
                raise ValueError('Unexpected display module lookup')
            ret(synthetic_irq if argument == 0 else 1000 + argument)
        elif name == 'disp_irq_to_module':
            if argument != synthetic_irq:
                raise ValueError('Unexpected display IRQ selection')
            ret(0)
        elif name in ('ovl_to_index', 'ovl_base_addr', 'ddp_get_module_name'):
            if argument != 0:
                raise ValueError('Foreign display module selected')
            ret({'ovl_to_index': 0, 'ovl_base_addr': OVL,
                 'ddp_get_module_name': scratch + 0x2000}[name])
        elif name == 'ddp_debug_irq_log_level':
            ret(0)
        elif name == 'ddp_mmp_get_events':
            ret(scratch + 0x3000)
        elif name in ('dprec_logger_pr', 'mmprofile_log_ex', '__wake_up'):
            ret(0)
        else:
            raise ValueError('Display interrupt escaped its reviewed code window')

    def memory(_cpu, access, address, size, value, _data):
        if OVL <= address < OVL + 4096:
            if address != OVL + 8 or size != 4:
                raise ValueError('Unexpected original display IRQ register')
            if access == UC_MEM_WRITE:
                writes.append((8, value))
            else:
                reads.append(8)
        elif access == UC_MEM_WRITE:
            # Exact stock BSS underflow counter and software dump mask only.
            bss = (0xffffff8009a70108, 0xffffff8009a70114)
            if not scratch <= address <= scratch + 65536 - size and not (address in bss and size == 4):
                raise ValueError('Original display IRQ wrote outside its bounded model')
        if len(reads) > 8 or len(writes) > 8:
            raise ValueError('Display IRQ register budget exceeded')

    cpu.hook_add(UC_HOOK_CODE, instruction)
    cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, memory)
    cases = []
    for status in (0, 1, 2, 3, 4, 8, 0x1e0, 0x2000, 0x21ff, 0xffffffff):
        cpu.mem_write(base, raw)
        cpu.mem_write(scratch, bytes(65536))
        cpu.mem_write(scratch + 0x2000, b'ovl0\0')
        cpu.mem_write(OVL, bytes(4096))
        cpu.mem_write(OVL + 8, struct.pack('<I', status))
        reads.clear(); writes.clear(); calls.clear()
        cpu.reg_write(UC_ARM64_REG_X0, synthetic_irq)
        cpu.reg_write(UC_ARM64_REG_X1, 0)
        cpu.reg_write(UC_ARM64_REG_SP, scratch + 0xf000)
        cpu.reg_write(UC_ARM64_REG_LR, exit_pc)
        cpu.emu_start(base + ENTRY, exit_pc, timeout=200000, count=20000)
        if (cpu.reg_read(UC_ARM64_REG_PC) != exit_pc or cpu.reg_read(UC_ARM64_REG_X0) != 1
                or reads != [8] or writes != [(8, (~status) & 0xffffffff)]):
            raise ValueError('Original display IRQ acknowledgement differs')
        cases.append({'injected_status': status, 'reads': list(reads),
                      'synthetic_writes': list(writes), 'stub_calls': list(calls)})
    return {'schema': 1, 'kind': 'exact-original-ovl-irq-acknowledgement',
            'kernel_sha256': touch_check.KERNEL_SHA256, 'passed': True,
            'device_mutations': False, 'registers_synthetic': True,
            'native_hardware_tested': False, 'module_lookup_stubbed': True,
            'logging_and_software_callbacks_stubbed': True, 'cases': cases,
            'vblank_verified': False, 'reader_retirement_verified': False,
            'presentation_authorized': False}
