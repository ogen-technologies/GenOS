#!/usr/bin/env python3
"""Historical legacy-recents-v1 GPU pixel comparison on preserved kernels.

The current continuity UI intentionally changes these images and is rejected.

Uses real embedded apps in disposable sessions. Captures run separately from
performance measurements. Only the clock/header, gesture hint and empty Notes
caret are excluded; the app backgrounds, keyboard and previews are compared.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import tempfile
import time

from benchmark_core import snapshot
from build_kernel import build
from compare_composition import difference, stable_region
from device_support.catalog import identifier
from display_profiles import resolve
from graphics_backend import guest_failed, resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi


def scenes(guest, ui):
    guest.send('unlock', 'OK')
    state = guest.desktop()
    if b'overview=' not in state or b'recent_count=' not in state:
        raise RuntimeError('legacy-recents-v1 requires preserved pre-continuity kernels; '
                           'the current UI needs its reviewed continuity-v1 reference')
    guest.send('ui motion', 'UI:')
    for app, point in [('phone', (78, 298)), ('contacts', (186, 298)),
                       ('camera', (294, 190)), ('messages', (294, 298)),
                       ('atlas', (186, 190)), ('notes', (402, 190))]:
        guest.send('ui apps', 'UI: Applications')
        time.sleep(.3)
        ui.click(*point, f'NATIVE_APP os.{app}: Exit(0)')
        yield app
    ui.click(180, 280)
    yield 'notes-keyboard'
    ui.click(447, ui.height - 274)
    guest.send('ui controls', 'UI:')
    yield 'controls'
    guest.send('ui apps', 'UI: Applications')
    ui.click(402, 190, 'NATIVE_APP os.notes: Exit(0)')
    guest.send('ui recents', 'UI:')
    yield 'recents'
    guest.send('ui home', 'UI: Home')
    ui.click(442, 30, 'UI: Settings')
    yield 'settings'
    ui.privacy_settings()
    yield 'privacy'
    guest.send('ui recents', 'UI:')
    yield 'settings-recents'


def pixels(rgb, ui, name):
    if name != 'notes-keyboard':
        return stable_region(rgb, ui, name, None)
    # Empty editor caret: x=42..44, y=254..282, plus a filtering guard.
    # Its blink follows guest monotonic time, independently of the fixed RTC.
    width = ui.dimensions[0]
    top, bottom = ui.point(0, 70)[1], ui.point(0, ui.height - 48)[1]
    left, y0 = ui.point(40, 252)
    right, y1 = ui.point(46, 286)
    out = bytearray()
    for y in range(top, bottom):
        row = y * width * 3
        if y0 <= y < y1:
            out.extend(rgb[row:row + left * 3])
            out.extend(rgb[row + right * 3:row + width * 3])
        else:
            out.extend(rgb[row:row + width * 3])
    return out


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics('virgl', args.render_node)
    prefix = f'composition-{args.label}-{display.size}-gic{args.gic}'
    report = {'trace_contract': 'legacy-recents-v1', 'screen': display.size, 'kernel_sha256': {}, 'scenes': {},
              'excluded': 'clock/header, bottom gesture hint, empty Notes caret at x=40..46 y=252..286'}
    captures = {}
    with tempfile.TemporaryDirectory(prefix='ogen-window-composition-') as temporary:
        folder = Path(temporary)
        baseline = snapshot(args.baseline, folder / 'baseline', display, args.gic)
        candidate = snapshot(args.candidate or build(args.gic, screen=args.screen), folder / 'candidate', display, args.gic)
        for name, kernel in [('baseline', baseline), ('candidate', candidate)]:
            report['kernel_sha256'][name] = hashlib.sha256(kernel.read_bytes()).hexdigest()
            guest = Guest(kernel, prefix + '-' + name, args.gic, graphics=backend,
                          rendernode=node, clock_start='2026-01-01T12:00:00')
            try:
                guest.wait('BOOT_READY', 30)
                guest.wait('gen> ')
                ui = GuestUi(guest, display)
                for scene in scenes(guest, ui):
                    time.sleep(.5)
                    rgb = guest.screenshot(f'{prefix}-{name}-{scene}', ui.dimensions)
                    image = pixels(rgb, ui, scene)
                    if name == 'baseline':
                        captures[scene] = image
                    else:
                        result = difference(captures.pop(scene), image)
                        report['scenes'][scene] = result
                        print(scene, json.dumps(result), flush=True)
                assert not guest_failed(guest.output), guest.output[-2000:]
            finally:
                guest.close()
    destination = ARTIFACTS / (prefix + '.json')
    destination.write_text(json.dumps(report, indent=2) + '\n')
    assert all(r['max_channel'] <= 2 for r in report['scenes'].values()), str(destination)
    print('PASS: native windows, keyboard, controls, recents and Settings within 2/255', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--baseline', type=Path, required=True)
    parser.add_argument('--candidate', type=Path, help='verified immutable image; otherwise build the current tree')
    parser.add_argument('--label', type=identifier, default='window-base')
    parser.add_argument('--screen', default='phone-qhd')
    parser.add_argument('--gic', type=int, choices=(2, 3), default=3)
    parser.add_argument('--render-node')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: comparisons use disposable sessions')
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)
