#!/usr/bin/env python3
"""Exercise actual supervisor shutdown/restart on disposable QEMU only."""
import argparse
import os
import time

from build_kernel import build
from display_profiles import resolve
from graphics_backend import resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi


def drain(guest, timeout=15):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        for key, _ in guest.selector.select(.05):
            chunk = os.read(key.fileobj.fileno(), 65536)
            if chunk:
                guest.output += chunk
        if guest.process.poll() is not None:
            return guest.process.returncode
    raise AssertionError('Confirmed power-off did not stop the emulator')


def run(gic, graphics='ramfb', render_node=None):
    backend,node,_=resolve_graphics(graphics,render_node)
    build(gic, screen='480x800', lint=True)
    kernel = build(gic, screen='480x800')
    display = resolve('480x800')
    for action, x in [('Shutdown', 156), ('Restart', 324)]:
        label = f'system-power-gic{gic}-{action.lower()}'
        if backend!='ramfb':label+='-'+backend
        guest = Guest(kernel, label, gic, allow_reboot=True,graphics=backend,rendernode=node)
        try:
            guest.wait('BOOT_READY', 30)
            if backend=='virgl':assert b'GRAPHICS: virgl' in guest.output
            guest.send('unlock', 'OK')
            ui = GuestUi(guest, display)
            if action == 'Shutdown':
                guest.send('ui settings', 'UI: Settings')
                time.sleep(.4)
                ui.setting('general', 'UI: Setting(General)')
                ui.setting('about', 'UI: Setting(About)')
                ui.setting('about.diagnostics', 'UI: DeviceInfo')
                time.sleep(1.1)
                guest.screenshot(label+'-device-info',ui.dimensions)
                ui.click(434,102,'UI: Setting(About)')
                guest.send('ui settings', 'UI: Settings')
                time.sleep(.4)
                ui.setting('security', 'UI: Setting(Security)')
                guest.screenshot(label + '-settings', ui.dimensions)
                ui.setting('security.power', 'POWER_MENU: Some(Menu)')
                guest.screenshot(label + '-settings-menu', ui.dimensions)
                ui.click(240, ui.height - 72, 'POWER_MENU: None')
                guest.send('unlock', 'OK')
                guest.send('ui controls', 'UI:')
                time.sleep(.4)
                guest.screenshot(label + '-controls', ui.dimensions)
                ui.click(144, 64, 'DEVICE_SCREEN: Locked')
                assert b'locked=true' in guest.status()
                guest.send('unlock', 'OK')
            guest.key('f12', 'DEVICE_SCREEN: Off')
            time.sleep(.3)
            guest.screenshot(label + '-sleep', ui.dimensions, expect_blank=True)
            # One held edge opens the menu, including from the sleeping cover.
            guest.cursor = len(guest.output)
            guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': 'f12'}], 'hold-time': 900})
            guest.wait('POWER_MENU: Some(Menu)')
            time.sleep(.5)
            assert b'locked=true' in guest.status()
            guest.screenshot(label + '-menu', ui.dimensions)
            # The initial press/release cannot choose or confirm an action.
            guest.send('ui power-status', 'POWER_MENU: Some(Menu)')
            ui.click(x, 312, f'POWER_MENU: Some(Confirm({action}))')
            guest.screenshot(label + '-confirm', ui.dimensions)
            assert guest.process.poll() is None
            ui.click(240, 410, f'POWER_MENU: Some(Preparing({action}))')
            if action == 'Shutdown':
                assert drain(guest) == 0
                assert b'SYSTEM_POWER: prepared Shutdown' in guest.output
            else:
                guest.wait('SYSTEM_POWER: prepared Restart', 15)
                guest.wait('BOOT_READY', 30)
                # A real new kernel boot, rather than a UI reset or emulator exit.
                assert guest.output.count(b'BOOT_READY') == 2
                assert guest.process.poll() is None
                assert b'locked=true' in guest.status()
            for error in (b'KERNEL PANIC', b'GRAPHICS_FAILED', b'UNHANDLED EXCEPTION'):
                assert error not in guest.output, guest.output.decode(errors='replace')
            print(f'PASS {label}: physical-key semantics, confirmation, locked quiescence, {backend} retirement and real PSCI {action}', flush=True)
        finally:
            guest.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic', type=int, choices=(2, 3), default=2)
    parser.add_argument('--graphics',choices=('ramfb','virgl'),default='ramfb')
    parser.add_argument('--render-node')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK'):
        parser.error('unset GEN_OS_DISK: this test must not attach a personal disk')
    ARTIFACTS.mkdir(exist_ok=True)
    run(args.gic,args.graphics,args.render_node)
