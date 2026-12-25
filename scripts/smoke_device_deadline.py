#!/usr/bin/env python3
"""Independent BSP maintenance wake contract, disposable QEMU only."""
import argparse
import os

from build_kernel import build
from smoke import Guest


def run(gic):
    features = ['device-deadline-selftest']
    build(gic, features=features, lint=True)
    guest = Guest(build(gic, features=features), f'device-deadline-gic{gic}', gic)
    try:
        guest.wait('DEVICE_DEADLINE_PASS owners=4 idle=true cancellation=true', 30)
        guest.wait('BOOT_READY', 30)
        assert b'KERNEL PANIC' not in guest.output
        print(f'PASS device maintenance deadlines GICv{gic}', flush=True)
    finally:
        guest.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic', type=int, choices=(2, 3), default=3)
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable QEMU only')
    run(args.gic)
