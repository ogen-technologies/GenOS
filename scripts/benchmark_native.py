#!/usr/bin/env python3
"""Compare signed-app event latency, alternating verified kernel snapshots.

Measures pointer release through the existing NATIVE_APP outcome, not display
presentation. Both versions use the same signed package and a fresh copy of the
same disposable encrypted disk. No screenshots, altered deadlines or crypto.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
from statistics import median
import subprocess
import tempfile
import time

from benchmark_core import snapshot
from build_kernel import build
from display_profiles import resolve
from graphics_backend import guest_failed, resolve_graphics
from qemu_common import ROOT, TARGET
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock


def measure(kernel, label, disk, display, gic, backend, node, candidate):
    os.environ['GEN_OS_DISK'] = str(disk)
    guest = None
    try:
        guest = Guest(kernel, label, gic, graphics=backend, rendernode=node)
        unlock(guest)
        ui = GuestUi(guest, display)

        def tap(x, y, expected_source):
            guest.cursor = len(guest.output)
            guest.pointer(*ui.point(x, y), True, ui.dimensions, delay=.02)
            started = time.perf_counter_ns()
            guest.pointer(*ui.point(x, y), False, ui.dimensions, delay=0)
            guest.wait('NATIVE_APP org.ogen.counter: Exit(0)', timeout=15)
            guest.wait('\n')
            elapsed = (time.perf_counter_ns() - started) / 1_000_000
            line = re.findall(rb'NATIVE_APP org\.ogen\.counter:[^\r\n]+', guest.output)[-1]
            if candidate:
                assert f'image={expected_source}'.encode() in line, line
            return round(elapsed, 3)

        guest.send('ui apps', 'UI: Applications')
        time.sleep(.35)
        cold = tap(402, 298, 'verified')
        time.sleep(.35)
        events = []
        for _ in range(8):
            events.append(tap(240, 448, 'resident'))
            time.sleep(.12)
        resumes = []
        for _ in range(4):
            guest.send('ui apps', 'UI: Applications')
            time.sleep(.35)
            resumes.append(tap(402, 298, 'resident'))
            time.sleep(.35)
        assert not guest_failed(guest.output), guest.output[-2000:]
        return {'cold_ms': cold, 'activate_ms': events, 'resume_ms': resumes}
    finally:
        if guest is not None:
            guest.close()
        os.environ.pop('GEN_OS_DISK', None)


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics('virgl', args.render_node)
    with tempfile.TemporaryDirectory(prefix='ogen-native-benchmark-') as temporary:
        folder = Path(temporary)
        baseline = snapshot(args.baseline, folder / 'baseline', display, args.gic)
        candidate = snapshot(build(args.gic, screen=args.screen), folder / 'candidate', display, args.gic)
        subprocess.run(['cargo', 'build', '--locked', '--offline', '-p', 'gen-app-tool'], cwd=ROOT, check=True)
        subprocess.run(['cargo', 'build', '--locked', '--offline', '--release', '--target', TARGET,
                        '--target-dir', 'target/user', '-p', 'gen-user-counter'], cwd=ROOT, check=True)
        key, recovery = folder / 'publisher.sealed', folder / 'publisher.recovery'
        package, seed = folder / 'counter.ogenapp', folder / 'seed.img'
        tool('keygen', key, recovery)
        tool('pack', ROOT / 'user/counter/manifest.json', ROOT / f'target/user/{TARGET}/release/gen-user-counter',
             key, recovery, package)
        inspected = json.loads(tool('inspect', package))
        tool('provision', seed, folder / 'device.recovery', secret=PASSWORD)
        tool('install', seed, package, inspected['publisher'], secret=PASSWORD)
        results = {'baseline': [], 'candidate': []}
        identities = {name: hashlib.sha256(path.read_bytes()).hexdigest()
                      for name, path in [('baseline', baseline), ('candidate', candidate)]}
        for i in range(args.samples):
            order = [('baseline', baseline), ('candidate', candidate)]
            if i % 2:
                order.reverse()
            for name, kernel in order:
                disk = folder / 'session.img'
                shutil.copyfile(seed, disk)
                result = measure(kernel, f'native-resident-{name}-{i}', disk, display,
                                 args.gic, backend, node, name == 'candidate')
                results[name].append(result)
                disk.unlink()
                print(name, i + 1, 'cold_ms=', result['cold_ms'],
                      'activate_median_ms=', median(result['activate_ms']),
                      'resume_median_ms=', median(result['resume_ms']), flush=True)
        medians = {name: {'cold_ms': median(s['cold_ms'] for s in values),
                          'activate_ms': median(median(s['activate_ms']) for s in values),
                          'resume_ms': median(median(s['resume_ms']) for s in values)}
                   for name, values in results.items()}
        report = {'screen': display.size, 'gic': args.gic, 'kernel_sha256': identities,
                  'measurement': 'host pointer release to native app outcome; presentation unknown',
                  'samples': results, 'median': medians}
        output = ARTIFACTS / f'native-resident-{display.size}-gic{args.gic}.json'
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
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: benchmark uses disposable sessions')
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)
