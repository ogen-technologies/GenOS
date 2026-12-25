#!/usr/bin/env python3
"""Real interactive GPU transitions and restrictive retirement, disposable QEMU."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from build_kernel import build
from display_profiles import resolve
from graphics_backend import resolve_graphics
from qemu_common import ROOT
from scanout_capture import capture, Observation
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool
from smoke_lock import password
from smoke_tasks import edge


def visibility(guest):
    start = len(guest.output)
    guest.send('ui stats', 'UI_STATS')
    match = re.search(rb'GRAPHICS_VISIBILITY generation=(\d+) visible=(true|false) pending=(\d+)',
                      guest.output[start:])
    assert match, 'kernel lacks visibility diagnostics'
    return {'generation': int(match[1]), 'visible': match[2] == b'true',
            'pending': int(match[3])}


def run(args):
    _, node, _ = resolve_graphics('virgl', args.render_node)
    kernel = args.kernel or build(args.gic, screen='480x800')
    kernel = Path(kernel)
    subprocess.run(['cargo', 'build', '--locked', '--offline', '-p', 'gen-app-tool'],
                   cwd=ROOT, check=True)
    label = 'graphics-visibility-' + args.label
    results = []
    report = {'schema': 1, 'kernel_sha256': hashlib.sha256(kernel.read_bytes()).hexdigest(),
              'gic': args.gic, 'screen': '480x800', 'graphics': 'virgl',
              'physical_tablet_measured': False, 'cases': results, 'passed': False}
    with tempfile.TemporaryDirectory(prefix='ogen-visibility-') as directory:
        disk = Path(directory) / 'system.img'
        tool('provision', disk, Path(directory) / 'recovery', secret=PASSWORD)
        os.environ['GEN_OS_DISK'] = str(disk)
        guest = None
        try:
            guest = Guest(kernel, label, args.gic, graphics='virgl', rendernode=node,
                          scanout=True)
            guest.wait('BOOT_READY', 30)
            ui = GuestUi(guest, resolve('480x800'))
            time.sleep(.5)

            def check(name, action, restrictive=False):
                before = visibility(guest)
                observer = Observation(guest) if args.observe_scanout and not restrictive and before['visible'] else None
                observed = None
                try:
                    action()
                    time.sleep(.5)
                finally:
                    if observer:
                        observed = observer.close()
                after = visibility(guest)
                delta = after['generation'] - before['generation']
                passed = delta > 0 if restrictive else delta == 0 and after['visible']
                result = {'name': name, 'before': before, 'after': after,
                          'restrictive': restrictive, 'retirements': delta,
                          'passed': passed}
                if observed is not None:
                    result['scanout'] = observed
                    result['passed'] &= observed['samples'] > 0 and observed['black_samples'] == 0
                results.append(result)
                print(json.dumps(result), flush=True)
                return result

            def unlock():
                guest.send('unlock', 'SECURE SESSION')
                password(guest)
                guest.wait('VAULT: unlocked / registry restored', 55)
                assert b'locked=false' in guest.status()

            check('authenticated-unlock', unlock)
            check('public-power-menu', lambda: guest.send('ui power-menu', 'POWER_MENU: Some(Menu)'))
            check('public-power-cancel', lambda: ui.click(240, ui.height - 72, 'POWER_MENU: None'))
            # The old implementation closes the vault merely opening a menu.
            # Restore identical authenticated preconditions for the next case.
            if b'locked=true' in guest.status():
                unlock()
            time.sleep(2.9)  # Unlock notice captures the first row until expiry.
            # Exercise the actual input routes, not just the console action.
            for page, expected in [('home', 'Home'), ('apps', 'Applications'), ('widgets', 'Widgets')]:
                guest.send('ui ' + page, 'UI: ' + expected)
                time.sleep(.4)
                check(page + '-power-controls-open',
                      lambda: ui.swipe((120, 30), (120, 200)))
                check(page + '-power-controls-icon',
                      lambda: ui.click(336, 64, 'POWER_MENU: Some(Menu)'))
                check(page + '-power-controls-cancel',
                      lambda: ui.click(240, ui.height - 72, 'POWER_MENU: None'))
            guest.send('ui settings', 'UI:')
            time.sleep(.4)
            ui.click(240, 626, 'UI: DeviceSettings')
            time.sleep(.4)
            check('power-settings-touch',
                  lambda: ui.click(240, 492, 'POWER_MENU: Some(Menu)'))
            check('power-settings-cancel',
                  lambda: ui.click(240, ui.height - 72, 'POWER_MENU: None'))
            check('power-held-key', lambda: guest.qmp('send-key', {
                'keys': [{'type': 'qcode', 'data': 'f12'}], 'hold-time': 800}))
            guest.wait('POWER_MENU: Some(Menu)', 3)
            time.sleep(.4)
            check('power-held-key-cancel',
                  lambda: ui.click(240, ui.height - 72, 'POWER_MENU: None'))
            assert b'locked=false' in guest.status()
            check('controls-open', lambda: guest.send('ui controls', 'UI:'))
            for name, x, y in [('bluetooth', 184, 382), ('usb', 294, 382)]:
                for state in ['stop-unused', 'enable']:
                    check(name + '-' + state, lambda x=x, y=y: ui.click(x, y))
                    status = guest.status()
                    assert b'locked=false' in status
                    expected = b'true' if state == 'stop-unused' else b'false'
                    assert re.search(name.encode() + rb': [^\r\n]+kill=' + expected, status), status

            def rapid_controls():
                # Deliver another administrative intent while the previous
                # encrypted transaction may still be running on its own stack.
                # Ordinary settled clicks miss stale priority-job epochs.
                # Six intents fit the existing eight-slot priority queue even
                # when none completes during the burst. Saturation has a
                # separate fail-closed contract, checked below.
                for index in range(6):
                    x = 184 if index % 2 == 0 else 294
                    guest.pointer(x, 382, True, delay=.01)
                    guest.pointer(x, 382, False, delay=.01)
                time.sleep(1)

            rapid = check('rapid-unused-resource-controls', rapid_controls)
            status = guest.status()
            rapid['session_retained'] = b'locked=false' in status
            rapid['touch_pairs'] = 6
            rapid['passed'] &= rapid['session_retained']
            assert rapid['passed'], 'rapid public controls unexpectedly retired or locked the session'
            assert b'SYSTEM REQUEST refused:' not in guest.output, 'a control transaction was lost'
            check('controls-close', lambda: guest.send('ui home', 'UI: Home'))
            check('applications-page', lambda: guest.send('ui apps', 'UI: Applications'))
            for name, index in [('messages', 6), ('camera', 2)]:
                check(name + '-launch', lambda: ui.launcher_app(index,
                      f'NATIVE_APP os.{name}: Exit(0)'))
                if name == 'camera':
                    check('denied-camera-request', lambda: ui.click(396, ui.height - 112,
                          'NATIVE_APP os.camera: Exit(0)'))
                check(name + '-return', lambda: edge(ui))
            check('applications-page', lambda: guest.send('ui apps', 'UI: Applications'))
            check('notes-launch', lambda: ui.launcher_app(3, 'NATIVE_APP os.notes: Exit(0)'))

            def edit():
                ui.click(180, 280)
                for char in 'ogen':
                    guest.key(char, 'NATIVE_APP os.notes: Exit(0)')
                guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': 'ret'}],
                                       'hold-time': 20})

            check('private-note-updates', edit)
            check('notes-original-parent', lambda: edge(ui, True))
            capture(guest, label + '-open-task-rail')

            def lock():
                guest.key('f12', 'DEVICE_SCREEN: Off')
                assert b'locked=true' in guest.status()

            check('lock-during-retained-private-scenes', lock, restrictive=True)
            capture(guest, label + '-off', expect_blank=True)
            assert b'open_task_count=0' in guest.desktop()
            guest.key('f12', 'DEVICE_SCREEN: Locked')
            time.sleep(.4)
            capture(guest, label + '-public-cover')
            ui.swipe((240, ui.height - 120), (240, ui.height - 270))
            check('unlock-after-wake', unlock)
            # Exercise a warm application and its original-parent return.
            guest.send('ui apps', 'UI: Applications')
            time.sleep(.4)
            check('warm-messages-launch', lambda: ui.launcher_app(6,
                  'NATIVE_APP os.messages: Exit(0)'))
            check('warm-original-parent-return', lambda: edge(ui, True))
            guest.send('ui controls', 'UI:')
            time.sleep(.4)
            start = len(guest.output)
            before = visibility(guest)
            for index in range(20):
                x = 184 if index % 2 == 0 else 294
                guest.pointer(x, 382, True, delay=.01)
                guest.pointer(x, 382, False, delay=.01)
            time.sleep(1)
            after = visibility(guest)
            status = guest.status()
            # The queue must still close on overload. Do not misclassify its
            # intentional retirement as an ordinary-control flicker, or weaken
            # this bound to force a stress test to retain the session.
            overflow = b'SERVICE_CANCEL emergency' in guest.output[start:]
            locked = b'locked=true' in status
            delta = after['generation'] - before['generation']
            results.append({'name': 'control-queue-overload', 'touch_pairs': 20,
                            'overflow_observed': overflow, 'retirements': delta,
                            'locked': locked,
                            'passed': locked and delta > 0 if overflow else not locked and delta == 0})
            for failure in (b'KERNEL PANIC', b'GRAPHICS_FAILED', b'UNHANDLED EXCEPTION'):
                assert failure not in guest.output
            report['passed'] = all(case['passed'] for case in results)
            assert report['passed'], 'unexpected GPU retirement during ordinary transitions'
        finally:
            if guest:
                guest.close()
            os.environ.pop('GEN_OS_DISK', None)
            ARTIFACTS.mkdir(exist_ok=True)
            (ARTIFACTS / (label + '.json')).write_text(json.dumps(report, indent=2) + '\n')
    print('PASS: interactive continuity, authenticated unlock, ordered lock retirement', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--observe-scanout', action='store_true', help='Sample displayed pixels throughout ordinary transitions (outside performance timing)')
    parser.add_argument('--gic', type=int, choices=(2, 3), default=3)
    parser.add_argument('--kernel', type=Path, help='preserved ELF with its BSP manifest')
    parser.add_argument('--label', default='candidate')
    parser.add_argument('--render-node')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable isolated test only')
    if not re.fullmatch(r'[a-zA-Z0-9_-]+', args.label):
        parser.error('label must contain only letters, digits, underscores or hyphens')
    run(args)
