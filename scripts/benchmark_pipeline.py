#!/usr/bin/env python3
"""Historical legacy-recents-v1 measurements on preserved kernels, at fixed quality.

The current continuity UI is deliberately rejected; these traces are not equivalent.

Four equally weighted workloads: launcher swipes, native Notes keyboard,
six-app recent-task scrolling and the power menu opened through touch input.
Preparation/encoding/transfer/queue timings are disjoint guest elapsed times;
they include host scheduling and are not physical display latency or CPU cycles.
No captures, app I/O, persistent disk or network are used during measurements.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
from statistics import median
import time

from benchmark_application_frames import measure as keyboard
from benchmark_core import measure as launcher, open_temporary_session
from device_support.catalog import identifier
from display_profiles import resolve, verify_image
from graphics_backend import cache_environment, guest_failed, resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_graphics import statistics


CPU_STAGES = ('prepare_per_submit_us', 'encode_mean_us', 'transfer_mean_us', 'submit_mean_us', 'accounting_mean_us')


def power(kernel, label, display, gic, backend, node):
    guest = Guest(kernel, label, gic, graphics=backend, rendernode=node)
    try:
        open_temporary_session(guest)
        ui = GuestUi(guest, display)
        guest.send('ui controls', 'UI: Home / Some(Controls)')
        time.sleep(.4)
        initial = statistics(guest)
        assert initial['quality'] == 'High' and initial['target_hz'] == 120, initial
        guest.send('ui stats-reset', 'GRAPHICS_STATS_RESET')
        for cycle in range(2):
            if cycle:
                guest.send('ui controls', 'UI: Home / Some(Controls)')
                time.sleep(.28)
            ui.click(420, 106, 'POWER_MENU: Some(Menu)')
            ui.click(240, ui.height - 72, 'POWER_MENU: None')
        result = statistics(guest)
        assert result['quality'] == 'High' and result['target_hz'] == 120, result
        assert result['elapsed_us'] < 2_800_000, result
        assert result['submitted'] > 0 and result['completed'] >= result['submitted'] - 2, result
        result['backdrop_blurs_delta'] = result['backdrop_blurs'] - initial['backdrop_blurs']
        assert b'locked=false' in guest.status()
        assert not guest_failed(guest.output), guest.output[-2000:]
        return result
    finally:
        guest.close()


def recents(kernel, label, display, gic, backend, node):
    guest = Guest(kernel, label, gic, graphics=backend, rendernode=node)
    try:
        open_temporary_session(guest)
        # Preparing six EL0 apps is outside timing. Avoid overlapping their
        # cold start with window animations, then restore normal motion before
        # opening the measured overview. Security deadlines stay unchanged.
        guest.send('ui motion', 'UI:')
        ui = GuestUi(guest, display)
        for app, point in [('phone', (78, 298)), ('contacts', (186, 298)),
                           ('camera', (294, 190)), ('messages', (294, 298)),
                           ('notes', (402, 190)), ('atlas', (186, 190))]:
            guest.send('ui apps', 'UI: Applications')
            time.sleep(.4)
            ui.click(*point, f'NATIVE_APP os.{app}: Exit(0)')
        guest.send('ui motion', 'UI:')
        guest.send('ui recents', 'UI:')
        time.sleep(.5)
        assert b'recent_count=6' in guest.desktop()
        initial = statistics(guest)
        assert initial['quality'] == 'High' and initial['target_hz'] == 120, initial
        guest.send('ui stats-reset', 'GRAPHICS_STATS_RESET')
        y = ui.height // 2
        for forward in (True, False, True, False):
            xs = [450, 345, 240, 135, 30] if forward else [30, 135, 240, 345, 450]
            guest.pointer(*ui.point(xs[0], y), True, ui.dimensions, delay=.02)
            for x in xs[1:]:
                guest.pointer(*ui.point(x, y), dimensions=ui.dimensions, delay=.025)
            guest.pointer(*ui.point(xs[-1], y), False, ui.dimensions, delay=.02)
            time.sleep(.2)
        result = statistics(guest)
        assert result['quality'] == 'High' and result['target_hz'] == 120, result
        assert result['elapsed_us'] < 2_800_000, result
        assert result['submitted'] > 0 and result['completed'] >= result['submitted'] - 2, result
        assert b'overview=true' in guest.desktop()
        assert b'recent_count=6' in guest.desktop()
        assert not guest_failed(guest.output), guest.output[-2000:]
        return result
    finally:
        guest.close()


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics('virgl', args.render_node)
    os.environ.update({k: v for k, v in cache_environment().items() if k.startswith('MESA_')})
    kernels = {'baseline': args.baseline}
    if args.candidate:
        kernels['candidate'] = args.candidate
    for path in kernels.values():
        verify_image(path, display, args.gic)
    identities = {name: hashlib.sha256(path.read_bytes()).hexdigest() for name, path in kernels.items()}
    # Validate the old route before recording any sample. A removed command
    # must never silently turn a historical Recents workload into Home.
    for name, path in kernels.items():
        guest = Guest(path, f'pipeline-{args.label}-{name}-legacy-contract', args.gic,
                      graphics=backend, rendernode=node)
        try:
            open_temporary_session(guest)
            state = guest.desktop()
            if b'overview=' not in state or b'recent_count=' not in state:
                raise RuntimeError('legacy-recents-v1 requires a preserved pre-continuity kernel; '
                                   'use the distinct continuity-v1 traces for the current UI')
        finally:
            guest.close()
    results = {scenario: {name: [] for name in kernels} for scenario in args.scenarios}
    for scenario, versions in results.items():
        for sample in range(args.samples):
            order = list(kernels) if sample % 2 == 0 else list(reversed(kernels))
            for name in order:
                label = f'pipeline-{args.label}-{scenario}-{name}-{sample}'
                if scenario == 'launcher':
                    result = launcher(kernels[name], label, args.gic, backend, node, 2)
                else:
                    measure = {'keyboard': keyboard, 'recents': recents, 'power': power}[scenario]
                    result = measure(kernels[name], label, display, args.gic, backend, node)
                result['cpu_work_mean_us'] = sum(result[m] for m in CPU_STAGES)
                # Old frozen kernels do not measure post-submit commit. Keep
                # the new counter visible, but never treat its absent baseline
                # value as a comparable zero-cost operation.
                result['common_stages_mean_us'] = sum(result[m] for m in CPU_STAGES[:-1])
                versions[name].append(result)
                print(scenario, name, sample + 1, 'CPU us/frame=', result['cpu_work_mean_us'],
                      'prepare=', result['prepare_mean_us'], 'encode=', result['encode_mean_us'],
                      'frames=', result['submitted'], flush=True)
    metrics = (*CPU_STAGES, 'cpu_work_mean_us', 'common_stages_mean_us', 'submitted_per_second')
    medians = {scenario: {name: {metric: median(s[metric] for s in values) for metric in metrics}
                          for name, values in versions.items()} for scenario, versions in results.items()}
    totals = {name: sum(medians[scenario][name]['cpu_work_mean_us'] for scenario in results) / len(results)
              for name in kernels}
    common = {name: sum(medians[scenario][name]['common_stages_mean_us'] for scenario in results) / len(results)
              for name in kernels}
    report = {'trace_contract': 'legacy-recents-v1', 'screen': display.size, 'gic': args.gic, 'backend': backend, 'render_node': node,
              'quality': 'High / target 120 Hz, verified at both ends', 'presented': 'unknown',
              'setup': 'recents apps opened with reduced motion outside timing; normal motion restored before overview',
              'aggregate': 'equal-weight mean of per-scenario median guest elapsed submission work per frame',
              'limits': 'guest elapsed times include host scheduling; baseline lacks separate post-submit accounting',
              'kernel_sha256': identities, 'samples': results, 'median': medians,
              'cpu_work_mean_us': totals, 'common_stages_mean_us': common,
              'cpu_work_mean_us_note': 'legacy key: instrumented guest elapsed work, not symmetric CPU time; do not compare totals across telemetry versions'}
    if args.candidate:
        report['common_stages_reduction_percent'] = 100 * (1 - common['candidate'] / common['baseline'])
    output = ARTIFACTS / f'pipeline-{args.label}-{display.size}-gic{args.gic}.json'
    output.write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps({key: report[key] for key in ('median', 'cpu_work_mean_us')}, indent=2), flush=True)
    print(output, flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--baseline', type=Path, required=True)
    parser.add_argument('--candidate', type=Path)
    parser.add_argument('--label', type=identifier, required=True)
    parser.add_argument('--screen', default='phone-qhd')
    parser.add_argument('--gic', type=int, choices=(2, 3), default=3)
    parser.add_argument('--samples', type=int, choices=range(1, 6), default=3)
    parser.add_argument('--scenarios', nargs='+', choices=('launcher', 'keyboard', 'recents', 'power'),
                        default=('launcher', 'keyboard', 'recents', 'power'))
    parser.add_argument('--render-node')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: use disposable sessions')
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)
