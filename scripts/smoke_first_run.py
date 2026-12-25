#!/usr/bin/env python3
"""Real v7 first-run UI, interruption, recovery confirmation and persistent reboot.

Only disposable disks are opened. The recovery suffix is consumed in memory;
no recovery screen or key is retained in captures or logs.
"""
import os
import argparse
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time
from build_kernel import build
from qemu_common import ROOT
from smoke import Guest


def key(guest, value):
    guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': value}], 'hold-time': 20})
    time.sleep(.08)


def next_page(guest):
    key(guest, 'ret')
    time.sleep(.32)


def pattern(guest, *, wrong=False):
    guest.pointer(128,560 if wrong else 336,True)
    # Coalesced reports cross intermediate points, like a fast real gesture.
    for point in ([(352,560),(352,448),(128,448)] if wrong else [(352,336),(352,448),(128,448)]):
        guest.pointer(*point)
    guest.pointer(128,448,False)


def credential(guest, unlock=False):
    if unlock:
        next_page(guest)
    pattern(guest)


def run():
    if os.environ.get('GEN_OS_DISK'):
        raise SystemExit('Unset GEN_OS_DISK: this test only uses disposable images')
    kernel = build(2)
    subprocess.run(['cargo', 'build', '--locked', '--offline', '-p', 'gen-app-tool', '--example', 'setup_probe'], cwd=ROOT, check=True)
    with tempfile.TemporaryDirectory(prefix='ogen-first-run-') as directory:
        folder = Path(directory)
        disk = folder / 'system.img'
        with disk.open('xb') as file:
            os.fchmod(file.fileno(), 0o600)
            file.truncate(64 * 1024 * 1024)
        os.environ['GEN_OS_DISK'] = str(disk)
        guest = None
        try:
            guest = Guest(kernel, 'setup-v7-create')
            guest.wait('BOOT_READY', 30)
            guest.wait('SYSTEM_STATE: FirstRun', 45)
            time.sleep(.4)
            for _ in range(4):
                next_page(guest)
            next_page(guest)
            guest.screenshot('setup-v7-pattern-grid')
            credential(guest)
            time.sleep(.4)
            credential(guest)
            guest.wait('SYSTEM_STATE: Resume', 60)
            time.sleep(.5)
            guest.key('f12', 'DEVICE_SCREEN: Off')
            guest.close()
            guest = None
            snapshot = folder / 'setup-snapshot.img'
            shutil.copyfile(disk, snapshot)
            suffix = subprocess.check_output([ROOT / 'target/debug/examples/setup_probe', snapshot], cwd=ROOT)
            snapshot.unlink()
            assert re.fullmatch(b'[0-9a-f]{6}', suffix), 'invalid recovery fixture'
            guest = Guest(kernel, 'setup-v7-resume')
            guest.wait('BOOT_READY', 30)
            guest.wait('SYSTEM_STATE: Locked', 45)
            credential(guest, unlock=True)
            guest.wait('SYSTEM_STATE: Resume', 60)
            time.sleep(.5)
            next_page(guest)
            for digit in suffix:
                index = int(chr(digit), 16)
                guest.click(96 + index % 4 * 96, 577 + index // 4 * 56)
            suffix = b''
            next_page(guest)
            time.sleep(.3)
            next_page(guest)
            guest.wait('SYSTEM_STATE: Ready', 60)
            assert b'locked=false' in guest.status()
            guest.close()
            guest = Guest(kernel, 'setup-v7-reboot')
            guest.wait('BOOT_READY', 30)
            guest.wait('SYSTEM_STATE: Locked', 45)
            # A real failed KDF returns the anonymous loader to an empty
            # grid. No submitted trace or recovery key is captured.
            next_page(guest)
            pattern(guest, wrong=True)
            guest.wait('SERVICE_JOB begin=unlock', 15)
            guest.screenshot('lock-pattern-v7-checking')
            guest.wait('SYSTEM REQUEST refused: Authentication', 60)
            state = guest.desktop()
            assert b'device_screen=Challenge' in state, state
            assert b'locked=true' in guest.status()
            time.sleep(.35)
            guest.screenshot('lock-pattern-v7-rejected')
            time.sleep(2.2)  # Supervisor-owned first-failure deadline.
            credential(guest, unlock=True)
            guest.wait('SYSTEM_STATE: Ready', 60)
            assert b'locked=false' in guest.status()
            assert b'KERNEL PANIC' not in guest.output and b'GRAPHICS_FAILED' not in guest.output
            print('PASS: pattern, native v7 creation, power interruption, resumed recovery, guest finalization and encrypted reboot')
        finally:
            if guest:
                guest.close()
            os.environ.pop('GEN_OS_DISK', None)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.parse_args()
    run()
