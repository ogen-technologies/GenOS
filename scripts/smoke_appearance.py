#!/usr/bin/env python3
"""Native appearance controls and encrypted reboot on a disposable QEMU disk."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from build_kernel import build
from display_profiles import resolve
from qemu_common import ROOT
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock
from smoke_launcher_space import settled


def appearance(guest):
    state = guest.desktop()
    match = re.search(rb'UI_APPEARANCE transparency=(\d+) border=(\d+) tint=(None|Some\(\d+\)) palette=\[([^]]+)\].* saved=(true|false)', state)
    assert match, state
    return {
        'transparency': int(match[1]), 'border': int(match[2]),
        'tint': None if match[3] == b'None' else int(match[3][5:-1]),
        'palette': [int(part.strip(), 16) for part in match[4].split(b',')],
        'concentration': int(re.search(rb'concentration=(\d+)', state)[1]),
        'saved': match[5] == b'true',
    }


def slider(ui, key, value, maximum):
    x, y, width, _ = ui.rectangle('slider_' + key)
    target = x + (width * value + maximum // 2) // maximum
    if value == 0:
        ui.click(x, y)
    else:
        ui.guest.pointer(*ui.point(x, y), True, ui.dimensions)
        ui.guest.pointer(*ui.point(target, y + 8), True, ui.dimensions)
        ui.guest.pointer(*ui.point(target, y + 8), False, ui.dimensions)
    time.sleep(.15)


def page(ui, name):
    ui.guest.send('ui settings', 'UI: Settings')
    time.sleep(.4)
    ui.setting('display', 'UI: Setting(Display)')
    ui.setting(name, f'UI: Setting({name.title()})')
    time.sleep(.4)


def run(args):
    ARTIFACTS.mkdir(parents=True, exist_ok=True)
    elf = build(args.gic, screen=args.screen)
    subprocess.run(['cargo', 'build', '--offline', '--locked', '-p', 'gen-app-tool'], cwd=ROOT, check=True)
    with tempfile.TemporaryDirectory(prefix='ogen-appearance-') as temporary:
        disk = Path(temporary) / 'system.img'
        tool('provision', disk, Path(temporary) / 'recovery', secret=PASSWORD)
        os.environ['GEN_OS_DISK'] = str(disk)
        guest = None
        try:
            guest = Guest(elf, 'appearance-native', args.gic)
            unlock(guest)
            ui = GuestUi(guest, resolve(args.screen))
            initial = appearance(guest)
            assert initial['transparency'] == 100 and initial['border'] == 0 and initial['tint'] is None and initial['concentration'] == 75, initial
            page(ui, 'wallpaper')
            ui.setting('theme.ocean')
            ui.setting('wallpaper.orb1', 'UI: Setting(Color)')
            time.sleep(.4)
            for key, value in [('red', 210), ('green', 96), ('blue', 168)]:
                slider(ui, 'color.' + key, value, 255)
            changed = appearance(guest)
            assert changed['palette'][2] == 0xd260a8, changed
            page(ui, 'glass')
            slider(ui, 'glass.transparency', 91, 100)
            slider(ui, 'glass.concentration', 73, 100)
            ui.setting('glass.border')  # Scroll the row into its native viewport.
            slider(ui, 'glass.border', 2, 4)
            ui.setting('glass.tint', 'UI: Setting(Color)')
            time.sleep(.4)
            for key, value in [('red', 110), ('green', 178), ('blue', 219)]:
                slider(ui, 'color.' + key, value, 255)
            guest.send('ui home', 'UI: Home')
            settled(guest, screen='Home', modal='None')
            end = time.monotonic() + 20
            while time.monotonic() < end:
                expected = appearance(guest)
                if expected['saved']:
                    break
                time.sleep(.1)
            assert expected['saved'], expected
            assert (expected['transparency'], expected['border'], expected['tint']) == (91, 2, 0x6eb2db), expected
            assert expected['concentration'] == 73, expected
            assert expected['palette'][2] == 0xd260a8, expected
            guest.screenshot('appearance-custom-home', ui.dimensions)
            guest.close()
            guest = Guest(elf, 'appearance-reboot', args.gic)
            unlock(guest)
            restored = appearance(guest)
            assert restored == expected, (expected, restored)
            for failure in (b'KERNEL PANIC', b'GRAPHICS_FAILED', b'UNHANDLED EXCEPTION'):
                assert failure not in guest.output
            report = args.output
            report.parent.mkdir(parents=True, exist_ok=True)
            report.write_text(json.dumps({
                'passed': True, 'screen': args.screen, 'gic': args.gic,
                'backend': 'ramfb', 'physical_device_measured': False,
                'real_native_controls': True, 'encrypted_reboot': True,
                'initial': initial, 'restored': restored,
            }, indent=2) + '\n')
            print('PASS native themes, RGB drag, transparency/border/tint and durable encrypted reboot', flush=True)
        finally:
            if guest is not None:
                guest.close()
            os.environ.pop('GEN_OS_DISK', None)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic', type=int, choices=(2, 3), default=3)
    parser.add_argument('--screen', default='480x800')
    parser.add_argument('--output', type=Path,
                        default=ROOT / 'artifacts/liquid-glass/qemu-appearance.json',
                        help='JSON report destination; each resolution can keep its own evidence')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable offline QEMU only')
    run(args)
