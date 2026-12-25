#!/usr/bin/env python3
"""Native side button, blanking, lock cover and authentication on disposable QEMU."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile
import time

from build_kernel import build
from display_profiles import resolve
from graphics_backend import resolve_graphics
from qemu_common import ROOT
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock


def password(guest):
    for character in PASSWORD.decode():
        guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': character}], 'hold-time': 20})
        time.sleep(.07)
    guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': 'ret'}], 'hold-time': 20})


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics(args.graphics, args.render_node)
    kernel = build(args.gic, screen=args.screen)
    with tempfile.TemporaryDirectory(prefix='ogen-lock-') as directory:
        if args.secure:
            subprocess.run(['cargo', 'build', '--locked', '--offline', '-p', 'gen-app-tool'], cwd=ROOT, check=True)
            disk = Path(directory) / 'system.img'
            tool('provision', disk, Path(directory) / 'recovery', secret=PASSWORD)
            os.environ['GEN_OS_DISK'] = str(disk)
        label = f'lock-{backend}-gic{args.gic}-' + ('vault' if args.secure else 'session')
        guest = Guest(kernel, label, args.gic, graphics=backend, rendernode=node)
        try:
            if args.secure:
                unlock(guest)
            else:
                guest.wait('BOOT_READY', 30)
                guest.send('unlock', 'OK')
            ui = GuestUi(guest, display)
            time.sleep(.4)
            guest.send('ui apps', 'UI: Applications')
            time.sleep(.4)
            ui.launcher_app(4, 'NATIVE_APP os.phone: Exit(0)')
            guest.key('f12', 'DEVICE_SCREEN: Off')
            assert b'locked=true' in guest.status()
            time.sleep(.35)
            black = guest.screenshot(label + '-off', ui.dimensions, expect_blank=True)
            assert not any(black), 'sleeping must expose no private pixels'
            guest.send('ui home', 'UI:')
            guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': 'ret'}], 'hold-time': 20})
            assert b'device_screen=Off' in guest.desktop()
            assert b'open_task_count=0' in guest.desktop()
            guest.key('f12', 'DEVICE_SCREEN: Locked')
            assert b'locked=true' in guest.status(), 'waking must not authenticate'
            time.sleep(.3)
            assert any(guest.screenshot(label + '-cover', ui.dimensions))
            guest.send('ui apps', 'UI:')
            state = guest.desktop()
            assert b'device_screen=Locked' in state and b'open_task_count=0' in state
            ui.swipe((240, ui.height - 120), (240, ui.height - 270))
            if args.secure:
                assert b'device_screen=Challenge' in guest.desktop()
                guest.screenshot(label + '-challenge', ui.dimensions)
                # Cancel a real in-flight Gen-Cypher unlock with the side button.
                password(guest)
                guest.wait('SERVICE_JOB begin=unlock', 10)
                guest.key('f12', 'DEVICE_SCREEN: Off')
                assert b'locked=true' in guest.status()
                assert b'device_screen=Off' in guest.desktop()
                guest.key('f12', 'DEVICE_SCREEN: Locked')
                time.sleep(2.2)
                password(guest)
                guest.wait('VAULT: unlocked / registry restored', 55)
            else:
                guest.wait('DEVICE_SCREEN: Session')
            assert b'locked=false' in guest.status()
            assert b'device_screen=Session' in guest.desktop()
            # The console simulator feeds the same action as the virtual key.
            guest.send('ui power', 'DEVICE_SCREEN: Off')
            guest.send('ui power', 'DEVICE_SCREEN: Locked')
            assert b'locked=true' in guest.status()
            assert b'KERNEL PANIC' not in guest.output and b'GRAPHICS_FAILED' not in guest.output
            print(f'PASS {label}: F12, black frame, cover, isolated input, authentication and console button', flush=True)
        finally:
            guest.close()
            if args.secure:
                os.environ.pop('GEN_OS_DISK', None)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic', type=int, choices=(2, 3), default=2)
    parser.add_argument('--screen', default='480x800')
    parser.add_argument('--graphics', choices=('auto', 'ramfb', 'virgl'), default='ramfb')
    parser.add_argument('--render-node')
    parser.add_argument('--secure', action='store_true')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK'):
        parser.error('unset GEN_OS_DISK: this test uses a disposable disk')
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)
