#!/usr/bin/env python3
"""Compare real GPU pixels, including stationary mid-swipes, across two kernels.

No external image dependency or image baselines checked into the repository.
Both kernels are verified and pinned before use; raw captures are deleted.
The header, transient bottom gesture hint and changing uptime digits are excluded.
"""
import argparse
import ast
from functools import lru_cache
import hashlib
import json
import os
from pathlib import Path
import re
import tempfile
import time

from benchmark_core import snapshot, open_temporary_session
from build_kernel import build
from device_support.catalog import identifier
from display_profiles import resolve
from graphics_backend import guest_failed, resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi


def difference(before, after):
    if len(before) != len(after) or not before:
        raise ValueError("incompatible pixel regions")
    histogram = [0] * 256
    for a, b in zip(before, after):
        histogram[abs(a - b)] += 1
    return {"channels": len(before), "changed_over_2": sum(histogram[3:]),
            "max_channel": max(i for i, count in enumerate(histogram) if count),
            "mean_channel": sum(i * count for i, count in enumerate(histogram)) / len(before)}


@lru_cache(maxsize=1)
def uptime_glyphs():
    """Read the renderer's actual Heading metrics; exclude digits, not a card."""
    atlas = (Path(__file__).resolve().parent.parent / 'crates/ui/assets/type.rs').read_text()

    def table(name):
        match = re.search(r'pub const ' + name + r':[^=]+=\s*&\[(.*?)\];', atlas, re.S)
        if match is None:
            raise ValueError('missing font atlas table: ' + name)
        return ast.literal_eval('[' + match[1] + ']')

    characters, glyphs = table('CHARACTERS'), table('GLYPHS')
    heading = 5 * len(characters)
    digits = [glyphs[heading + characters.index(ord(c))][1:] for c in '0123456789']
    if any(glyph != digits[0] for glyph in digits):
        raise ValueError('uptime mask requires the current tabular digit geometry')
    return digits[0], glyphs[heading + characters.index(ord(':'))][1:]


def uptime_boxes(shift):
    # LauncherLayout::widget(0): (12,174,190,148). views::widgets places
    # Heading at (+18,+46); launcher_composition translates the 392-wide
    # content independently from the rail. Mirror its integer Q10 projection.
    progress = 1024 if shift is None else min(1024, max(0, (shift * 1024 + 479) // 480))
    # Rust truncates a negative integer quotient towards zero.
    offset = -((1024 - progress) * 392 // 1024)
    digit, colon = uptime_glyphs()
    cursor, boxes = 0, []
    for character in '00:00':
        width, height, left, top, advance = colon if character == ':' else digit
        if character != ':':
            x, y = 30 + cursor // 64 + left + offset, 220 + top
            # One logical unit admits bilinear/input rounding, clipped to the
            # actual content viewport. The colon, card and label stay tested.
            x0, x1 = max(12, x - 1), min(404, x + width + 1)
            if x0 < x1:
                boxes.append((x0, y - 1, x1, y + height + 1))
        cursor += advance
    return boxes


def stable_region(rgb, ui, scene, shift):
    width = ui.dimensions[0]
    top, bottom = ui.point(0, 70)[1], ui.point(0, ui.height - 48)[1]
    if scene != "widgets":
        return rgb[top * width * 3:bottom * width * 3]
    # RTC is fixed; monotonic uptime intentionally continues. Capture is
    # bounded below 100 minutes, so the native metric remains exactly mm:ss.
    boxes = [(*ui.point(x0, y0), *ui.point(x1, y1))
             for x0, y0, x1, y1 in uptime_boxes(shift)]
    pixels = bytearray()
    for y in range(top, bottom):
        row = y * width * 3
        cursor = 0
        for left, y0, right, y1 in boxes:
            if y0 <= y < y1:
                pixels.extend(rgb[row + cursor * 3:row + max(cursor, left) * 3])
                cursor = max(cursor, right)
        pixels.extend(rgb[row + cursor * 3:row + width * 3])
    return pixels


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics("virgl", args.render_node)
    label = f"composition-{args.label}" if args.label else "composition"
    prefix = f"{label}-{display.size}-gic{args.gic}"
    report, captures = {"screen": display.size, "kernel_sha256": {}, "scenes": {},
                        "excluded": "header, bottom hint, uptime digits in widget 0"}, {}
    scenes = [(name, None) for name in ("home", "widgets", "apps", "privacy", "controls", "search")]
    scenes += [("apps", shift) for shift in (-80, -200, -340)]
    scenes += [("widgets", shift) for shift in (80, 200, 340)]
    with tempfile.TemporaryDirectory(prefix="ogen-composition-") as temporary:
        directory = Path(temporary)
        baseline = snapshot(args.baseline, directory / "baseline", display, args.gic)
        candidate = snapshot(build(args.gic, screen=args.screen), directory / "candidate", display, args.gic)
        for key, kernel in (("baseline", baseline), ("candidate", candidate)):
            report["kernel_sha256"][key] = hashlib.sha256(kernel.read_bytes()).hexdigest()
            guest = Guest(kernel, prefix + "-" + key, args.gic, graphics=backend,
                          rendernode=node, clock_start="2026-01-01T12:00:00")
            try:
                open_temporary_session(guest)
                guest.send("ui motion", "UI:")
                ui = GuestUi(guest, display)
                for scene, shift in scenes:
                    name = scene if shift is None else f"{scene}-{abs(shift)}"
                    guest.send("ui home", "UI: Home / None / search=false")
                    if shift is None:
                        expected = {
                            'home': 'Home / None / search=false',
                            'widgets': 'Widgets / None / search=false',
                            'apps': 'Applications / None / search=false',
                            'privacy': 'Privacy / None / search=false',
                            'controls': 'Home / Some(Controls) / search=false',
                            'search': 'Home / None / search=true',
                        }[scene]
                        guest.send("ui " + scene, "UI: " + expected)
                    else:
                        start = 420 if shift < 0 else 60
                        guest.pointer(*ui.point(start, 400), True, ui.dimensions)
                        guest.pointer(*ui.point(start + shift, 400), dimensions=ui.dimensions)
                    time.sleep(.4)
                    if scene == 'widgets':
                        uptime = re.search(rb'uptime=(\d+)s', guest.status())
                        assert uptime and int(uptime[1]) < 6000, 'uptime mask requires mm:ss'
                    rgb = guest.screenshot(f"{prefix}-{key}-{name}", ui.dimensions)
                    pixels = stable_region(rgb, ui, scene, shift)
                    if key == "baseline":
                        assert pixels not in captures.values(), 'Scene did not change: ' + name
                        captures[name] = pixels
                    else:
                        result = difference(captures.pop(name), pixels)
                        report["scenes"][name] = result
                        print(name, json.dumps(result), flush=True)
                    if shift is not None:
                        guest.pointer(*ui.point(start + shift, 400), False, ui.dimensions)
                assert not guest_failed(guest.output), guest.output[-2000:]
            finally:
                guest.close()
    destination = ARTIFACTS / (prefix + ".json")
    destination.write_text(json.dumps(report, indent=2) + "\n")
    assert all(r["max_channel"] <= 2 for r in report["scenes"].values()), str(destination)
    print("PASS: all stable regions and intermediate swipe positions within 2/255", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--screen", default="phone-qhd")
    parser.add_argument("--gic", type=int, choices=(2, 3), default=3)
    parser.add_argument("--render-node")
    parser.add_argument("--label", type=identifier, help="keep this comparison's captures and report separate")
    args = parser.parse_args()
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK and GEN_OS_NETWORK: this test uses disposable sessions")
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)
