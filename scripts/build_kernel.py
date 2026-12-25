#!/usr/bin/env python3
"""Compatibility entry point for existing QEMU tests; builds use device_support."""
import argparse
import subprocess  # Existing callers may mock the shared subprocess boundary.
from display_profiles import DEFAULT, arguments
from device_support.catalog import load
from device_support.recipe import resolve_recipe
from device_support.build import build as build_device

FEATURES = (*load().kernel.test_features, "qemu-tablet-display")


def build(gic=2, features=(), lint=False, *, screen=None, layout="adaptive"):
    if gic not in (2, 3) or any(feature not in FEATURES for feature in features):
        raise ValueError("unsupported build configuration")
    if "qemu-tablet-display" in features:
        if screen is not None:
            raise ValueError("use either --screen or the legacy tablet alias")
        screen = "800x1280"
    features = set(features) - {"qemu-tablet-display"}
    recipe = resolve_recipe("qemu-virt", f"gic{gic}", screen or "480x800", layout, features)
    return build_device(recipe, lint)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gic", type=int, choices=(2, 3), default=2)
    parser.add_argument("--features", choices=FEATURES, nargs="*", default=[])
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--lint", action="store_true")
    mode.add_argument("--check", action="store_true", help="ELF verification is now mandatory on every build")
    arguments(parser)
    parser.set_defaults(screen=None)
    args = parser.parse_args()
    try:
        screen = args.screen if "qemu-tablet-display" in args.features else args.screen or DEFAULT
        print(build(args.gic, args.features, args.lint, screen=screen, layout=args.layout))
    except ValueError as error:
        parser.error(str(error))
