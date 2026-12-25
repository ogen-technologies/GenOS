#!/usr/bin/env python3
"""Anchored app actions: hold, drag, cancel, favorites, permissions, native launch."""
import argparse
import os
import time

from build_kernel import build
from display_profiles import resolve
from graphics_backend import resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_launcher_space import settled


def hold(ui, x, y, release=True):
    guest = ui.guest
    guest.pointer(*ui.point(x, y), True, ui.dimensions)
    time.sleep(.7)
    if release:
        guest.pointer(*ui.point(x, y), False, ui.dimensions)
        time.sleep(.2)


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics(args.graphics, args.render_node)
    kernel = build(args.gic, screen=args.screen)
    label = f'app-menu-{backend}-{display.width}x{display.height}-gic{args.gic}'
    guest = Guest(kernel, label, args.gic, graphics=backend, rendernode=node)
    try:
        guest.wait('BOOT_READY')
        guest.wait('gen> ')
        guest.send('unlock', 'OK')
        time.sleep(2.3)
        ui = GuestUi(guest, display)
        ui.swipe((420, 420), (60, 420), 'UI: Applications')
        initial = guest.desktop()
        assert b'favorites=[Some(Notes), Some(Camera), Some(Settings)' in initial, initial

        # Notes in the top right: release only opens the menu, never the app.
        launches = guest.output.count(b'TASK_OPEN ')
        hold(ui, 402, 190)
        settled(guest, modal='Some(AppMenu(Notes))', screen='Applications')
        ui.capture(label + '-library')
        assert guest.output.count(b'TASK_OPEN ') == launches
        # Header is behind this modal; this tap dismisses, never cuts Wi-Fi.
        policy = guest.status()
        assert b'kill=true' not in policy
        ui.click(266, 30)
        assert b'kill=true' not in guest.status(), policy
        # A favorite update closes the menu and preserves the library.
        hold(ui, 402, 190)
        settled(guest, modal='Some(AppMenu(Notes))')
        ui.click(282, 430)
        assert b'favorites=[Some(Camera), Some(Settings), None' in guest.desktop()
        hold(ui, 402, 190)
        settled(guest, modal='Some(AppMenu(Notes))')
        ui.click(282, 430)
        assert b'favorites=[Some(Camera), Some(Settings), Some(Notes)' in guest.desktop()

        # Hold then slide directly to the app's privacy page, without a separate tap.
        hold(ui, 402, 190, release=False)
        guest.cursor = len(guest.output)
        guest.pointer(*ui.point(282, 374), dimensions=ui.dimensions)
        guest.pointer(*ui.point(282, 374), False, ui.dimensions)
        guest.wait('UI: Privacy')
        time.sleep(.3)
        ui.capture(label + '-permissions')
        guest.send('ui apps', 'UI: Applications')
        time.sleep(.3)
        hold(ui, 402, 190)
        ui.click(282, 318, 'NATIVE_APP os.notes: Exit(0)')
        ui.capture(label + '-native')

        # Camera exists in both the catalogue and the bottom favorites. The
        # touched favorite must open its menu, without launching either copy.
        guest.send('ui apps', 'UI: Applications')
        time.sleep(.4)
        launches = guest.output.count(b'TASK_OPEN ')
        hold(ui, 100, ui.height - 74)
        settled(guest, modal='Some(AppMenu(Camera))', screen='Applications')
        assert guest.output.count(b'TASK_OPEN ') == launches
        ui.capture(label + '-favorite')
        ui.click(450, 180)
        settled(guest, modal='None', screen='Applications')
        assert guest.output.count(b'TASK_OPEN ') == launches
        ui.capture(label + '-dismissed')
        assert b'KERNEL PANIC' not in guest.output
        assert b'GRAPHICS_FAILED' not in guest.output
        print(f'PASS {label}: anchored actions, no click-through, favorites, drag to permissions and native launch', flush=True)
    finally:
        guest.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic', type=int, choices=(2, 3), default=2)
    parser.add_argument('--screen', default='480x800')
    parser.add_argument('--graphics', choices=('auto', 'ramfb', 'virgl'), default='ramfb')
    parser.add_argument('--render-node')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable local session only')
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)
