#!/usr/bin/env python3
"""Compatibility launcher. Device-independent workflows use scripts/device.py."""
import argparse
import os
from display_profiles import arguments
from device_support.recipe import resolve_recipe
from device_support.qemu import launch


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--headless", action="store_true")
    parser.add_argument("--gic", type=int, choices=(2, 3), default=2)
    parser.add_argument("--graphics", choices=("auto", "virgl", "ramfb"), default=os.environ.get("GRAPHICS", "auto"))
    parser.add_argument("--render-node")
    arguments(parser)
    args = parser.parse_args()
    try:
        recipe = resolve_recipe("qemu-virt", f"gic{args.gic}", args.screen, args.layout)
        return launch(recipe, graphics=args.graphics, render_node=args.render_node, headless=args.headless)
    except (ValueError, RuntimeError, OSError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
