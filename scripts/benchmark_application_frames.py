#!/usr/bin/env python3
"""Compare real native-window rendering using keyboard shifts, without app I/O.

The Notes app is opened through EL0. Shift toggles then redraw its window and
keyboard without changing private data. Timing excludes captures; comparisons
alternate immutable kernel snapshots on the same GPU at unchanged quality.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
from statistics import median
import tempfile
import time

from benchmark_core import snapshot, open_temporary_session
from build_kernel import build
from display_profiles import resolve
from graphics_backend import guest_failed, resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_graphics import statistics


def measure(kernel, label, display, gic, backend, node):
    guest = Guest(kernel, label, gic, graphics=backend, rendernode=node)
    try:
        open_temporary_session(guest)
        guest.send('ui apps', 'UI: Applications')
        ui = GuestUi(guest, display)
        time.sleep(.4)
        ui.click(402, 190, 'NATIVE_APP os.notes: Exit(0)')
        ui.click(180, 280)
        time.sleep(.5)
        initial = statistics(guest)
        assert initial['quality'] == 'High' and initial['target_hz'] == 120, initial
        guest.send('ui stats-reset', 'GRAPHICS_STATS_RESET')
        start = len(guest.output)
        for _ in range(16):
            guest.pointer(*ui.point(38, ui.height - 111), True, ui.dimensions, delay=.03)
            guest.pointer(*ui.point(38, ui.height - 111), False, ui.dimensions, delay=.12)
        time.sleep(.25)
        result = statistics(guest)
        assert result['quality'] == 'High' and result['target_hz'] == 120, result
        assert result['submitted'] >= 16, result
        assert b'NATIVE_APP ' not in guest.output[start:], 'Shift must not call the app'
        assert not guest_failed(guest.output), guest.output[-2000:]
        return result
    finally:
        guest.close()


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics('virgl', args.render_node)
    with tempfile.TemporaryDirectory(prefix='ogen-window-benchmark-') as temporary:
        folder = Path(temporary)
        baseline = snapshot(args.baseline, folder / 'baseline', display, args.gic)
        candidate = snapshot(build(args.gic, screen=args.screen), folder / 'candidate', display, args.gic)
        kernels = {'baseline': baseline, 'candidate': candidate}
        results = {key: [] for key in kernels}
        identities = {key: hashlib.sha256(path.read_bytes()).hexdigest() for key, path in kernels.items()}
        for sample in range(args.samples):
            order = ('baseline', 'candidate') if sample % 2 == 0 else ('candidate', 'baseline')
            for name in order:
                result = measure(kernels[name], f'window-base-{name}-{sample}', display,
                                 args.gic, backend, node)
                results[name].append(result)
                print(name, sample + 1, 'prepare_us=', result['prepare_mean_us'],
                      'encode_us=', result['encode_mean_us'], 'submitted=', result['submitted'], flush=True)
        metrics = ('prepare_mean_us', 'encode_mean_us', 'submit_mean_us', 'transfer_mean_us',
                   'input_p95_upper_us', 'completion_p95_upper_us')
        medians = {name: {metric: median(sample[metric] for sample in values) for metric in metrics}
                   for name, values in results.items()}
        report = {'screen': display.size, 'gic': args.gic, 'backend': backend, 'render_node': node,
                  'measurement': 'native Notes window, 16 keyboard Shift taps; High quality, 120 Hz target; presentation unknown',
                  'kernel_sha256': identities, 'samples': results, 'median': medians}
        output = ARTIFACTS / f'window-base-{display.size}-gic{args.gic}.json'
        output.write_text(json.dumps(report, indent=2) + '\n')
        print(json.dumps(medians, indent=2), flush=True)
        print(output, flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--baseline', type=Path, required=True)
    parser.add_argument('--screen', default='phone-qhd')
    parser.add_argument('--gic', type=int, choices=(2, 3), default=3)
    parser.add_argument('--samples', type=int, choices=range(1, 6), default=3)
    parser.add_argument('--render-node')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: measurements use disposable sessions')
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)
