#!/usr/bin/env python3
"""Every native bottom-edge exit restores its latest activation view and live identity."""
import argparse
import os
import time

from build_kernel import build
from display_profiles import arguments, resolve
from graphics_backend import guest_failed, resolve_graphics
from smoke import Guest, GuestUi
from smoke_launcher_space import edge, resume, settled


def run(args):
    display = resolve(args.screen, args.layout)
    backend, node, _ = resolve_graphics(args.graphics, args.render_node)
    kernel = build(args.gic, screen=args.screen, layout=args.layout)
    label = f'exit-gestures-{backend}-{display.key}-gic{args.gic}'
    guest = Guest(kernel, label, args.gic, graphics=backend, rendernode=node)
    try:
        guest.wait('BOOT_READY', 40)
        guest.send('unlock', 'OK')
        # The security handoff deliberately rejects navigation until its last
        # covered frame retires, just as it rejects physical gestures.
        time.sleep(.4)
        ui = GuestUi(guest, display)
        guest.send('ui apps', 'UI: Applications')
        time.sleep(.4)
        ui.launcher_application('Camera', 'NATIVE_APP os.camera: Exit(0)')
        edge(ui)
        settled(guest, screen='Applications', modal='None', open_task_count=1)
        for style in ['slow', 'pause', 'initial-hold', 'coalesced']:
            guest.send('ui home', 'UI: Home')
            time.sleep(.4)
            resume(ui, 'Camera', 'NATIVE_APP os.camera: Exit(0)')
            edge(ui, style)
            settled(guest, screen='Home', modal='None', open_task_count=1)
            print(f'PASS {style}: immediate Home parent, same live Camera task', flush=True)
        guest.screenshot(label + '-current-parent', ui.dimensions)
        # Settings shares the same exit contract and keeps its internal route.
        guest.send('ui widgets', 'UI: Widgets')
        time.sleep(.4)
        ui.click(442, 30, 'UI: Settings')
        ui.privacy_settings()
        edge(ui, 'pause')
        settled(guest, screen='Widgets', modal='None', open_task_count=2)
        guest.send('ui home', 'UI: Home')
        time.sleep(.4)
        resume(ui, 'Settings', 'UI: Privacy')
        edge(ui, 'slow')
        settled(guest, screen='Home', modal='None', open_task_count=2)
        assert not guest_failed(guest.output), guest.output[-2000:]
        print('PASS Settings: internal Privacy route retained; exit restores Home', flush=True)
    finally:
        guest.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    arguments(parser)
    parser.add_argument('--gic', type=int, choices=(2, 3), default=2)
    parser.add_argument('--graphics', choices=('auto', 'ramfb', 'virgl'), default='ramfb')
    parser.add_argument('--render-node')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable session only')
    run(args)
