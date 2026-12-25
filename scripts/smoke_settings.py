#!/usr/bin/env python3
"""Native settings hierarchy, search, captured slider and actual privacy return.

Only disposable QEMU sessions; never flashes hardware or mounts a personal vault.
"""
import argparse
import json
import os
import time
from build_kernel import build
from display_profiles import resolve
from smoke import ARTIFACTS, Guest, GuestUi


def run(screen, gic):
    display = resolve(screen)
    guest = Guest(build(gic, screen=screen), f'settings-{screen}-gic{gic}', gic)
    label = f'settings-{screen}-gic{gic}'
    try:
        guest.wait('BOOT_READY', timeout=40)
        guest.wait('gen> ')
        guest.wait('SYSTEM_STATE: Temporary', timeout=30)
        guest.send('unlock', 'OK')
        time.sleep(.4)
        ui = GuestUi(guest, display)
        guest.send('ui settings', 'UI: Settings')
        time.sleep(.4)
        ui.setting('general', 'UI: Setting(General)')
        ui.setting('date', 'UI: Setting(DateTime)')
        ui.setting('timezone', 'UI: Setting(TimeZone)')
        ui.click_target('settings_search')
        time.sleep(.35)
        for c in 'paris':
            guest.type_character(c)
            time.sleep(.06)
        ui.click(160, 252)
        assert b'screen=Setting(TimeZone)' in guest.desktop()
        def key(code):
            guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': code}], 'hold-time': 20})
            time.sleep(.35)

        # Hide the keyboard, then return through the native page hierarchy.
        for expected in ['Setting(TimeZone)', 'Setting(DateTime)', 'Setting(General)', 'Settings']:
            key('esc')
            assert f'screen={expected} '.encode() in guest.desktop()
        ui.click_target('settings_search')
        time.sleep(.35)
        for c in 'notes':
            guest.type_character(c)
            time.sleep(.06)
        guest.key('ret', 'UI: Privacy')
        time.sleep(.4)
        assert b'screen=Privacy ' in guest.desktop()
        guest.key('esc', 'UI: Settings')
        time.sleep(.35)
        assert b'screen=Settings ' in guest.desktop()
        # Clear the private filter before opening a category from the root.
        key('esc')
        ui.setting('display', 'UI: Setting(Display)')
        ui.setting('glass', 'UI: Setting(Glass)')
        x, y, width, _ = ui.rectangle('refraction_track')
        ui.swipe((x, y), (x + width, y - 30))
        assert b'glass=100' in guest.desktop()
        ui.setting('glass.soft')
        assert b'glass=45' in guest.desktop()
        ui.capture(label + '-glass')
        guest.send('ui settings', 'UI: Settings')
        time.sleep(.35)
        ui.privacy_settings()
        ui.click(200, 190, 'UI_PRIVACY: System')
        key('esc')
        guest.key('esc', 'UI: Setting(Privacy)')
        time.sleep(.35)
        ui.capture(label + '-privacy')
        assert b'FAULT' not in guest.output and b'KERNEL PANIC' not in guest.output
        report = {'gic': gic, 'screen': screen, 'hierarchy': True, 'local_search': True,
                  'timezone_filter': True, 'slider_capture': True, 'privacy_return': True,
                  'physical_hardware_measured': False}
        ARTIFACTS.joinpath(label + '.json').write_text(json.dumps(report, indent=2) + '\n')
        print('PASS: native settings, local search, timezone, slider capture and privacy return', flush=True)
    finally:
        guest.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic', type=int, choices=(2, 3), default=3)
    parser.add_argument('--screen', default='phone-fhd')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable local sessions only')
    ARTIFACTS.mkdir(exist_ok=True)
    run(args.screen, args.gic)
