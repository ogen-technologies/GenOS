#!/usr/bin/env python3
"""Native optical glass: actual settings taps, captured drag, pixels and GPU timing."""
import argparse
import json
import os
import time

from build_kernel import build
from display_profiles import resolve
from graphics_backend import resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_graphics import statistics


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics(args.graphics, args.render_node)
    label = f'glass-{backend}-{display.width}x{display.height}-gic{args.gic}'
    guest = Guest(build(args.gic, screen=args.screen), label, args.gic,
                  graphics=backend, rendernode=node)
    results = {}
    try:
        guest.wait('BOOT_READY', timeout=40)
        guest.wait('gen> ')
        guest.wait('SYSTEM_STATE: Temporary', timeout=30)
        guest.send('unlock', 'OK')
        time.sleep(.4)  # Public lock handoff owns input until its last frame.
        if backend == 'virgl':
            assert b'GRAPHICS: virgl' in guest.output
        ui = GuestUi(guest, display)

        def settings():
            guest.send('ui settings', 'UI:')
            time.sleep(.4)
            ui.setting('display', 'UI: Setting(Display)')
            ui.setting('glass', 'UI: Setting(Glass)')
            time.sleep(.4)

        captures = []
        for level, preset in [(0, 0), (90, 2)]:
            settings()
            ui.setting(['glass.flat', 'glass.soft', 'glass.intense'][preset])
            assert f'glass={level}'.encode() in guest.desktop()
            guest.screenshot(label + f'-settings-{level}', ui.dimensions)
            guest.send('ui apps', 'UI:')
            time.sleep(.5)
            captures.append(guest.screenshot(label + f'-apps-{level}', ui.dimensions))
            if args.bench:
                guest.send('ui stats-reset', 'GRAPHICS_STATS_RESET')
                guest.send('ui bench', 'GRAPHICS_BENCH_STARTED')
                guest.wait('GRAPHICS_BENCH_DONE', timeout=20)
                results[str(level)] = statistics(guest)

        # Check pixels within icon surfaces, excluding all clock/status content.
        first, last = captures
        changes = 0
        max_channel = 0
        # LauncherLayout::app(0, 0): first 60-unit icon inside the catalogue,
        # beyond the 64-unit rail and its 12-unit gap.
        left, top = ui.point(95, 174)
        right, bottom = ui.point(155, 234)
        for y in range(top, bottom):
            for x in range(left, right):
                at = (y * display.width + x) * 3
                difference = max(abs(first[at + c] - last[at + c]) for c in range(3))
                changes += difference > 2
                max_channel = max(max_channel, difference)
        assert changes > 20 and max_channel > 6, (changes, max_channel)
        results['optical_pixels'] = {'changed': changes, 'max_channel': max_channel}

        settings()
        x, y, width, _ = ui.rectangle('refraction_track')
        ui.swipe((x, y), (x + width, y - 30))
        assert b'glass=100' in guest.desktop(), 'slider lost capture outside its track'
        ui.swipe((x + width, y), (x, y - 30))
        assert b'glass=0' in guest.desktop()
        ui.setting('glass.soft')
        assert b'glass=45' in guest.desktop()
        guest.screenshot(label + '-settings', ui.dimensions)
        guest.send('ui contrast', 'UI:')
        ui.setting('glass.intense')
        assert b'glass=90' in guest.desktop()
        guest.send('ui apps', 'UI:')
        time.sleep(.4)
        guest.screenshot(label + '-contrast', ui.dimensions)
        guest.send('ui controls', 'UI:')
        time.sleep(.4)
        guest.screenshot(label + '-controls', ui.dimensions)
        guest.send('status', 'GEN OS / development')
        assert b'GRAPHICS_FAILED' not in guest.output and b'FAULT' not in guest.output
        ARTIFACTS.joinpath(label + '.json').write_text(json.dumps(results, indent=2) + '\n')
        print(json.dumps(results, indent=2), flush=True)
        print(f'PASS: {backend}, optical glass, presets, captured slider, contrast, shader switching', flush=True)
    finally:
        guest.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--graphics', choices=('virgl', 'ramfb'), default='virgl')
    parser.add_argument('--screen', default='phone-qhd')
    parser.add_argument('--gic', type=int, choices=(2, 3), default=3)
    parser.add_argument('--render-node')
    parser.add_argument('--bench', action='store_true')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK'):
        parser.error('unset GEN_OS_DISK: this test only uses a disposable session')
    run(args)
