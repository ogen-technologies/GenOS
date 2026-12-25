#!/usr/bin/env python3
"""Native Studio through real QMP input, exclusively on a disposable vault.

Uses a prebuilt source-bound kernel; never compiles or flashes a kernel. Public
node rectangles locate controls and passive canvas content without exposing
text, values, credentials or a privileged editor-action injection channel.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time

from device_support.artifacts import verify_image
from device_support.catalog import ROOT
from device_support.pc import existing_prepared
from device_support.qemu import recipe_for_image
from device_support.recipe import resolve_recipe
from display_profiles import resolve
from ppm_to_png import convert, read_ppm
from smoke import Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock
from smoke_launcher_space import close_task, edge, key
from smoke_lock import password
from smoke_pc_desktop import Guest as PcGuest


class NativePcGuest(PcGuest):
    type_character = Guest.type_character


class Ui(GuestUi):
    def __init__(self, guest, display):
        self.guest = guest
        self.dimensions = display.width, display.height
        self.width, self.height = display.logical_width, display.logical_height
        report = re.search(rb"DISPLAY_CONFIG[^\r\n]+", guest.output)
        assert report, "no actual DisplayConfig from the guest"
        self.viewport = tuple(map(int, re.search(
            rb"viewport=(\d+),(\d+),(\d+)x(\d+)", report[0]).groups()))

    def point(self, x, y):
        left, top, width, height = self.viewport
        assert 0 <= x < self.width and 0 <= y < self.height, (x, y)
        return (left + (2 * x + 1) * width // (2 * self.width),
                top + (2 * y + 1) * height // (2 * self.height))

    def pointer(self, point, down=None):
        self.guest.pointer(*self.point(*point), down, self.dimensions, delay=.025)


def rect(state, prefix):
    match = re.search(re.escape(prefix.encode())
                      + rb" x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)", state)
    return tuple(map(int, match.groups())) if match else None


def center(bounds):
    x, y, width, height = bounds
    assert width > 0 and height > 0, bounds
    return x + width // 2, y + height // 2


def node(state, identifier):
    return rect(state, f"NODE_RECT id={identifier}")


def passive(state, identifier):
    return rect(state, f"SCENE_RECT id={identifier} kind=Text")


def wait_state(guest, predicate, description, timeout=15):
    end = time.monotonic() + timeout
    state = b""
    while time.monotonic() < end:
        state = bytes(guest.desktop())
        for failure in (b"KERNEL PANIC", b"FAULT esr=", b"UNHANDLED EXCEPTION", b"GRAPHICS_FAILED"):
            assert failure not in guest.output, "guest fault; see the owned diagnostic log"
        if predicate(state):
            return state
        time.sleep(.06)
    raise AssertionError(f"{description}: {state[-6000:]!r}")


def tap(ui, identifier):
    state = wait_state(ui.guest, lambda s: node(s, identifier),
                       f"visible interactive node {identifier}")
    start = len(ui.guest.output)
    ui.click(*center(node(state, identifier)))
    if identifier == 34:
        ui.guest.cursor = start
        ui.guest.wait("STUDIO_ACCEPTED revision=", timeout=15)
        ui.guest.wait("\n")


def enter(ui, identifier, text):
    tap(ui, identifier)
    for character in text:
        character_key(ui.guest, character)
        time.sleep(.05)
    # Enter releases the ordinary input owner and dismisses the soft keyboard;
    # it is not a source mutation or a synthetic editor intent.
    raw_key(ui.guest, "ret")


def launch(ui, desktop):
    guest = ui.guest
    if desktop:
        state = wait_state(guest, lambda s: rect(s, "DOCK_TARGET action=Desktop(Applications)"),
                           "Applications dock destination")
        ui.click(*center(rect(state, "DOCK_TARGET action=Desktop(Applications)")))
        wait_state(guest, lambda s: b"screen=Applications" in s
                   and b"DESKTOP_APPLICATIONS progress=1024 " in s, "Applications settled")
    else:
        state = guest.desktop()
        if b"screen=Applications" not in state:
            ui.swipe((410, 420), (70, 420))
            wait_state(guest, lambda s: b"screen=Applications" in s, "Applications launcher")
    ui.launcher_application("Studio")
    if desktop:
        state = wait_state(guest, lambda s: re.search(
            rb"WINDOW_RECT app=Studio .*interactive=true", s), "Studio responsive window")
        # Exercise the editor's actual desktop composition, not its compact
        # adaptation inside a newly opened small window.
        if b"maximized=true" not in next(line for line in state.splitlines()
                                        if line.startswith(b"WINDOW_RECT app=Studio ")):
            ui.click(*center(rect(state, "WINDOW_TARGET app=Studio action=maximize")))
    wait_state(guest, lambda s: node(s, 1) and not node(s, 50), "Studio project browser")


def canvas(ui):
    state = ui.guest.desktop()
    if node(state, 20) and not node(state, 50):
        tap(ui, 20)
    return wait_state(ui.guest, lambda s: node(s, 50) and passive(s, 8005),
                      "retained editable canvas and created text")


def relative_text(state):
    x, y, width, height = passive(state, 8005)
    cx, cy, _, _ = node(state, 50)
    return x - cx, y - cy, width, height


def capture(ui, folder, label, bounds):
    # Move the pointer away; cursor pixels must not contaminate content equality.
    ui.pointer(center(node(ui.guest.desktop(), 1)))
    path = folder / (label + ".ppm")
    ui.guest.qmp("screendump", {"filename": str(path)})
    width, height, rgb = read_ppm(path)
    assert (width, height) == ui.dimensions
    assert len(set(rgb)) > 10, "native frame was not presented"
    convert(path, folder / (label + ".png"))
    path.unlink()
    x, y, w, h = bounds
    left, top, vw, vh = ui.viewport
    x0, x1 = left + x * vw // ui.width, left + (x + w) * vw // ui.width
    y0, y1 = top + y * vh // ui.height, top + (y + h) * vh // ui.height
    assert 0 <= x0 < x1 <= width and 0 <= y0 < y1 <= height
    return b"".join(rgb[(row * width + x0) * 3:(row * width + x1) * 3]
                    for row in range(y0, y1))


def observe_edited(ui, folder):
    """Optional fixture-only pause; never changes OS input/presentation code."""
    guest = ui.guest
    guest.qmp("stop")
    print("STUDIO_EDITED_OBSERVATION_READY (stdin: continue or shadow <validated-BSP-address>)", flush=True)
    while True:
        command = sys.stdin.readline(128).strip()
        if command == "continue":
            guest.qmp("cont")
            return
        if command.startswith("shadow "):
            address = int(command.split()[1], 0)
            size = ui.dimensions[0] * ui.dimensions[1] * 4
            assert 0 <= address < 1 << 64 and address + size <= 1 << 64
            assert size <= 32 * 1024 * 1024
            guest.qmp("pmemsave", {"val": address, "size": size,
                                   "filename": str(folder / "gop-shadow.raw")})
            guest.qmp("screendump", {"filename": str(folder / "gop-scanout.ppm")})
            convert(folder / "gop-scanout.ppm", folder / "gop-scanout.png")
            (folder / "gop-scanout.ppm").unlink()
            print(f"STUDIO_SHADOW_CAPTURED bytes={size}", flush=True)
            continue
        raise ValueError("owned observation requires continue or shadow with the validated BSP pixel address")


def raw_key(guest, code):
    # Explicit release is independent from host-vs-guest TCG clock ratios.
    guest.qmp("input-send-event", {"events": [
        {"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": code}}}
        for down in (True, False)
    ]})


def character_key(guest, character):
    assert len(character) == 1 and character.isascii() and (character.isalnum() or character == " ")
    lower = character.lower()
    code = {"a": "q", "q": "a", "z": "w", "w": "z", "m": "semicolon", " ": "spc"}.get(lower, lower)
    events = []
    shifted = character.isdigit() or character.isupper()
    if shifted:
        events.append({"type": "key", "data": {"down": True, "key": {"type": "qcode", "data": "shift"}}})
    events.extend({"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": code}}}
                  for down in (True, False))
    if shifted:
        events.append({"type": "key", "data": {"down": False, "key": {"type": "qcode", "data": "shift"}}})
    guest.qmp("input-send-event", {"events": events})


def properties(ui):
    state = ui.guest.desktop()
    if node(state, 22):
        tap(ui, 22)
    tap(ui, 36)


def late_edit_lock(ui, folder, desktop, position):
    guest = ui.guest
    # Prepare an actual native pixel reference before the critical interval.
    # Undo + the explicit Save action then commits the original content again;
    # otherwise an older autosave of this reference could make a broken lock
    # flush falsely pass the equality check below.
    properties(ui)
    enter(ui, 701, " Locked")
    tap(ui, 34)
    reference = canvas(ui)
    expected = capture(ui, folder, "lock-reference", passive(reference, 8005))
    tap(ui, 2)  # Undo only this last content transaction.
    state = canvas(ui)
    ui.click(*center(passive(state, 8005)))
    tap(ui, 5)  # Project -> explicit Save of the reverted baseline.
    tap(ui, 900)
    wait_state(guest, lambda value: node(value, 50) and not node(value, 51),
               "baseline Save completed through the native project action")

    properties(ui)
    enter(ui, 701, " Locke")
    prepared = wait_state(guest, lambda value: node(value, 34) and node(value, 701),
                          "draft and Apply bounds before the final character")
    apply_point = ui.point(*center(node(prepared, 34)))
    ui.click(*center(node(prepared, 701)))
    start = len(guest.output)
    character_key(guest, "d")
    raw_key(guest, "ret")
    guest.pointer(*apply_point, True, ui.dimensions, delay=.02)
    guest.pointer(*apply_point, False, ui.dimensions, delay=0)
    # Only the Background owner's source-change ACK proves acceptance. F12 may
    # legitimately overtake a still-queued ordinary Apply action, so the input
    # trace itself is insufficient. No desktop query, screendump or transition
    # pause is inserted between this final TextChanged, its commit and F12.
    guest.cursor = start
    guest.wait("STUDIO_ACCEPTED revision=", timeout=15)
    guest.wait("\n")
    accepted = re.search(rb"STUDIO_ACCEPTED revision=(\d+) at_ms=(\d+)", guest.output[start:])
    assert accepted, "missing complete accepted-source metadata"
    closing_start = len(guest.output)
    raw_key(guest, "f12")
    guest.wait("DEVICE_SCREEN: Off")
    guest.cursor = closing_start
    guest.wait("PROJECT_CLOSURE_DRAIN at_ms=", timeout=15)
    guest.wait("\n")
    drained = re.search(rb"PROJECT_CLOSURE_DRAIN at_ms=(\d+)", guest.output[closing_start:])
    assert drained, "no authoritative Lock drain metadata"
    delta = int(drained[1]) - int(accepted[2])
    assert 0 <= delta < 750, f"Lock did not cover the pending debounce: guest delta={delta}ms"
    print(f"Studio: accepted-source to Lock drain {delta} guest ms (<750)", flush=True)
    assert b"locked=true" in guest.status(), "the actual service has not closed the vault"
    covered = guest.desktop()
    assert b"device_screen=Off" in covered and b"covered=true" in covered
    assert b"SCENE_RECT" not in covered and b"NODE_RECT" not in covered
    assert b"WINDOW_RECT" not in covered, "private application projection survived Lock"

    key(guest, "f12", "DEVICE_SCREEN: Locked")
    assert b"locked=true" in guest.status(), "wake must not authenticate"
    ui.swipe((ui.width // 2, ui.height - 120), (ui.width // 2, ui.height - 270))
    wait_state(guest, lambda value: b"device_screen=Challenge" in value,
               "real lock-screen authentication form")
    password(guest)
    guest.wait("SYSTEM_STATE: Ready", timeout=55)
    assert b"locked=false" in guest.status(), "the fixture secret did not authenticate"
    wait_state(guest, lambda value: b"device_screen=Session" in value
               and b"UI_PRESENTATION interactive=true" in value,
               "authenticated session, restored registry and completed input handoff")
    launch(ui, desktop)
    tap(ui, 100)
    tap(ui, 1)
    reopened = canvas(ui)
    assert relative_text(reopened) == position, "Lock lost the accepted source placement"
    ui.click(*center(passive(reopened, 8005)))
    restored = canvas(ui)
    actual = capture(ui, folder, "lock-restored", passive(restored, 8005))
    assert actual == expected, "accepted content before F12 was not durable after authentication/reopen"
    return {"accepted_revision": int(accepted[1]), "accepted_at_ms": int(accepted[2]),
            "drain_at_ms": int(drained[1]), "delta_ms": delta,
            "debounce_ms": 750, "source_pixels_equal": True,
            "private_projection_retired": True, "real_authentication": True}


def scenario(guest, display, folder, desktop, inspect_edited=False):
    unlock(guest)
    wait_state(guest, lambda value: b"device_screen=Session" in value
               and b"UI_PRESENTATION interactive=true" in value,
               "initial authenticated input presentation ready")
    ui = Ui(guest, display)
    launch(ui, desktop)
    tap(ui, 1)
    enter(ui, 800, "Studio fixture")
    tap(ui, 2)
    wait_state(guest, lambda s: node(s, 50), "exact-viewport editor bootstrap")
    print("Studio: native project browser and exact-viewport editor ready", flush=True)
    tap(ui, 1)  # Edit, through the real native toolbar.
    for identifier in (6, 900, 902, 902):  # Add -> container -> free canvas.
        tap(ui, identifier)
    for identifier in (6, 900, 900):  # Add text in the selected free canvas.
        tap(ui, identifier)
    original = canvas(ui)
    before = relative_text(original)
    source = center(passive(original, 8005))
    ui.pointer(source, True)
    # Each Move must cross a genuine service publication without releasing the
    # captured pointer. Strict Canvas generation replacement used to cancel it.
    for dx, dy in ((18, 12), (36, 24), (54, 36)):
        ui.pointer((source[0] + dx, source[1] + dy))
        wait_state(guest, lambda s: passive(s, 8005)
                   and relative_text(s)[:2] == (before[0] + dx, before[1] + dy),
                   "continuous Canvas pose survived publication")
    ui.pointer((source[0] + 54, source[1] + 36), False)
    moved = wait_state(guest, lambda s: passive(s, 8005)
                       and relative_text(s)[:2] == (before[0] + 54, before[1] + 36),
                       "committed canvas drag")
    position = relative_text(moved)
    print("Studio: three continuous Canvas poses and committed drag passed", flush=True)
    original_image = capture(ui, folder, "dragged", passive(moved, 8005))
    if node(moved, 22):
        tap(ui, 22)
    tap(ui, 36)
    enter(ui, 701, " Native")
    tap(ui, 34)
    state = canvas(ui)
    image = capture(ui, folder, "edited", passive(state, 8005))
    if desktop and inspect_edited:
        observe_edited(ui, folder)
    assert image != original_image, "the native Content form did not change canvas text pixels"
    if desktop:
        state = guest.desktop()
        ui.click(*center(rect(state, "WINDOW_TARGET app=Studio action=close")))
        wait_state(guest, lambda s: b"WINDOW_RECT app=Studio " not in s
                   and b"modal=None" in s, "native Studio window closed")
    else:
        edge(ui)
        wait_state(guest, lambda s: b"modal=None" in s, "launcher after native edge exit")
        close_task(ui, "Studio")
    launch(ui, desktop)
    tap(ui, 100)  # Only this fixture's single project exists on the fresh vault.
    tap(ui, 1)
    reopened = canvas(ui)
    assert relative_text(reopened) == position, "drag placement did not survive owner destruction"
    ui.click(*center(passive(reopened, 8005)))
    restored = canvas(ui)
    restored_image = capture(ui, folder, "reopened", passive(restored, 8005))
    assert restored_image == image, "native edited text pixels did not survive encrypted source reload"
    print("Studio: real task close and encrypted source reload passed", flush=True)
    closure = late_edit_lock(ui, folder, desktop, position)
    return (["browser-create", "exact-viewport-bootstrap", "typed-add-canvas-and-text",
             "continuous-pointer-publications", "native-content-form",
             "real-task-close", "encrypted-source-reopen", "retained-placement-and-text-pixels",
             "accepted-edit-lock-before-debounce", "locked-private-projection-retired",
             "real-secret-unlock-source-reopen"], closure)


def run(args):
    kernel = args.kernel.resolve(strict=True)
    display = resolve(args.screen, "desktop" if args.platform == "pc" else "adaptive")
    recipe = (resolve_recipe("qemu-x86-64-uefi", "default", args.screen, "desktop")
              if args.platform == "pc" else recipe_for_image(kernel, args.gic))
    verify_image(kernel, recipe)
    assert display.size == recipe.display.size, "screen must match the actual prebuilt image"
    assert (ROOT / "target/debug/gen-app-tool").is_file(), "build gen-app-tool before this test"
    report = ROOT / "artifacts/ecosystem-next" / args.label
    report.mkdir(parents=True, exist_ok=True)
    result = report / "studio.json"
    result.unlink(missing_ok=True)
    with tempfile.TemporaryDirectory(prefix="ogen-studio-qemu-") as temporary:
        folder = Path(temporary)
        disk = folder / "disposable.img"
        tool("provision", disk, folder / "disposable.recovery", secret=PASSWORD)
        disk.chmod(0o600)
        os.environ["GEN_OS_DISK"] = str(disk)
        guest = None
        try:
            if args.platform == "pc":
                guest = NativePcGuest(recipe, existing_prepared(recipe, kernel), disk, folder,
                                      network=False, acceleration=args.accel)
            else:
                guest = Guest(kernel, args.label, args.gic)
            cases, closure = scenario(guest, display, report, args.platform == "pc", args.inspect_edited)
            result.write_text(json.dumps({
                "schema": 1, "passed": True, "kernel_sha256": hashlib.sha256(kernel.read_bytes()).hexdigest(),
                "platform": args.platform, "physical": [display.width, display.height],
                "logical": [display.logical_width, display.logical_height], "cases": cases,
                "lock_before_debounce": closure,
                "personal_vault_used": False, "physical_hardware_measured": False,
                "fps_measured": False, "privileged_ui_injection": False,
            }, indent=2) + "\n")
        finally:
            if guest is not None:
                guest.close()
                (report / "studio.log").write_bytes(guest.output)
            os.environ.pop("GEN_OS_DISK", None)
    print(f"PASS Studio {args.platform}: native gestures, source reload, F12 before debounce, real unlock and equal text pixels")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--kernel", type=Path, required=True)
    parser.add_argument("--existing", action="store_true", help="explicit prebuilt-only mode (always used)")
    parser.add_argument("--platform", choices=("arm", "pc"), default="arm")
    parser.add_argument("--gic", type=int, choices=(2, 3), default=3)
    parser.add_argument("--screen", default=None)
    parser.add_argument("--accel", choices=("tcg", "kvm"), default="tcg")
    parser.add_argument("--label", default="studio-native")
    parser.add_argument("--inspect-edited", action="store_true", help="pause the owned PC VM at edited capture for live root review")
    args = parser.parse_args()
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK and GEN_OS_NETWORK; this test owns a fresh offline vault")
    if not re.fullmatch(r"[a-z0-9-]+", args.label):
        parser.error("label must be a simple artifact name")
    args.screen = args.screen or ("1280x800" if args.platform == "pc" else "480x800")
    run(args)


if __name__ == "__main__":
    main()
