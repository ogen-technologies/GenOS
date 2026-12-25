"""Exact saved MTCMOS routines on synthetic registers; never real MMIO.

The golden traces constrain the Rust sequence. Synthetic acknowledgements are
not electrical validation. Neither PLL nor regulator/DVFS code executes here.
"""
import json
import struct
import sys
import port
import gpu_check
import touch_check
from rng_check import original_kernel

SPM, INFRA, AXI = 0x10006000, 0x10001000, 0x1020e000
DOMAINS = {'async': (0x334, 23), 'mfg': (0x338, 4), 'core0': (0x33c, 31), 'core1': (0x340, 30)}


def run(snapshot):
    _, raw = original_kernel(snapshot)
    symbols = touch_check.symbols(raw)
    gpu_check.inspect(raw, symbols)
    sys.path.insert(0, str(port.ROOT / '.tools/t40-analysis'))
    from unicorn import Uc, UC_ARCH_ARM64, UC_MODE_ARM, UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE
    from unicorn.arm64_const import (UC_ARM64_REG_X0, UC_ARM64_REG_X1, UC_ARM64_REG_X2,
        UC_ARM64_REG_X3, UC_ARM64_REG_SP, UC_ARM64_REG_LR, UC_ARM64_REG_PC)
    base = touch_check.VIRTUAL_BASE
    cpu = Uc(UC_ARCH_ARM64, UC_MODE_ARM)
    cpu.mem_map(base, 0x4000000);cpu.mem_write(base, raw)
    for page in (SPM, INFRA, AXI):cpu.mem_map(page, 4096)
    stack = 0x60000000;cpu.mem_map(stack, 65536)
    for global_at, address in [(0x1d45c58, SPM), (0x1d45c50, INFRA), (0x1d45c60, AXI)]:
        cpu.mem_write(base + global_at, struct.pack('<Q', address))
    exits = base + 0x3fff000
    entries = {name: gpu_check.ENTRIES['spm_mtcmos_ctrl_mfg' + ('' if name == 'mfg' else '_' + name)] for name in DOMAINS}
    names={name:at for name,_kind,at in symbols}
    setter=names['mt6356_upmu_set_rg_ldo_vsram_gpu_en']
    windows = []
    for start in [*entries.values(), 0x9b3cc4, setter]:
        end = min(at for _name, kind, at in symbols if at > start and kind.lower() == 't')
        windows.append((start, end))
    values = {SPM+0x180: 0x3240634c, SPM+0x184: 0x3240634c,
        SPM+0x334: 0xf12, SPM+0x338: 0x3f3f12, SPM+0x33c: 0x72, SPM+0x340: 0x72,
        INFRA+0x228: 0xfe1f9098, INFRA+0x258: 0xf9dcc840, INFRA+0x200: 0x050000f0,
        AXI: 1 << 24, SPM+0x3d0: 0}
    writes = []
    phase='power';rail_calls=[];property_reads=[]
    def instruction(_cpu, address, _size, _data):
        if address == exits:cpu.emu_stop();return
        if phase=='rail' and address==base+0x4805e4:
            rail_calls.append([cpu.reg_read(r) for r in (UC_ARM64_REG_X0,UC_ARM64_REG_X1,UC_ARM64_REG_X2,UC_ARM64_REG_X3)])
            cpu.reg_write(UC_ARM64_REG_X0,0);cpu.reg_write(UC_ARM64_REG_PC,cpu.reg_read(UC_ARM64_REG_LR));return
        if phase=='properties':
            if address==base+0x6a2d0c:cpu.emu_stop();return
            if address==base+0x6a290c:
                offset=cpu.reg_read(UC_ARM64_REG_X1);property_reads.append(offset)
                if offset not in range(0,32,4):raise ValueError('GPU property getter escaped the read-only range')
                cpu.reg_write(UC_ARM64_REG_X0,0xa0000000+offset)
                cpu.reg_write(UC_ARM64_REG_PC,cpu.reg_read(UC_ARM64_REG_LR));return
            if base+0x6a2c7c<=address<base+0x6a2d0c:return
        if not any(lo <= address-base < hi for lo, hi in windows):
            raise ValueError('GPU power oracle left its exact CPU function windows')
    def read(_cpu, _access, address, size, _value, _data):
        if not any(p <= address < p+4096 for p in (SPM, INFRA, AXI)):return
        if size != 4 or address not in values:raise ValueError('Unknown power-state register read')
        cpu.mem_write(address, struct.pack('<I', values[address]))
    def write(_cpu, _access, address, size, value, _data):
        if not any(p <= address < p+4096 for p in (SPM, INFRA, AXI)):return
        if size != 4:raise ValueError('Unexpected power write width')
        writes.append([address, value])
        if address-SPM in (0x334,0x338,0x33c,0x340):
            values[address] = value
            offset = address-SPM
            bit = next(bit for off, bit in DOMAINS.values() if off == offset)
            for status in (SPM+0x180, SPM+0x184):
                values[status] = ((values[status] & ~(1 << bit)) | ((1 << bit) if value & 12 == 12 else 0))
            if offset == 0x338:
                values[address] = (value & ~0x30000) | ((value & 0x300) << 8)
                values[SPM+0x3d0] = int(value & 12 == 12)
            elif offset in (0x33c, 0x340):
                values[address] = (value & ~0x40) | ((value & 0x20) << 1)
        elif address == INFRA+0x200:values[address] = value
        elif address in (INFRA+0x2a0, INFRA+0x2a8):
            values[INFRA + (0x228 if address == INFRA+0x2a0 else 0x258)] |= value
        elif address in (INFRA+0x2a4, INFRA+0x2ac):
            values[INFRA + (0x228 if address == INFRA+0x2a4 else 0x258)] &= ~value
        else:raise ValueError('Unexpected power mutation')
    cpu.hook_add(UC_HOOK_CODE, instruction)
    cpu.hook_add(UC_HOOK_MEM_READ, read)
    cpu.hook_add(UC_HOOK_MEM_WRITE, write)
    cases=[]
    for name, on in [(n,True)for n in DOMAINS] + [(n,False)for n in reversed(DOMAINS)]:
        writes.clear()
        cpu.reg_write(UC_ARM64_REG_X0, int(on))
        cpu.reg_write(UC_ARM64_REG_SP, stack+0xf000);cpu.reg_write(UC_ARM64_REG_LR, exits)
        cpu.emu_start(base+entries[name], exits, count=20000, timeout=1_000_000)
        if cpu.reg_read(UC_ARM64_REG_PC) != exits or cpu.reg_read(UC_ARM64_REG_X0) != 0:
            raise ValueError('Original power sequence did not finish within its bound')
        cases.append({'domain':name,'on':on,'writes':list(writes)})
    trace=''.join(f'{c["domain"]},{int(c["on"])},{address:08x},{value:08x}\n'
                  for c in cases for address,value in c['writes'])
    if trace != (port.BOARD/'reference/gpu-power-trace.txt').read_text():
        raise ValueError('Rust golden power trace differs from the exact original CPU sequence')
    # Exercise BOTH branches of the exact mfg_way_en predicate. A single
    # synthetic idle-ack bit concealed a wrong outstanding-counter comparison.
    axi_cases=[]
    for sample, expected in [(0, True), (0x4000, False), (0x8000, False),
                             (0xc000, False), (1 << 24, True), ((1 << 24) | 0xc000, True)]:
        values[AXI]=sample; values[INFRA+0x200]=0x050000f0; writes.clear()
        cpu.reg_write(UC_ARM64_REG_X0,0)
        cpu.reg_write(UC_ARM64_REG_SP,stack+0xf000);cpu.reg_write(UC_ARM64_REG_LR,exits)
        cpu.emu_start(base+0x9b3cc4,exits,count=20000,timeout=1_000_000)
        completed=cpu.reg_read(UC_ARM64_REG_PC)==exits
        if completed != expected or len(writes) != (3 if expected else 1):
            raise ValueError(f'Original AXI idle acceptance differs for {sample:08x}')
        axi_cases.append({'status':sample,'completed':completed,'writes':list(writes)})
    phase='rail'
    for value in (1,0):
        cpu.reg_write(UC_ARM64_REG_X0,value)
        cpu.reg_write(UC_ARM64_REG_SP,stack+0xf000);cpu.reg_write(UC_ARM64_REG_LR,exits)
        cpu.emu_start(base+setter,exits,count=1000,timeout=1_000_000)
        if cpu.reg_read(UC_ARM64_REG_PC)!=exits:raise ValueError('Original GPU rail setter did not return')
    if rail_calls!=[[0x1146,1,1,0],[0x1146,0,1,0]]:
        raise ValueError('GPU rail setter is not confined to its enable bit')
    phase='properties'
    cpu.reg_write(UC_ARM64_REG_X0,stack+0x1000);cpu.reg_write(UC_ARM64_REG_X1,stack)
    cpu.reg_write(UC_ARM64_REG_SP,stack+0xf000);cpu.reg_write(UC_ARM64_REG_LR,exits)
    cpu.emu_start(base+0x6a2c7c,exits,count=1000,timeout=1_000_000)
    if (property_reads!=list(range(0,32,4)) or struct.unpack('<8I',cpu.mem_read(stack,32))!=tuple(0xa0000000+i for i in range(0,32,4))):
        raise ValueError('Original GPU properties read scope differs')
    return {'schema':1, 'kind':'exact-original-gpu-power-sequence', 'passed':True,
        'kernel_sha256':gpu_check.KERNEL_SHA256, 'device_mutations':False,
        'native_hardware_tested':False, 'acknowledgements_synthetic':True,
        'pll_or_voltage_programming':False, 'cases':cases, 'golden_trace':trace,
        'rail_setter_calls':rail_calls,'read_only_gpu_property_offsets':property_reads,
        'axi_idle_cases':axi_cases}


if __name__=='__main__':
    import argparse
    from pathlib import Path
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--snapshot',required=True,type=Path)
    a=p.parse_args();print(json.dumps(run(a.snapshot),indent=2))
