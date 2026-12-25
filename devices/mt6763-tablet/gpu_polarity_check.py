"""Execute the saved GIC polarity binding on synthetic registers; no USB."""
import json
import struct
import sys
from pathlib import Path

import gpu_check
import port
import touch_check
from rng_check import original_kernel
from device_support.discovery import dtb


def run(snapshot):
    _, raw = original_kernel(snapshot)
    gpu_check.inspect(raw, touch_check.symbols(raw))
    tree = dtb.parse((snapshot / 'runtime.dtb').read_bytes())
    node = tree.nodes['/interrupt-controller@40001000']
    expected = [(0x0c000000, 0x40000), (0x0c100000, 0x200000),
                (0x0c530620, 0x1000), (0x0c530690, 0x1000)]
    regions = list(struct.iter_unpack('>QQ', node['reg']))
    if (regions != expected or node['mediatek,reg_len_pol0'] != struct.pack('>I', 8)
            or node['compatible'] != b'arm,gic-v3\0'):
        raise ValueError('Exact two-bank GIC polarity binding required')
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2,
        UC_ARM64_REG_X3, UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)
    base = touch_check.VIRTUAL_BASE
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000); cpu.mem_write(base, raw)
    cpu.mem_map(0x60000000, 65536)
    cpu.mem_map(0x0c530000, 0x2000)
    context, exit_pc = 0x60001000, base + 0x3fff000
    phase = 'init'; mapped = []; configured = []; reads = []; writes = []

    def ret(value=0):
        cpu.reg_write(UC_ARM64_REG_X0, value)
        cpu.reg_write(UC_ARM64_REG_PC, cpu.reg_read(UC_ARM64_REG_LR))

    def string(address):
        return bytes(cpu.mem_read(address, 80)).split(b'\0')[0]

    def instruction(_cpu, address, _size, _data):
        at = address - base
        if address == exit_pc:
            cpu.emu_stop(); return
        if phase == 'init':
            if at == 0x986f2c:
                if string(cpu.reg_read(UC_ARM64_REG_X2)) != b'arm,gic-v3':
                    raise ValueError('Unexpected original GIC compatible lookup')
                ret(context); return
            if at == 0x98bcbc:
                index = cpu.reg_read(UC_ARM64_REG_X1)
                if index != len(mapped) or index >= 4:raise ValueError('Original GIC map order changed')
                mapped.append(index); ret(regions[index][0]); return
            if at == 0x987820:
                if (string(cpu.reg_read(UC_ARM64_REG_X1)) != b'mediatek,reg_len_pol0'
                        or cpu.reg_read(UC_ARM64_REG_X3) != 1):
                    raise ValueError('Original polarity bank length binding changed')
                cpu.mem_write(cpu.reg_read(UC_ARM64_REG_X2), struct.pack('<I', 8))
                ret(); return
            if at == 0x9a2c4:ret(); return  # public diagnostic printk
            if at == 0x10deee0:cpu.emu_stop(); return  # only the binding prefix
        elif at == 0x3619b0:
            configured.append([cpu.reg_read(UC_ARM64_REG_X0), cpu.reg_read(UC_ARM64_REG_X1)])
            ret(); return  # generic GIC configuration qualified separately
        windows = [(0x10dedf8, 0x10deee0)] if phase == 'init' else [
            (0x3623d8, 0x36248c), (0x430904, 0x43099c)]
        if not any(lo <= at < hi for lo, hi in windows):
            raise ValueError(f'Polarity oracle escaped exact instruction windows: {at:x}')

    def memory(_cpu, access, address, size, value, _data):
        if not 0x0c530000 <= address < 0x0c532000:return
        if size != 4:raise ValueError('Unexpected polarity access width')
        if access == UC_MEM_WRITE:writes.append([address, value])
        else:reads.append(address)

    cpu.hook_add(UC_HOOK_CODE, instruction)
    cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, memory)

    def call(at, argument=0):
        cpu.reg_write(UC_ARM64_REG_X0, context); cpu.reg_write(UC_ARM64_REG_X1, argument)
        cpu.reg_write(UC_ARM64_REG_SP, 0x6000f000); cpu.reg_write(UC_ARM64_REG_LR, exit_pc)
        cpu.emu_start(base + at, exit_pc, count=2000, timeout=1_000_000)

    call(0x10dedf8)
    if mapped != [0, 1, 2, 3] or cpu.reg_read(UC_ARM64_REG_PC) != base + 0x10deee0:
        raise ValueError('Original GIC polarity init prefix did not complete')
    phase = 'set-type'; cases = []
    for intid in (32, 246, 287, 288, 290, 291, 292, 671):
        bank_word = (intid - 32) // 32
        address = regions[2][0] + bank_word * 4 if bank_word < 8 else regions[3][0] + (bank_word - 8) * 4
        bit = 1 << (intid % 32)
        for flags in (1, 2, 4, 8):
            for initial in (0, 0xa5a5a5a5, 0xffffffff):
                cpu.mem_write(context + 8, struct.pack('<Q', intid))
                cpu.mem_write(address, struct.pack('<I', initial))
                reads.clear(); writes.clear(); configured.clear()
                call(0x3623d8, flags)
                value = initial | bit if flags in (2, 8) else initial & ~bit
                if (cpu.reg_read(UC_ARM64_REG_PC) != exit_pc or reads != [address]
                        or writes != [[address, value]] or configured != [[intid, flags]]):
                    raise ValueError('Original polarity RMW differs from the native contract')
                cases.append({'intid': intid, 'flags': flags, 'initial': initial, 'address': address, 'value': value})
    return {'schema': 1, 'kind': 'exact-original-gic-polarity', 'passed': True,
        'kernel_sha256': gpu_check.KERNEL_SHA256, 'device_mutations': False,
        'native_hardware_tested': False, 'registers_synthetic': True,
        'generic_gic_configure_stubbed': True, 'regions': regions, 'first_bank_words': 8,
        'native_intid': 290, 'native_address': 0x0c530690, 'native_bit': 4,
        'native_flags': 8, 'native_active_low_sets_bit': True, 'cases': cases}


if __name__ == '__main__':
    import argparse
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--snapshot', required=True, type=Path)
    print(json.dumps(run(p.parse_args().snapshot), indent=2))
