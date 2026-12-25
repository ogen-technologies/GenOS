#!/usr/bin/env python3
"""Build/run the admitted virtual PC, never physical disks or firmware."""
import argparse
import os
import subprocess

from device_support.catalog import ROOT
from device_support.recipe import resolve_recipe
from device_support.build import build
from device_support.pc import launch
from check_pc_loader import check as check_loader

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument("--headless", action="store_true")
    parser.add_argument("--dry-run", action="store_true",
                        help="show the admitted display without building or launching")
    parser.add_argument("--frontend", choices=("auto", "gtk", "gtk-gl"), default="auto",
                        help="host window presentation; auto uses a verified GTK OpenGL context")
    parser.add_argument("--screen", default="pc-fhd")
    parser.add_argument("--accel", choices=("auto", "kvm", "tcg"), default="auto",
                        help="KVM when accessible, otherwise TCG; affects the virtual PC only")
    args = parser.parse_args()
    try:
        recipe = resolve_recipe("qemu-x86-64-uefi", "default", args.screen, "desktop")
        print(recipe.display.describe(), flush=True)
        if args.dry_run:
            return 0
        if not args.no_build:
            subprocess.run(
                [os.environ.get("CARGO", "cargo"), "build", "--locked", "--offline",
                 "-p", "gen-pc-image", "-p", "gen-pc-bundle"], cwd=ROOT, check=True,
            )
            check_loader()
            build(recipe)
        return launch(recipe, headless=args.headless, acceleration=args.accel, frontend=args.frontend)
    except (ValueError, OSError, RuntimeError) as error:
        parser.error(str(error))
    except subprocess.CalledProcessError as error:
        return error.returncode


if __name__ == "__main__":
    raise SystemExit(main())
