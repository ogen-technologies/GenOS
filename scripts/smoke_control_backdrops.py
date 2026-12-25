#!/usr/bin/env python3
"""Controls over real native/system windows, disposable QEMU only."""
import argparse
import json
import os
import time

from build_kernel import build
from display_profiles import resolve
from graphics_backend import guest_failed, resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_launcher_space import settled


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics(args.graphics, args.render_node)
    label = f'control-backdrops-{backend}-{display.size}-gic{args.gic}'
    guest = Guest(build(args.gic, screen=args.screen), label, args.gic,
                  graphics=backend, rendernode=node)
    results = []
    try:
        guest.wait('BOOT_READY', 40)
        guest.send('unlock', 'OK')
        ui = GuestUi(guest, display)
        for name in ['Contacts', 'Notes', 'Settings']:
            guest.send('ui home', 'UI: Home')
            time.sleep(.4)
            if name == 'Settings':
                guest.send('ui settings', 'UI: Settings')
                parent = {'screen': 'Settings', 'modal': 'None'}
            else:
                guest.send('ui apps', 'UI: Applications')
                time.sleep(.4)
                if name == 'Contacts':
                    # Follow the shared communication host before opening its
                    # native content, as a user does from the launcher.
                    ui.launcher_application(name, 'Some(Communication)')
                    parent = {'modal': 'Some(Communication)',
                              'communication_route': 'Contacts'}
                    settled(guest, **parent)
                    time.sleep(.35)
                    ui.click_target('communication_action', 'NATIVE_APP os.contacts: Exit(0)')
                    parent['communication_route'] = 'ManageContacts'
                else:
                    ui.launcher_application(name, f'NATIVE_APP os.{name.lower()}: Exit(0)')
                    parent = {'modal': f'Some(Application({name}))'}
            settled(guest, **parent)
            time.sleep(.5)
            before = guest.screenshot(label + '-' + name.lower() + '-before', ui.dimensions)
            ui.swipe((100, 30), (100, ui.height - 100), 'Some(Controls)')
            settled(guest, modal='Some(Controls)')
            time.sleep(.3)
            expanded = guest.screenshot(label + '-' + name.lower() + '-expanded', ui.dimensions)
            assert before != expanded, 'Controls must cover the native scene'
            ui.swipe((240, ui.height - 12), (240, ui.height - 220))
            settled(guest, **parent)
            time.sleep(.4)
            returned = guest.screenshot(label + '-' + name.lower() + '-returned', ui.dimensions)
            # Exclude the status clock, app chrome and transient gesture hint.
            # Static app content must return pixel-exactly, without a blur residue.
            top, bottom = ui.point(0, 210)[1], ui.point(0, ui.height - 56)[1]
            start, end = top * display.width * 3, bottom * display.width * 3
            assert before[start:end] == returned[start:end], name + ': stale covered surface'
            results.append({'window': name, 'returned_pixels_identical': True})
        failure = guest_failed(guest.output)
        assert not failure, failure
        ARTIFACTS.mkdir(exist_ok=True)
        (ARTIFACTS / (label + '.json')).write_text(json.dumps({
            'passed': True, 'backend': backend, 'screen': display.size,
            'physical_tablet_measured': False, 'cases': results,
        }, indent=2) + '\n')
        print('PASS Controls over Contacts, Notes and Settings; exact content on return')
    finally:
        guest.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic', type=int, choices=[2, 3], default=3)
    parser.add_argument('--screen', default='480x800')
    parser.add_argument('--graphics', choices=['ramfb', 'virgl'], default='ramfb')
    parser.add_argument('--render-node', default='/dev/dri/renderD128')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable QEMU only')
    run(args)
