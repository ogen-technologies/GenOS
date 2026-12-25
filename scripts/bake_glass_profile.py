#!/usr/bin/env python3
"""Generate the Q14 Snell/Schlick LUT for a convex glass crown, no dependencies."""
import argparse
import math
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / 'crates/graphics/src/glass.rs'


def table():
    values = []
    for i in range(129):
        t = i / 128
        # Smooth convex normal: it opens throughout the crown instead of
        # concentrating all visible bending in its outermost pixels.
        s = .98 * t * (2 - t)
        nz = math.sqrt(1 - s * s)
        eta = 1 / 1.5
        c = math.sqrt(1 - eta * eta * s * s) - eta * nz
        shift = c * s / (eta + c * nz)
        fresnel = .96 * (1 - nz) ** 5
        values.append((round(shift * 16384), round(fresnel * 16384)))
    return 'const PROFILE: [(u16, u16); 129] = [\n' + ''.join(
        f'    ({a}, {b}),\n' for a, b in values) + '];'


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    current = TARGET.read_text()
    updated, count = re.subn(r'const PROFILE: \[\(u16, u16\); 129\] = \[.*?\];',
                            lambda _: table(), current, count=1, flags=re.S)
    assert count == 1, 'profile declaration missing'
    if args.check:
        assert updated == current, 'optical LUT is stale; run scripts/bake_glass_profile.py'
    else:
        TARGET.write_text(updated)
