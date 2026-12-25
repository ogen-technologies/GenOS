#!/usr/bin/env python3
"""Real GPU/CPU rendering, bounded timing and UI progress during vault unlock."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from build_kernel import build
from display_profiles import resolve
from graphics_backend import cache_environment, guest_failed, resolve_graphics
from qemu_common import ROOT
from smoke import Guest, ARTIFACTS
from smoke_apps import PASSWORD, tool


def statistics(guest):
    guest.send("ui stats", "UI_STATS")
    matches = re.findall(rb"GRAPHICS_STATS ([^\r\n]+)", guest.output)
    values = dict(item.decode().split("=", 1) for item in matches[-1].split())
    for key, value in values.items():
        if value.isdecimal():
            values[key] = int(value)
    for prefix in (b"GRAPHICS_TIMING", b"TIMER_STATS", b"GRAPHICS_WORK"):
        timing = re.findall(prefix + rb" ([^\r\n]+)", guest.output)
        if timing:
            fields = (item.decode().split("=", 1) for item in timing[-1].split())
            values.update({key: int(value) for key, value in fields})
    # Charge cancelled/reused recordings to the same submitted workload.
    values['prepare_per_submit_us'] = (
        values['prepare_total_us'] / max(1, values['submitted'])
        if 'prepare_total_us' in values else values['prepare_mean_us'])
    values.setdefault('accounting_mean_us', 0)
    ui_stats = re.findall(rb'UI_STATS [^\r\n]*\bblur=(\d+)', guest.output)
    if ui_stats:
        values['backdrop_blurs'] = int(ui_stats[-1])
    stages = {}
    for match in re.findall(rb"GRAPHICS_DISTRIBUTION ([^\r\n]+)", guest.output):
        fields = dict(item.decode().split('=', 1) for item in match.split())
        stage = fields.pop('stage')
        stages[stage] = {key: int(value) for key, value in fields.items()}
    if stages:
        values['distributions'] = stages
    values["submitted_per_second"] = round(
        values["submitted"] * 1_000_000 / max(1, values["elapsed_us"]), 2
    )
    return values


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics(args.graphics, args.render_node)
    os.environ.update({
        key: value for key, value in cache_environment().items()
        if key.startswith("MESA_")
    })
    kernel = build(args.gic, screen=args.screen)
    label = f"graphics-{backend}-{display.width}x{display.height}-gic{args.gic}"
    guest = Guest(kernel, label, args.gic, graphics=backend, rendernode=node)
    try:
        guest.wait("BOOT_READY", timeout=30)
        guest.wait("gen> ")
        guest.send("unlock", "OK")
        if backend == "virgl":
            assert b"GRAPHICS: virgl" in guest.output
        guest.send("ui apps", "UI:")
        time.sleep(.4)
        guest.send("ui home", "UI:")
        time.sleep(.4)
        guest.send("ui stats-reset", "GRAPHICS_STATS_RESET")
        guest.send("ui bench", "GRAPHICS_BENCH_STARTED")
        guest.wait("GRAPHICS_BENCH_DONE", timeout=15)
        result = statistics(guest)
        assert result["prepare_mean_us"] > 0
        if backend == "virgl":
            assert result["submitted"] > 0
            assert result["completed"] >= result["submitted"] - 2
        assert not guest_failed(guest.output), guest.output[-2000:]
        for scene in ("home", "widgets", "apps", "controls", "search"):
            guest.send("ui " + scene, "UI:")
            time.sleep(.35)
            guest.screenshot(label + "-" + scene, (display.width, display.height))
        ARTIFACTS.joinpath(label + ".json").write_text(json.dumps(result, indent=2) + "\n")
        print(json.dumps(result, indent=2), flush=True)
    finally:
        guest.close()
    if args.secure:
        secure(kernel, args.gic, backend, node, label)


def secure(kernel, gic, backend, node, label):
    subprocess.run(
        ["cargo", "build", "--locked", "--offline", "-p", "gen-app-tool"],
        cwd=ROOT, check=True,
    )
    with tempfile.TemporaryDirectory(prefix="ogen-graphics-vault-") as directory:
        folder = Path(directory)
        disk = folder / "system.img"
        tool("provision", disk, folder / "recovery", secret=PASSWORD)
        previous = os.environ.get("GEN_OS_DISK")
        os.environ["GEN_OS_DISK"] = str(disk)
        try:
            for cancel in (False, True):
                guest = Guest(
                    kernel, label + ("-cancel" if cancel else "-unlock"), gic,
                    graphics=backend, rendernode=node,
                )
                try:
                    guest.wait("BOOT_READY", timeout=30)
                    guest.wait("gen> ")
                    # BOOT_READY precedes the asynchronous storage projection.
                    # Text typed while Loading is correctly ignored by the UI.
                    guest.wait("SYSTEM_STATE: Locked", timeout=15)
                    guest.key("ret", "DEVICE_SCREEN: Challenge")
                    for character in PASSWORD.decode():
                        press(guest, character)
                        time.sleep(.06)
                    press(guest, "ret")
                    guest.wait("SERVICE_JOB begin=unlock", timeout=10)
                    begin = len(guest.output)
                    # Real UI work must respond while the KDF owns the service stack.
                    guest.send("ui stats-reset", "GRAPHICS_STATS_RESET")
                    if cancel:
                        guest.key("f12", "DEVICE_SCREEN: Off")
                        time.sleep(.2)
                    else:
                        # Keep the trusted challenge visible: navigation and
                        # benchmark commands must never escape a locked screen.
                        for key in ["left", "right"] * 4:
                            press(guest, key)
                            time.sleep(.04)
                        assert b"VAULT: unlocked" not in guest.output[begin:], (
                            "unlock finished before responsiveness check"
                        )
                        guest.wait("VAULT: unlocked / registry restored", timeout=55)
                    guest.send("status", "GEN OS / development")
                    if cancel:
                        assert b"VAULT: unlocked" not in guest.output[begin:]
                        assert b"locked=true" in guest.output[begin:]
                    else:
                        assert b"locked=false" in guest.output[begin:]
                    report = statistics(guest)
                    assert report["prepare_mean_us"] > 0
                    message = ("cancellation stays locked" if cancel else
                               "UI progresses during encrypted vault unlock")
                    print("PASS: " + message, flush=True)
                finally:
                    guest.close()
        finally:
            if previous is None:
                os.environ.pop("GEN_OS_DISK", None)
            else:
                os.environ["GEN_OS_DISK"] = previous


def press(guest, qcode):
    guest.qmp("send-key", {
        "keys": [{"type": "qcode", "data": qcode}], "hold-time": 20,
    })


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--graphics", choices=("virgl", "ramfb"), default="virgl")
    parser.add_argument("--screen", default="phone-qhd")
    parser.add_argument("--gic", type=int, choices=(2, 3), default=2)
    parser.add_argument("--render-node")
    parser.add_argument("--secure", action="store_true")
    run(parser.parse_args())
