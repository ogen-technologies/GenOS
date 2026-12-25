#!/usr/bin/env python3
"""Inline home search: actual taps, keyboard, overlays and page gestures."""
import argparse
import os
import time

from build_kernel import build
from display_profiles import resolve
from graphics_backend import resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_launcher_space import edge, settled


def header_and_search_edges(ui, center):
    guest = ui.guest
    start = len(guest.output)
    for point in [(30, 30), (65, 30), (120, 30), (205, 30)]:
        ui.click(*point)
    # A short touch with vertical jitter must not briefly reveal the shade.
    guest.pointer(*ui.point(120, 30), True, ui.dimensions)
    guest.pointer(*ui.point(122, 42), dimensions=ui.dimensions)
    guest.pointer(*ui.point(122, 42), False, ui.dimensions)
    ui.swipe((80, 20), (420, 100))  # Horizontal diagonal, not a downward pull.
    guest.send('ui stats', 'UI_STATS')
    assert b'Some(Controls)' not in guest.output[start:], 'a tap/jitter opened the shade'
    # LauncherLayout's 224x64 search control, including captured release drift
    # outside its edge. The second tap can arrive while SearchLayout expands.
    for dx, dy in [(104, 0), (-104, 0), (0, 24), (0, -24),
                   (92, 20), (-92, 20), (92, -20), (-92, -20)]:
        drift_x = 12 * ((dx > 0) - (dx < 0))
        drift_y = 12 * ((dy > 0) - (dy < 0))
        guest.cursor = len(guest.output)
        for _ in range(2):
            guest.pointer(*ui.point(240 + dx, center + dy), True, ui.dimensions, delay=.04)
            guest.pointer(*ui.point(240 + dx + drift_x, center + dy + drift_y),
                          False, ui.dimensions, delay=.04)
        guest.wait('UI: Home / None / search=true')
        settled(guest, screen='Home', search_active=True)
        time.sleep(.5)  # Finish the morph before using the input's close icon.
        ui.click(414, center, 'UI: Home / None / search=false')


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics(args.graphics, args.render_node)
    label = f"search-inline-{backend}-{display.width}x{display.height}-gic{args.gic}"
    guest = Guest(build(args.gic, screen=args.screen), label, args.gic,
                  graphics=backend, rendernode=node)
    try:
        guest.wait("BOOT_READY", timeout=30)
        guest.wait("gen> ")
        guest.send("unlock","OK")
        ui = GuestUi(guest, display)
        center = ui.height // 2
        ui.capture(label + "-idle")
        header_and_search_edges(ui, center)
        # No pause between taps: opening is direct and retains its current pose.
        guest.cursor = len(guest.output)
        for _ in range(2):
            guest.pointer(*ui.point(240, center), True, ui.dimensions, delay=.04)
            guest.pointer(*ui.point(240, center), False, ui.dimensions, delay=.04)
        guest.wait("UI: Home / None / search=true")
        ui.capture(label + "-empty")
        for char in "notes":
            guest.type_character(char)
            time.sleep(.06)
        ui.capture(label + "-results")
        # A drag inside the field must not start a horizontal page gesture.
        ui.swipe((300, center), (60, center))
        settled(guest, screen='Home', modal='None', search_active=True)
        ui.swipe((120, 30), (120, 230), "Some(Controls)")
        ui.click(240, ui.height - 48)
        settled(guest, screen='Home', modal='None', search_active=True)
        ui.click(447, ui.height - 274)  # Hide the keyboard.
        hidden = guest.screenshot(label + '-keyboard-hidden', ui.dimensions)
        ui.click(170, center)          # Reopen it at the same field position.
        focused = guest.screenshot(label + '-keyboard-focused', ui.dimensions)
        top = ui.point(0, ui.height - 300)[1] * ui.dimensions[0] * 3
        assert hidden[top:] != focused[top:], 'refocusing must restore the actual keyboard'
        ui.capture(label + "-restored")
        ui.click(414, center, "UI: Home / None / search=false")
        ui.capture(label + "-closed")
        ui.swipe((420, center), (60, center), "UI: Applications")
        ui.swipe((60, center), (420, center), "UI: Home")
        ui.click(240,center)
        settled(guest, screen='Home', search_active=True)
        # Re-enter the query explicitly: this trace does not depend on a
        # previous search session being retained after an explicit close.
        ui.click(396, ui.height - 274)
        for char in 'notes':
            guest.type_character(char)
            time.sleep(.06)
        ui.click(240, 267, 'NATIVE_APP os.notes: Exit(0)')
        edge(ui)
        settled(guest, screen='Home', modal='None', search_active=True)
        assert b"KERNEL PANIC" not in guest.output and b"GRAPHICS_FAILED" not in guest.output
        assert b"SEARCH: external" not in guest.output, "local typing must not submit to a provider"
        print(f"PASS {label}: inert header taps, search edges with release drift, local results, control swipe, keyboard refocus, page swipe and native return", flush=True)
    finally:
        guest.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gic", type=int, choices=(2, 3), default=3)
    parser.add_argument("--screen", default="phone-qhd")
    parser.add_argument("--graphics", choices=("auto", "ramfb", "virgl"), default="auto")
    parser.add_argument("--render-node")
    args = parser.parse_args()
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK and GEN_OS_NETWORK: disposable local session only")
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)
