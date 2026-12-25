#!/usr/bin/env python3
"""ABI4 signed SVG resources: actual ARM64 app, raster jobs, pause/resume and lock."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from build_kernel import build
from qemu_common import ROOT, TARGET
from smoke import Guest, ARTIFACTS
from smoke_apps import tool, unlock, counter, PASSWORD


def crop(rgb):
    # Node (208,40,64,64) plus the native 128 px application inset.
    return b''.join(rgb[y * 480 * 3 + 208 * 3:y * 480 * 3 + 272 * 3]
                    for y in range(168, 232))


def run(gic, graphics):
    kernel = build(gic)
    subprocess.run(['cargo', 'build', '--offline', '--locked', '-p', 'gen-app-tool'],
                   cwd=ROOT, check=True)
    subprocess.run(['cargo', 'build', '--offline', '--locked', '--release', '--target',
                    TARGET, '--target-dir', 'target/user', '-p', 'gen-user-counter',
                    '--features', 'vectors'], cwd=ROOT, check=True)
    with tempfile.TemporaryDirectory(prefix='ogen-vector-smoke-') as directory:
        folder = Path(directory)
        key, recovery = folder / 'publisher.sealed', folder / 'publisher.recovery'
        package, disk = folder / 'vectors.ogenapp', folder / 'system.img'
        tool('keygen', key, recovery)
        tool('pack', ROOT / 'user/counter/manifest-vectors.json',
             ROOT / f'target/user/{TARGET}/release/gen-user-counter', key, recovery, package)
        manifest = json.loads(tool('inspect', package))
        assert manifest['abi'] == 4
        tool('provision', disk, folder / 'device.recovery', secret=PASSWORD)
        tool('install', disk, package, manifest['publisher'], secret=PASSWORD)
        os.environ['GEN_OS_DISK'] = str(disk)
        guest = None
        try:
            guest = Guest(kernel, f'vectors-{graphics}-gic{gic}', gic, graphics=graphics)
            unlock(guest)
            counter(guest)
            time.sleep(1)
            frames = []
            for index in range(3):
                frames.append(crop(guest.screenshot(f'vector-{graphics}-playing-{index}')))
                time.sleep(.3)
            assert len(set(frames)) > 1, 'animation did not reach the native viewport'
            guest.click(240, 448, 'NATIVE_APP org.ogen.counter: Exit(0)')
            time.sleep(.7)
            paused = crop(guest.screenshot(f'vector-{graphics}-paused'))
            time.sleep(.5)
            assert crop(guest.screenshot(f'vector-{graphics}-paused-later')) == paused
            guest.click(240, 448, 'NATIVE_APP org.ogen.counter: Exit(0)')
            time.sleep(.7)
            assert crop(guest.screenshot(f'vector-{graphics}-resumed')) != paused
            guest.key('f12', 'DEVICE_SCREEN: Off')
            time.sleep(.2)
            guest.screenshot(f'vector-{graphics}-locked', expect_blank=True)
            for marker in (b'KERNEL PANIC', b'GRAPHICS_FAILED', b'UNHANDLED EXCEPTION'):
                assert marker not in guest.output
            (ARTIFACTS / f'vectors-{graphics}-gic{gic}.json').write_text(json.dumps({
                'schema': 1, 'passed': True, 'abi': 4, 'graphics': graphics,
                'signed_package': True, 'animation': True, 'pause_resume': True,
                'lock_blank': True, 'native_hardware_measured': False,
            }, indent=2) + '\n')
        finally:
            if guest:
                guest.close()
            os.environ.pop('GEN_OS_DISK', None)
    print(f'PASS: ABI4 signed vectors, {graphics}, animation, pause/resume and lock')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic', type=int, choices=(2, 3), default=3)
    parser.add_argument('--graphics', choices=('ramfb', 'virgl'), default='ramfb')
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable fixtures only')
    args = parser.parse_args()
    ARTIFACTS.mkdir(exist_ok=True)
    run(args.gic, args.graphics)
