"""Exact saved display-path ABI, executed in bounded synthetic host memory.

The firmware is an offline oracle only; no firmware instruction is linked into
OGEN. Clock, locks and logging are explicit stubs, never hardware qualification.
"""
import hashlib
import struct
import sys

import port
import touch_check

ENTRIES = {'m4u_config_port': (0x43d214, 0x43d798),
           'ddp_mutex_enable': (0x5dc1dc, 0x5dc39c),
           'ddp_dump_reg': (0x5dfa00, 0x5e4048),
           'rdma_dump_reg': (0x5b0c00, 0x5b34b0),
           'DSI_DumpRegisters': (0x5be454, 0x5bf250)}
MODULES = {7: 0x1400b000, 8: 0x1400c000, 32: 0x14014000, 38: 0x14016000,
           42: 0x14100000}  # Synthetic PHY dump page only; never mapped natively.
PORT_TABLE = 0xffffff800974c608
LARB_TABLE = 0xffffff8009a28a40
LARB = 0x14017000


def inspect(raw, symbols):
    if hashlib.sha256(raw).hexdigest() != touch_check.KERNEL_SHA256:
        raise ValueError('Exact original display path kernel required')
    names = {at: name for name, _, at in symbols}
    if any(names.get(start) != name for name, (start, _) in ENTRIES.items()):
        raise ValueError('Display path entry layout differs')
    base = touch_check.VIRTUAL_BASE
    for index, label in ((0, b'DISP_OVL0'), (3, b'DISP_RDMA0')):
        pointer, fields = struct.unpack_from('<QI', raw, PORT_TABLE-base+index*48)
        if (raw[pointer-base:pointer-base+len(label)+1] != label+b'\0'
                or fields & 255 or (fields >> 8) & 255 != index):
            raise ValueError('Exact OVL/RDMA LARB0 port binding required')
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import (Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE,
                         UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_WRITE)
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1,
                                    UC_ARM64_REG_X2, UC_ARM64_REG_X3,
                                    UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000)
    scratch, exit_pc = 0x60000000, base+0x3fff000
    cpu.mem_map(scratch, 65536)
    blocks = sorted(set(MODULES.values()) | {LARB})
    for block in blocks:
        cpu.mem_map(block, 4096)
    active, reads, writes, calls = None, [], [], []
    zero_stubs = {'mmprofile_log_ex', 'smi_bus_enable', 'smi_bus_disable',
                  'm4u_invalid_prog_dist_by_id', 'm4u_config_prog_dist',
                  '_raw_spin_lock', '_raw_spin_unlock', 'printk',
                  'dprec_logger_pr', 'ddp_debug_analysis_to_buffer', '__dynamic_pr_debug',
                  'ddp_debug_dbg_log_level'}

    def ret(value):
        cpu.reg_write(UC_ARM64_REG_X0, value)
        cpu.reg_write(UC_ARM64_REG_PC, cpu.reg_read(UC_ARM64_REG_LR))

    def instruction(_cpu, address, _size, _data):
        at = address-base
        if address == exit_pc:
            cpu.emu_stop()
            return
        if active[0] <= at < active[1]:
            return
        name, argument = names.get(at), cpu.reg_read(UC_ARM64_REG_X0)
        calls.append((name, argument))
        if len(calls) > 1024:
            raise ValueError('Display path call bound exceeded')
        if name == 'ddp_get_module_va':
            if argument not in MODULES:
                raise ValueError(f'Unexpected display module in oracle: {argument}, entry {active[0]:x}')
            ret(MODULES[argument])
        elif name == 'sched_clock':
            ret(1)
        elif name in zero_stubs:
            ret(0)
        else:
            raise ValueError(f'Display path escaped its reviewed window: {name} at {at:x}')

    def memory(_cpu, access, address, size, value, _data):
        block = next((b for b in blocks if b <= address < b+4096), None)
        if block is not None:
            if (size != 4 or address % 4) and not (block == MODULES[32] and address-block == 0x14 and size == 1):
                raise ValueError('Unexpected display access width')
            if access == UC_MEM_WRITE:
                allowed = (active == ENTRIES['m4u_config_port'] and address in (LARB+0x380, LARB+0x38c)
                           or active == ENTRIES['ddp_mutex_enable'] and address in
                           {MODULES[38]+8, *(MODULES[38]+0x20+32*i for i in range(4))})
                if not allowed or size != 4:
                    raise ValueError('Unexpected synthetic display write')
                writes.append((address, value))
            else:
                reads.append((address, size))
            if len(reads) > 1024 or len(writes) > 4:
                raise ValueError('Display path access bound exceeded')
        elif access == UC_MEM_WRITE and not scratch <= address <= scratch+65536-size:
            raise ValueError('Display oracle wrote outside scratch')

    cpu.hook_add(UC_HOOK_CODE, instruction)
    cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, memory)

    def execute(name, arg0, arg1=0, initial=0, virtual=0):
        nonlocal active
        active = ENTRIES[name]
        cpu.mem_write(base, raw)
        cpu.mem_write(scratch, bytes(65536))
        for block in blocks:
            cpu.mem_write(block, bytes(4096))
        cpu.mem_write(LARB_TABLE, struct.pack('<Q', LARB))
        cpu.mem_write(0xffffff8009a6d1b8, struct.pack('<Q', MODULES[32]))
        if name == 'm4u_config_port':
            cpu.mem_write(scratch, struct.pack('<6I', arg0, virtual, 0, 3, 1, 0))
            cpu.mem_write(LARB+0x380+4*arg0, struct.pack('<I', initial))
            arg0 = scratch
        elif name == 'ddp_mutex_enable':
            cpu.mem_write(MODULES[38]+8, struct.pack('<I', initial))
            cpu.mem_write(MODULES[38]+0x20+32*arg0, struct.pack('<I', virtual))
        cpu.reg_write(UC_ARM64_REG_X0, arg0)
        cpu.reg_write(UC_ARM64_REG_X1, arg1)
        cpu.reg_write(UC_ARM64_REG_X2, 0)
        cpu.reg_write(UC_ARM64_REG_X3, 0)  # NULL CMDQ: exercise the actual CPU path.
        cpu.reg_write(UC_ARM64_REG_SP, scratch+0xf000)
        cpu.reg_write(UC_ARM64_REG_LR, exit_pc)
        reads.clear(); writes.clear(); calls.clear()
        cpu.emu_start(base+active[0], exit_pc, timeout=200000, count=30000)
        if cpu.reg_read(UC_ARM64_REG_PC) != exit_pc:
            raise ValueError('Display path oracle did not return')

    cases = []
    for index in (0, 3):
        for initial in (0, 0xa5a5a5a5):
            for virtual in (0, 1):
                execute('m4u_config_port', index, initial=initial, virtual=virtual)
                if writes != [(LARB+0x380+index*4, (initial & ~1)|virtual)]:
                    raise ValueError('Original LARB translation field differs')
                cases.append({'port':index,'initial':initial,'translation':bool(virtual),'writes':list(writes)})
    mutex_cases = []
    for index in range(4):
        for initial in (0, 1):
            for enabled in (0, 1):
                execute('ddp_mutex_enable', index, initial=initial, virtual=enabled)
                if writes != [(MODULES[38]+8, 0), (MODULES[38]+0x20+32*index, 1)]:
                    raise ValueError('Exact stock mutex clock/enable sequence differs')
                mutex_cases.append({'index':index,'initial_clock':initial,'initial_enable':enabled,
                                    'writes':list(writes)})
    surveys = []
    required = {
        'rdma_dump_reg': {MODULES[7]+r for r in (0,4,0x10,0x14,0x18,0x24,0x2c,0xf00)},
        'DSI_DumpRegisters': {MODULES[32]+r for r in (0,8,12,16,20)},
        'ddp_dump_reg': {MODULES[38]+r for r in (0,4,8)} |
                        {MODULES[38]+0x20+i*32+r for i in range(4) for r in (0,4,8,12,16)},
    }
    for name, module in (('rdma_dump_reg',7), ('DSI_DumpRegisters',32), ('ddp_dump_reg',38)):
        execute(name, module, 1)
        observed = {a for a,size in reads if size == 4}
        if writes or not required[name] <= observed:
            raise ValueError(f'Original dump does not cover the survey: {name}, missing {sorted(required[name]-observed)}')
        surveys.append({'entry':name,'read_addresses':sorted(observed),'register_writes':0})
    return {'schema':1,'kind':'exact-original-display-path-abi',
            'kernel_sha256':touch_check.KERNEL_SHA256,'passed':True,
            'registers_synthetic':True,'clock_locks_logging_stubbed':True,
            'm4u_prefetch_stubbed':True,'cases':cases,'surveys':surveys,
            'mutex_enable_cases':mutex_cases,
            'native_hardware_tested':False,'device_mutations':False,
            'gpu_to_display_mapping_verified':False,'reader_retirement_verified':False,
            'presentation_authorized':False}
