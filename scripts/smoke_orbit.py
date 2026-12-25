#!/usr/bin/env python3
"""Applications favorites: nested folders, unique moves, rename and native return."""
import argparse
import os
import time

from build_kernel import build
from display_profiles import resolve
from graphics_backend import resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_launcher_space import edge, key, settled


def type_name(guest, text):
    for char in text:
        guest.type_character(char)
        time.sleep(.05)
    guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': 'ret'}], 'hold-time': 20})
    time.sleep(.5)


def hold(ui, x, y):
    ui.guest.pointer(*ui.point(x, y), True, ui.dimensions)
    time.sleep(.6)
    ui.guest.pointer(*ui.point(x, y), False, ui.dimensions)
    time.sleep(.3)


def level(guest, expected):
    report = guest.desktop()
    wanted = 'None' if expected is None else f'Some(FolderId({expected}))'
    assert f'orbit_level={wanted}'.encode() in report, report
    return report


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics(args.graphics, args.render_node)
    label = f'orbit-{backend}-{display.width}x{display.height}-gic{args.gic}'
    guest = Guest(build(args.gic, screen=args.screen), label, args.gic,
                  graphics=backend, rendernode=node)
    try:
        guest.wait('BOOT_READY', timeout=40)
        guest.wait('gen> ')
        guest.send('unlock', 'OK')
        time.sleep(2.3)
        ui = GuestUi(guest, display)
        guest.send('ui apps', 'UI: Applications')
        time.sleep(.4)
        favorite_y = ui.height - 74
        # Group Notes from its ordinary catalogue context menu.
        hold(ui, 419, 204)
        for _ in range(4):
            key(guest, 'down')
        key(guest, 'ret', 'Some(OrbitEditor)')
        ui.capture(label + '-name')
        type_name(guest, 'travail')
        level(guest, 1)
        ui.click(442, 106, 'Some(OrbitEditor)')
        ui.click(200, 442)  # Camera, row 3 after New folder.
        ui.click(406, 168)
        report = level(guest, 1)
        assert b'Some(App(Notes)), Some(App(Camera))' in report, report
        ui.capture(label + '-folder')

        # Add a subfolder, then move Notes into it using the same catalogue.
        ui.click(442, 106)
        ui.click(200, 250)
        type_name(guest, 'carnets')
        level(guest, 2)
        ui.click(442, 106)
        ui.click(200, 506)  # Notes, row 4.
        ui.capture(label + '-organize')
        ui.click(406, 168)
        assert b'orbit_items=[Some(App(Notes)), None' in level(guest, 2)
        ui.capture(label + '-nested')
        ui.click(414, 106)  # Right edge of the shared 44-unit parent target.
        level(guest, 1)
        ui.click(394, 106)
        assert b'orbit_items=[Some(Folder(FolderId(1))), Some(App(Settings))' in level(guest, None)
        ui.capture(label + '-root')

        # Folder actions stay local, rename through the existing input method.
        hold(ui, 100, favorite_y)
        ui.capture(label + '-actions')
        ui.click(200, 250)
        for _ in 'travail':
            guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': 'backspace'}], 'hold-time': 20})
            time.sleep(.05)
        type_name(guest, 'atelier')
        level(guest, None)
        ui.click(100, favorite_y)
        level(guest, 1)
        ui.swipe((120, 30), (120, ui.height - 70), 'Some(Controls)')
        ui.swipe((240, ui.height - 12), (240, ui.height - 220))
        settled(guest, screen='Applications', modal='None')
        level(guest, 1)
        ui.click(165, favorite_y)  # Carnets follows Camera in the bottom favorites.
        level(guest, 2)
        ui.click(100, favorite_y, 'NATIVE_APP os.notes: Exit(0)')
        ui.capture(label + '-native')
        edge(ui, 'slow')
        settled(guest, screen='Applications', modal='None')
        level(guest, 2)
        ui.click(394, 106)
        ui.click(394, 106)
        ui.click(32, 244, 'search=true')
        assert b'KERNEL PANIC' not in guest.output and b'GRAPHICS_FAILED' not in guest.output
        print(f'PASS {label}: grouping, nested folders, unique moves, rename, parent-target edge, overlays, native launch/return and root search', flush=True)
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
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable session only')
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)
