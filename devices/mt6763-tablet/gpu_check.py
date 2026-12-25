#!/usr/bin/env python3
"""Exact saved-board GPU access audit. Offline reads only; no native MMIO."""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'scripts'))

import touch_check
from rng_check import original_kernel

KERNEL_SHA256 = '1e4c55ddb11dbf6f4956a5bc0165e26660d9becd1d22260837d13c573c4b4de7'
CALLBACK_TABLE = 0x17f1da0
ENTRIES = {'pm_callback_power_on': 0x6ad80c, 'pm_callback_power_off': 0x6ad694,
           'kbase_pm_register_access_enable': 0x6a9d54,
           'spm_mtcmos_ctrl_mfg': 0x9b3ea4, 'spm_mtcmos_ctrl_mfg_async': 0x9b4574,
           'spm_mtcmos_ctrl_mfg_core0': 0x9b4fb4, 'spm_mtcmos_ctrl_mfg_core1': 0x9b4d5c}


def direct_calls(raw, start, names):
    """Bounded static BL inventory, never an emulated/validated power sequence."""
    calls = []
    for at in range(start, min(start + 2048, len(raw)-3), 4):
        instruction = struct.unpack_from('<I', raw, at)[0]
        if instruction == 0xd65f03c0:
            return calls
        if instruction & 0xfc000000 == 0x94000000:
            offset = instruction & 0x3ffffff
            if offset & (1 << 25): offset -= 1 << 26
            target = at + offset * 4
            calls.append({'at': at, 'target': target, 'symbol': names.get(target, 'unresolved')})
    raise ValueError('GPU callback has no bounded return')


def inspect(raw, symbols):
    if hashlib.sha256(raw).hexdigest() != KERNEL_SHA256:
        raise ValueError('Exact original GPU code required; unknown firmware is not qualified')
    names = {at: name for name, _kind, at in symbols}
    if any(names.get(at) != name for name, at in ENTRIES.items()):
        raise ValueError('GPU callback ABI differs from the saved board')
    off, on = struct.unpack_from('<QQ', raw, CALLBACK_TABLE)
    if (off, on) != (touch_check.VIRTUAL_BASE + ENTRIES['pm_callback_power_off'],
                      touch_check.VIRTUAL_BASE + ENTRIES['pm_callback_power_on']):
        raise ValueError('GPU access callback binding changed')
    callbacks = {name: direct_calls(raw, ENTRIES[name], names)
                 for name in ('pm_callback_power_on', 'pm_callback_power_off')}
    return {'schema': 1, 'kind': 'saved-board-gpu-access-audit', 'device': 'mt6763-tablet',
            'kernel_sha256': KERNEL_SHA256, 'offline_structure_verified': True,
            'device_mutations': False, 'native_hardware_tested': False,
            'native_access_safe': False, 'accelerated_ready': False,
            'register_access_uses_power_callback': True, 'callbacks': callbacks,
            'blocked_by': ['this offline audit cannot qualify GPU power or reset; consult the native session evidence',
                           'this offline audit has no native GPU_ID observation; G71 and T860 declarations conflict',
                           'no GPU MMU/page-table/cache ownership contract',
                           'no qualified GPU-to-display mapping or vblank release'],
            'next': 'Combine this static contract with native session evidence; preserve installed OGEN and encrypted volume'}


def run(snapshot):
    _, raw = original_kernel(snapshot)
    symbols = touch_check.symbols(raw)
    report = inspect(raw, symbols)
    report['dependency_read_contract'] = dependency_contract(raw, symbols)
    import scanout_check
    report['scanout_control_contract'] = scanout_check.inspect(raw, symbols)
    import charger_bus_check
    report['native_energy_bus_contract'] = charger_bus_check.run(snapshot)
    return report


def dependency_contract(raw, symbols):
    """Exact descriptor/getter extraction; no guess from the product name.

    Reads of always-on dependencies are separate from access to powered MFG.
    This check does not qualify a GPU power-on sequence or a register read.
    """
    if hashlib.sha256(raw).hexdigest() != KERNEL_SHA256:
        raise ValueError('Exact original GPU code required')
    names = {name: at for name, _kind, at in symbols}
    # mfg_sel: reg/set/clr/update, then shift/width/gate/update-bit.
    if struct.unpack_from('<4I4B', raw, 0x112db18) != (0x50, 0x54, 0x58, 4, 24, 2, 31, 7):
        raise ValueError('Original GPU mux descriptor changed')
    if (struct.unpack_from('<3I', raw, 0xd6b300) != (0, 8, 4)
            or struct.unpack_from('<I', raw, 0x112fc88)[0] != 10
            or struct.unpack_from('<2I', raw, 0xd6b010) != (0x240, 0x24c)
            or struct.unpack_from('<I', raw, 0xd6b01c)[0] != 0x244):
        raise ValueError('Original MFG gate/PLL descriptors changed')
    fields = [
        ('rg_ldo_vsram_gpu_en', 0x1146, 1, 0),
        ('da_vsram_gpu_en', 0x1162, 1, 0),
        ('da_vsram_gpu_stb', 0x1162, 1, 1),
        ('da_vsram_gpu_vosel', 0x1160, 127, 8),
        ('rg_ldo_vsram_gpu_vosel', 0x118a, 127, 0),
        ('rg_buck_vproc_en', 0xb86, 1, 0),
        ('da_vproc_en', 0xba2, 1, 0),
        ('da_vproc_stb', 0xba2, 1, 1),
        ('da_vproc_vosel', 0xba0, 127, 0),
        ('rg_buck_vproc_vosel', 0xba8, 127, 0),
        ('rg_buck_vcore_en', 0xbc6, 1, 0),
        ('da_vcore_en', 0xbe2, 1, 0),
        ('da_vcore_stb', 0xbe2, 1, 1),
        ('da_vcore_vosel', 0xbe0, 127, 0),
    ]
    extracted=[]
    for name, address, mask, shift in fields:
        at = names['mt6356_upmu_get_' + name]
        # Fixed tiny compiler ABI, checked against the exact whole-kernel hash.
        for relative, register, value in [(20, 0, address), (28, 2, mask), (32, 3, shift)]:
            instruction = struct.unpack_from('<I', raw, at + relative)[0]
            expected = (0x2a1f03e0 | register) if value == 0 else (0x52800000 | (value << 5) | register)
            alternatives = {expected}
            if value in (1, 127):
                alternatives.add(0x320003e0 | ((value.bit_length() - 1) << 10) | register)
            if value == 8:alternatives.add(0x321d03e0 | register)
            if instruction not in alternatives:raise ValueError('Original PMIC getter field changed: ' + name)
        target = direct_calls(raw, at, {})[0]['target']
        if target != 0x48050c:raise ValueError('PMIC getter no longer uses the bounded read interface')
        extracted.append({'name': name, 'address': address, 'mask': mask, 'shift': shift})
    return {'schema': 1, 'kind': 'exact-gpu-dependency-read-contract',
            'passed': True, 'device_mutations': False, 'native_hardware_tested': False,
            'gpu_register_access_allowed': False, 'power_sequence_validated': False,
            'spm_status_offsets': [0x180, 0x184],
            'spm_domains': [{'offset': off, 'status_bit': bit} for off, bit in
                           [(0x334, 23), (0x338, 4), (0x33c, 31), (0x340, 30)]],
            'mux': {'offset': 0x50, 'shift': 24, 'width': 2, 'gate_bit': 31},
            'mfg_gate': {'offset': 0, 'bit': 10, 'read_allowed': False},
            'pll_offsets': [0x240, 0x244, 0x24c], 'pmic_fields': extracted,
            'supply_selection': 'VSRAM_GPU plus VPROC/VCORE observed separately; no rail ownership inferred'}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--snapshot', type=Path, required=True)
    args = parser.parse_args()
    print(json.dumps(run(args.snapshot), indent=2))
