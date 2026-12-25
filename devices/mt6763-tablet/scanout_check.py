"""Exact saved OVL0 protocol, executed only in a bounded host emulator.

No USB, native register access, firmware linking or presentation permission.
This is the display counterpart of the existing board GPU protocol oracles.
It deliberately distinguishes a source address from retirement/vblank proof.
"""
import hashlib
import struct
import sys

import port
import touch_check

OVL = 0x14008000
ENTRIES = {
    'ovl_start': (0x5a3224, 0x5a36e8),
    'ovl_stop': (0x5a36e8, 0x5a3964),
    'ovl_is_idle': (0x5a3964, 0x5a3a20),
    'ovl_layer_switch': (0x5a4214, 0x5a474c),
    'ovl_get_address': (0x5a4b0c, 0x5a4c20),
    'display_fmt_reg_to_unified_fmt': (0x5f3a24, 0x5f3ae8),
}
FORMATS = (0xa00004, 0xa00205, 0xb00606, 0xb00407, 0xc00a08,
           0xc00809, 0xc00e0a, 0xc00c0b, 0xc0000e, 0xc0000c,
           0xc00e2a, 0xc00f2b, 0xc00d2c, 0xc00c2d, 0x201012,
           0x201213, 0x201414, 0x201615, 0x10221a, 0x10201b,
           0x103020, 0x103221)


def contract(raw, symbols):
    if hashlib.sha256(raw).hexdigest() != touch_check.KERNEL_SHA256:
        raise ValueError('Exact original display kernel required')
    names = {name: at for name, _kind, at in symbols}
    if any(names.get(name) != start for name, (start, _) in ENTRIES.items()):
        raise ValueError('Original display entry layout changed')
    if (names.get('ddp_get_module_va') != 0x5f2e38
            or struct.unpack_from('<22I', raw, 0xd06528) != FORMATS):
        raise ValueError('Original display format/module binding changed')
    return names


def inspect(raw, symbols):
    names = contract(raw, symbols)
    import scanout_live_check
    live_address = scanout_live_check.inspect(raw,symbols)
    import scanout_irq_check
    interrupt_contract = scanout_irq_check.inspect(raw, symbols)
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1,
        UC_ARM64_REG_X2, UC_ARM64_REG_X3, UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)

    base = touch_check.VIRTUAL_BASE
    scratch, exit_address = 0x60000000, base + 0x3fff000
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000)
    cpu.mem_write(base, raw)
    cpu.mem_map(scratch, 65536)
    cpu.mem_map(OVL, 4096)
    active = None
    reads, writes = [], []
    finished = False

    def instruction(_cpu, address, _size, _data):
        nonlocal finished
        if address == exit_address:
            finished = True
            cpu.emu_stop()
            return
        if address == base + names['ddp_get_module_va']:
            if cpu.reg_read(UC_ARM64_REG_X0) != 0:
                raise ValueError('Display oracle requested a foreign module')
            cpu.reg_write(UC_ARM64_REG_X0, OVL)
            cpu.reg_write(UC_ARM64_REG_PC, cpu.reg_read(UC_ARM64_REG_LR))
            return
        if active is None or not base + active[0] <= address < base + active[1]:
            raise ValueError('Display oracle left its bounded function')

    def memory(_cpu, access, address, size, value, _data):
        # Original code may only write the synthetic peripheral and its own
        # bounded stack/output area. In particular it cannot rewrite code/data.
        from unicorn import UC_MEM_WRITE
        if OVL <= address < OVL + 4096:
            if size != 4 or address % 4:
                raise ValueError('Invalid display register width')
            offset = address - OVL
            if access == UC_MEM_WRITE:
                allowed = ((active == ENTRIES['ovl_layer_switch'] and offset in (0x2c, 0xc0, 0xe0, 0x100, 0x120))
                           or (active == ENTRIES['ovl_stop'] and offset in (4, 8, 12))
                           or (active == ENTRIES['ovl_start'] and offset in (4, 12, 0x24)))
                if not allowed:
                    raise ValueError('Unexpected synthetic display write')
                writes.append((offset, value))
            else:
                if offset not in (12, 0x24, 0x2c, 0x240, 0xf40, 0xf60, 0xf80, 0xfa0):
                    raise ValueError('Unexpected synthetic display read')
                reads.append(offset)
            if len(reads) > 64 or len(writes) > 8:
                raise ValueError('Display trace bound exceeded')
        elif access == UC_MEM_WRITE and not scratch <= address <= scratch + 65536 - size:
            raise ValueError('Display code wrote outside scratch')

    cpu.hook_add(UC_HOOK_CODE, instruction)
    cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, memory)

    def execute(name, arguments, registers):
        nonlocal active, finished
        active = ENTRIES[name]
        reads.clear(); writes.clear(); finished = False
        cpu.mem_write(scratch, bytes(65536))
        cpu.mem_write(OVL, bytes(4096))
        for offset, value in registers.items():
            cpu.mem_write(OVL + offset, struct.pack('<I', value))
        cpu.reg_write(UC_ARM64_REG_SP, scratch + 0xf000)
        cpu.reg_write(UC_ARM64_REG_LR, exit_address)
        for register, value in zip((UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2, UC_ARM64_REG_X3), arguments):
            cpu.reg_write(register, value)
        cpu.emu_start(base + active[0], exit_address, timeout=100_000, count=10000)
        if not finished and cpu.reg_read(UC_ARM64_REG_PC) != exit_address:
            raise ValueError('Display oracle did not return within its budget')
        return cpu.reg_read(UC_ARM64_REG_X0)

    cases = []
    # NULL CMDQ handle: actual CPU register protocol from this exact firmware.
    # Starting the inherited path only toggles EN bit 0 in OGEN; the existing
    # IRQ owner and validated DATAPATH are preserved, never reconfigured here.
    for enable in (0, 1, 0xa5a50000, 0xa5a50001):
        execute('ovl_stop', (0, 0, 0, 0), {12: enable})
        if writes != [(4, 0), (12, enable & ~1), (8, 0)] or reads != [12]:
            raise ValueError('Original OVL stop protocol differs')
        cases.append({'entry': 'ovl_stop', 'initial_enable': enable, 'writes': list(writes)})
        for datapath in (0x01000001, 0xffffffff):
            execute('ovl_start', (0, 0, 0, 0), {12: enable, 0x24: datapath})
            values = [datapath | 1]
            for mask, setting in ((8, 0), (1 << 24, 1 << 24), (1 << 26, 1 << 26), (1 << 31, 1 << 31)):
                values.append((values[-1] & ~mask) | setting)
            expected = [(12, enable | 1), (4, 0x21e0)] + [(0x24, v) for v in values]
            if writes != expected or reads != [12] + [0x24] * 5:
                raise ValueError('Original OVL start protocol differs')
            cases.append({'entry': 'ovl_start', 'initial_enable': enable,
                          'initial_datapath': datapath, 'writes': list(writes)})
    for mask in (0, 1, 2, 5, 15):
        addresses = [0x7f140000 + index * 4096000 for index in range(4)]
        execute('ovl_get_address', (0, scratch, 0, 0),
                {0x2c: mask, **{0xf40 + index * 32: value for index, value in enumerate(addresses)}})
        output = struct.unpack('<4Q', cpu.mem_read(scratch, 32))
        if output != tuple(value if mask & (1 << index) else 0 for index, value in enumerate(addresses)) or writes:
            raise ValueError('Original source-address read differs')
        cases.append({'entry': 'ovl_get_address', 'mask': mask, 'reads': list(reads)})
    for flow in (0, 1, 2, 3, 0x401, 0x402, 0xffffffff):
        result = execute('ovl_is_idle', (0, 0, 0, 0), {0x240: flow})
        if result != int(flow & 0x3ff in (1, 2)) or writes:
            raise ValueError('Original OVL idle interpretation differs')
        cases.append({'entry': 'ovl_is_idle', 'flow': flow, 'idle': bool(result)})
    for index in range(4):
        for before in (0, 0xa5a5000f):
            for enabled in (0, 1):
                execute('ovl_layer_switch', (0, index, enabled, 0), {0x2c: before})
                expected = [(0x2c, (before & ~(1 << index)) | (enabled << index)), (0xc0 + index * 32, enabled)]
                if writes != expected or reads != [0x2c]:
                    raise ValueError('Original layer switch protocol differs')
                cases.append({'entry': 'ovl_layer_switch', 'layer': index, 'before': before,
                              'enabled': bool(enabled), 'synthetic_writes': list(writes)})
    formats = []
    for value in FORMATS:
        key = ((value >> 10) & 31, (value >> 9) & 1, (value >> 8) & 1)
        # Duplicate packed formats resolve to the first original table match.
        expected = next(v for v in FORMATS if ((v >> 10) & 31, (v >> 9) & 1, (v >> 8) & 1) == key)
        result = execute('display_fmt_reg_to_unified_fmt', (*key, 0), {})
        if result != expected or reads or writes:
            raise ValueError('Original display format conversion differs')
        formats.append({'register_fields': key, 'unified_format': result, 'bytes_per_pixel': (result >> 20) & 7})
    return {'schema': 1, 'kind': 'exact-original-scanout-control-abi',
            'kernel_sha256': touch_check.KERNEL_SHA256, 'passed': True,
            'device_mutations': False, 'native_hardware_tested': False,
            'registers_synthetic': True, 'module_lookup_stubbed': True,
            'cases': cases, 'format_cases': formats, 'interrupt_contract': interrupt_contract,
            'live_address_cpu_contract': live_address,
            'vblank_verified': False, 'reader_retirement_verified': False,
            'gpu_to_display_mapping_verified': False, 'presentation_authorized': False}
