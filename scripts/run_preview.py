#!/usr/bin/env python3
"""Use the same display selection for host previews and the ARM64 image."""
import argparse
import os
import subprocess
from display_profiles import ROOT, arguments, resolve

parser = argparse.ArgumentParser(description=__doc__)
arguments(parser)
parser.add_argument("simulator_args", nargs=argparse.REMAINDER)
args = parser.parse_args()
try:
    display = resolve(args.screen, args.layout)
except ValueError as error:
    parser.error(str(error))
extra = args.simulator_args
if extra[:1] == ["--"]:
    extra = extra[1:]
env = dict(os.environ, **display.environment())
print(display.describe(), flush=True)
raise SystemExit(subprocess.call([os.environ.get("CARGO", "cargo"), "run", "--release", "--locked", "--offline", "-p", "gen-simulator", "--", *extra], cwd=ROOT, env=env))
