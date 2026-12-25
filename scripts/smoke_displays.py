#!/usr/bin/env python3
"""Real ARM64 boot, memory accounting, touch and captures at modern definitions."""
import argparse
import os
import re
import time

from build_kernel import build
from check_elf import check
from display_profiles import resolve
from smoke import ARTIFACTS, Guest, GuestUi


def exercise(screen, gic, layout="adaptive"):
    display = resolve(screen, layout)
    path = build(gic, screen=screen, layout=layout)
    check(path)
    label = f"display-gic{gic}-{display.key}"
    guest = Guest(path, label, gic)
    try:
        guest.wait(f"DISPLAY: {display.size}")
        guest.wait("BOOT_READY", timeout=30)
        guest.wait("gen> ")
        report = re.search(rb"DISPLAY_CONFIG[^\r\n]+", guest.output)[0].decode()
        assert f"logical=480x{display.logical_height} " in report, report
        assert f"dma_bytes={display.dma_bytes} " in report, report
        assert f"framebuffer_bytes={display.framebuffer_bytes} " in report, report
        assert f"compositor_bytes={display.compositor_bytes}" in report, report
        left, top, width, height = map(int, re.search(r"viewport=(\d+),(\d+),(\d+)x(\d+)", report).groups())
        dimensions = (display.width, display.height)
        logical_height = display.logical_height

        def point(x, y):
            return (left + (2 * x + 1) * width // 960,
                    top + (2 * y + 1) * height // (2 * logical_height))

        def click(x, y, expected=None):
            guest.click(*point(x, y), expected, dimensions)

        def swipe(start, end, expected=None, *, hold=0):
            guest.cursor = len(guest.output)
            guest.pointer(*point(*start), True, dimensions)
            for i in range(1, 5):
                x = start[0] + (end[0] - start[0]) * i // 4
                y = start[1] + (end[1] - start[1]) * i // 4
                guest.pointer(*point(x, y), None, dimensions)
            if hold:
                time.sleep(hold)
            guest.pointer(*point(*end), False, dimensions)
            if expected:
                guest.wait(expected)
            time.sleep(0.5)

        time.sleep(0.4)
        rgb = guest.screenshot(label + "-home", dimensions)
        # Letterboxing and one-pixel aspect rounding are outside the touch/UI.
        if top:
            assert rgb[:top * display.width * 3] == bytes(top * display.width * 3)
        if left:
            assert rgb[top * display.width * 3:(top * display.width + left) * 3] == bytes(left * 3)
        if left or top:
            guest.click(0, 0, dimensions=dimensions)
            assert b"locked=true" in guest.status()

        # Keep the letterbox rejection check locked, then explicitly unlock
        # this disposable session before exercising the modern launcher.
        guest.send("unlock", "OK")
        assert b"locked=false" in guest.status()
        time.sleep(.3)
        guest.screenshot(label + "-home", dimensions)
        click(240, logical_height // 2 - 16, "UI: Home / None / search=true")
        # Search delays keyboard entrance by 160 ms, then animates it. Moving
        # keys intentionally reject new presses; wait for its stable endpoint.
        time.sleep(0.35)
        for c in "notes":
            for row, letters in enumerate(["azertyuiop", "qsdfghjklm", "wxcvbn"]):
                if c in letters:
                    x = (102 if row == 2 else 10) + letters.index(c) * 46 + 23
                    click(x, logical_height - 250 + row * 56 + 27)
                    break
        if display.width in (1080, 1440):
            time.sleep(0.5)  # Let the final key preview finish its 450 ms fade.
            guest.screenshot(label + "-keyboard", dimensions)
        click(440, logical_height - 48, "NATIVE_APP os.notes: Exit(0)")
        time.sleep(.4)
        # A pause keeps the same original-parent exit as a quick gesture.
        swipe((240, logical_height - 3), (240, logical_height - 183), hold=.3)
        state = guest.desktop()
        assert b"screen=Home" in state and b"modal=None" in state and b"open_task_count=1" in state, state
        click(424, logical_height // 2)  # Close the restored search, without leaving its parent.
        time.sleep(.3)
        assert b"search_active=false" in guest.desktop()
        swipe((400, logical_height - 200), (80, logical_height - 200), "UI: Applications")
        swipe((80, logical_height - 200), (400, logical_height - 200), "UI: Home")
        swipe((80, logical_height - 200), (400, logical_height - 200), "UI: Widgets")
        if display.width == 1440:
            ui = GuestUi(guest, display)
            ui.click(*ui.widget_point(0), 'Some(WidgetEditor(Some(0)))')
            ui.click_target('widget_tags')
            ui.wait_widget_tags(0)
            for character in 'pro':
                guest.type_character(character)
                time.sleep(.04)
            guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': 'ret'}], 'hold-time': 20})
            ui.wait_widget_tags(1)
            ui.capture(label + '-widget-tags')
            ui.click_target('widget_tag_back')
            guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': 'esc'}], 'hold-time': 20})
            time.sleep(.4)
            state = guest.desktop()
            assert b'screen=Widgets' in state and b'modal=None' in state, state
        if display.width == 1080:
            guest.screenshot(label + "-widgets", dimensions)
        swipe((120, 30), (120, logical_height - 40), "Some(Controls)")
        if display.width == 1080:
            guest.screenshot(label + "-controls", dimensions)
        swipe((240, logical_height - 12), (240, logical_height - 220))
        assert b"modal=None" in guest.desktop(), "Controls must close through the upward gesture"
        click(442, 30, "UI: Settings")
        GuestUi(guest, display).privacy_settings()
        click(200, 190, "UI_PRIVACY: System")
        click(410, 190, "OK")
        assert b"locked=true" in guest.status(), "touch/policy transform mismatch"
        guest.send("lock", "OK")
        guest.send("ui stats", "UI_STATS")
        stats = re.findall(rb"UI_STATS[^\r\n]+", guest.output)[-1].decode()
        assert "FAULT" not in guest.output.decode() and b"KERNEL PANIC" not in guest.output
        print(f"PASS {label}: {report}\n{stats}", flush=True)
    finally:
        guest.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gic", type=int, choices=(2, 3), default=2)
    parser.add_argument("--screens", nargs="+", default=["dev", "tablet", "phone-hd", "phone-fhd", "phone-qhd", "1200x2600", "portrait-4k", "1600x4000"])
    parser.add_argument("--layout", choices=("adaptive", "classic"), default="adaptive")
    args = parser.parse_args()
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK and GEN_OS_NETWORK: use disposable local sessions")
    ARTIFACTS.mkdir(exist_ok=True)
    for screen in args.screens:
        exercise(screen, args.gic, args.layout)
