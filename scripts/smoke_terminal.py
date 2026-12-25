#!/usr/bin/env python3
"""Exercise the hosted terminal via QMP keyboard events on disposable volumes."""
import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from device_support.build import build
from device_support.catalog import ROOT
from device_support.pc import prepare, command
from device_support.recipe import resolve_recipe
from ppm_to_png import convert, read_ppm
from smoke import Guest
from smoke_apps import PASSWORD, tool, unlock


def has_input_cursor(width, height, rgb):
    # Terminal paints its vertical cursor only when the focused tab can
    # accept input. The history stays mint while the service is still busy.
    # Look for the opaque interior of MINT at alpha 240 over PANEL, allowing
    # for the fixture's scaling. The thinnest cursor has 16 solid rows.
    stride = width * 3
    rows = {}
    for pixel in re.compile(rb"[\x84-\x88][\xe4-\xe8][\xc4-\xc8]").finditer(
            rgb, height // 2 * stride):
        y, x = divmod(pixel.start(), stride)
        if x % 3:
            continue
        last, count = rows.get(x, (-1, 0))
        count = count + 1 if y == last + 1 else 1
        if count >= 12:
            return True
        rows[x] = y, count
    return False


def key(guest, *codes):
    guest.qmp("send-key", {"keys": [{"type": "qcode", "data": c} for c in codes],
                           "hold-time": 30})
    time.sleep(.13)


def enter(guest, line):
    # QMP uses physical positions, the fresh fixture defaults to AZERTY.
    positions = {" ": "spc", "w": "z", "z": "w", "a": "q", "q": "a", "m": "semicolon"}
    for c in line:
        key(guest, positions.get(c, c))
    key(guest, "ret")
    time.sleep(.55)


def run(pc, tablet, maintenance, *, review_timeout=False):
    features = ["terminal-maintenance"] if maintenance else []
    screen = "galaxy-tab-s9" if tablet else "480x800"
    recipe = (resolve_recipe("qemu-x86-64-uefi", "default", "pc-fhd", "desktop", features)
              if pc else resolve_recipe("qemu-virt", "gic2", screen, features=features))
    kernel = build(recipe)
    prepared = prepare(recipe, kernel) if pc else None
    label = "pc" if pc else "tablet" if tablet else "mobile"
    report = ROOT / "artifacts" / "terminal"
    report.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="ogen-terminal-") as tmp:
        directory = Path(tmp)
        disk = directory / "disposable.img"
        tool("provision", disk, directory / "disposable.recovery", secret=PASSWORD)
        os.chmod(disk, 0o600)
        os.environ["GEN_OS_DISK"] = str(disk)
        os.environ["GEN_OS_NETWORK"] = "0"
        args = command(recipe, prepared, disk, headless=True, network=False) if pc else None
        guest = Guest(kernel, f"terminal-guest-{label}", machine_args=args)
        try:
            unlock(guest, ready_marker="SYSTEM_STATE: Locked")
            time.sleep(.8)
            key(guest, "ctrl", "alt", "t")
            guest.wait("Application(Terminal)", timeout=25)
            time.sleep(.9)

            def capture(name, *, review=False, expired=False):
                # The review opens on a service reply. SETUP_STAGE only reports
                # changes during a physical input event. Check the actual title
                # and shell colours on our fixed fixture, allowing for scaling.
                ppm = directory / "terminal.ppm"
                until = time.monotonic() + 15
                while True:
                    time.sleep(.7)
                    guest.qmp("screendump", {"filename": str(ppm)})
                    width, height, rgb = read_ppm(ppm)
                    amber = sum(m.start() % 3 == 0 for m in re.finditer(
                        rb"[\xee-\xff][\xbc-\xe0][\x78-\xa6]", rgb))
                    mint = sum(m.start() % 3 == 0 for m in re.finditer(
                        rb"[\x70-\x9c][\xd0-\xff][\xb0-\xd5]", rgb))
                    if expired:
                        ready = amber < 24 and mint < 60 and max(rgb) > 160
                    elif review:
                        ready = amber >= 24 and mint < 60
                    else:
                        ready = mint >= 60 and amber < 24 and has_input_cursor(width, height, rgb)
                    if ready or time.monotonic() >= until:
                        convert(ppm, report / f"{label}-{name}.png")
                        assert ready, (name, amber, mint)
                        break

            enter(guest, "pwd")
            enter(guest, "echo ogen")
            enter(guest, "touch essai")
            time.sleep(.8)
            enter(guest, "stat essai")
            capture("shell")
            key(guest, "ctrl", "alt", "f2")
            if review_timeout:
                # The guest's real clock must retire the review even with an
                # unfinished field. Only non-secret test keys are used here.
                enter(guest, "sudo energy on")
                capture("pending", review=True)
                for _ in range(6):
                    time.sleep(10)
                    key(guest, "1")
                capture("expired", expired=True)
                guest.cursor = len(guest.output)
                key(guest, "esc")
                guest.wait("SETUP_STAGE: None", timeout=15)
                assert b"ENERGY_POLICY enabled=true" not in guest.output
                capture("dismissed")
            if maintenance:
                enter(guest, "sudo diag memory")
                capture("maintenance-review", review=True)
                enter(guest, PASSWORD.decode())
                guest.wait("SETUP_STAGE: None", timeout=15)
                time.sleep(2)
                capture("maintenance")
            enter(guest, "sudo energy on")
            capture("review", review=True)
            enter(guest, PASSWORD.decode())
            guest.wait("SETUP_STAGE: None", timeout=15)
            guest.wait("ENERGY_POLICY enabled=true", timeout=30)
            time.sleep(.7)
            enter(guest, "energy")
            capture("result")
            enter(guest, "lock")
            guest.wait("SYSTEM_STATE: Locked", timeout=15)
            assert b"echo ogen" not in guest.output and b"essai" not in guest.output
            assert PASSWORD not in guest.output
            print(f"Terminal {label}: shell, fullscreen, local authentication, lock OK")
        finally:
            guest.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    profile = parser.add_mutually_exclusive_group()
    profile.add_argument("--pc", action="store_true")
    profile.add_argument("--tablet", action="store_true")
    parser.add_argument("--maintenance", action="store_true")
    parser.add_argument("--review-timeout", action="store_true",
                        help="also exercise the 60-second protected prompt deadline")
    args = parser.parse_args()
    subprocess.run(["cargo", "build", "--locked", "--offline", "-p", "gen-app-tool"],
                   cwd=ROOT, check=True)
    run(args.pc, args.tablet, args.maintenance, review_timeout=args.review_timeout)
