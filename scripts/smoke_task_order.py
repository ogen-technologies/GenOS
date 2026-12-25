#!/usr/bin/env python3
"""Open-task order follows the Home/Applications/Widgets presentation.

Uses disposable QEMU state and actual EL0 apps, public geometry and gestures.
"""
import argparse
import json
import os
import time
from build_kernel import build
from display_profiles import resolve
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_launcher_space import edge, resume, targets


def run(gic, screen):
    display = resolve(screen)
    label = f'task-order-{display.key}-gic{gic}'
    guest = Guest(build(gic, screen=screen), label, gic)
    try:
        guest.wait('BOOT_READY', timeout=40)
        guest.wait('gen> ')
        guest.wait('SYSTEM_STATE: Temporary', timeout=30)
        guest.send('unlock', 'OK')
        time.sleep(.4)
        ui = GuestUi(guest, display)
        for name in ['Camera', 'Contacts', 'Notes', 'Atlas']:
            guest.send('ui apps', 'UI: Applications')
            time.sleep(.4)
            ui.launcher_application(name, f'NATIVE_APP os.{name.lower()}: Exit(0)')
            edge(ui)
        guest.send('ui home', 'UI: Home')
        time.sleep(.4)
        _, home = targets(guest)
        home_order = [name for name, _ in sorted(home, key=lambda p: (p[1][1], p[1][0]))]
        assert len(home_order) >= 3 and home_order[-1] == 'Camera', home_order
        guest.screenshot(label + '-home', ui.dimensions)
        ui.swipe((410, 420), (70, 420), 'UI: Applications')
        _, apps = targets(guest)
        apps_order = [name for name, _ in sorted(apps, key=lambda p: p[1][1])]
        assert apps_order == home_order[::-1], (home_order, apps_order)
        assert apps_order[0] == 'Camera'
        guest.screenshot(label + '-applications', ui.dimensions)
        ui.swipe((70, 420), (410, 420), 'UI: Home')
        ui.swipe((70, 420), (410, 420), 'UI: Widgets')
        _, widgets = targets(guest)
        widgets_order = [name for name, _ in sorted(widgets, key=lambda p: p[1][1])]
        assert widgets_order == home_order, (home_order, widgets_order)
        guest.screenshot(label + '-widgets', ui.dimensions)
        ui.swipe((410, 420), (70, 420), 'UI: Home')
        ui.swipe((410, 420), (70, 420), 'UI: Applications')
        resume(ui, 'Camera', 'NATIVE_APP os.camera: Exit(0)')
        assert b'resume=true' in guest.output
        assert b'FAULT' not in guest.output and b'KERNEL PANIC' not in guest.output
        report = {'gic': gic, 'screen': screen, 'home': home_order,
                  'applications': apps_order, 'widgets': widgets_order,
                  'camera_top_and_resumes': True, 'physical_hardware_measured': False}
        ARTIFACTS.joinpath(label + '.json').write_text(json.dumps(report, indent=2) + '\n')
        print(f'PASS: {home_order} -> {apps_order}; Widgets unchanged; Camera resumes', flush=True)
    finally:
        guest.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic', type=int, choices=(2, 3), default=3)
    parser.add_argument('--screen', default='480x800')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable local sessions only')
    ARTIFACTS.mkdir(exist_ok=True)
    run(args.gic, args.screen)
