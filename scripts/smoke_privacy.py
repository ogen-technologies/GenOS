#!/usr/bin/env python3
"""Privacy navigation, native GPU rendering and signed-app consent persistence."""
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
from graphics_backend import resolve_graphics
from qemu_common import ROOT, TARGET
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock


class PrivacyUi(GuestUi):
    def open_app(self, index):
        self.guest.send("ui settings", "UI: Settings")
        time.sleep(.3)
        self.click(160, 350, "UI: Privacy")
        self.click(200, 308 + 76 * index, "UI_PRIVACY: Application(")


def no_faults(guest):
    for failure in (b"KERNEL PANIC", b"GRAPHICS_FAILED", b"FAULT", b"SYSTEM REQUEST refused"):
        assert failure not in guest.output, guest.output.decode(errors="replace")


def rendered_routes(kernel, gic, display, backend, node):
    label = f"privacy-{backend}-{display.width}x{display.height}-gic{gic}"
    guest = Guest(kernel, label, gic, graphics=backend, rendernode=node)
    try:
        guest.wait("BOOT_READY", timeout=30)
        guest.wait("gen> ")
        if backend == "virgl":
            assert b"GRAPHICS: virgl" in guest.output
        guest.send("unlock", "OK")
        ui = PrivacyUi(guest, display)
        guest.send("ui privacy", "UI: Privacy")
        time.sleep(.3)
        ui.capture(label + "-list")
        ui.click(200, 384, "UI_PRIVACY: Application(")
        ui.capture(label + "-app")
        ui.click(200, 384, "UI_PRIVACY: Permission(")
        ui.click(84, 674)  # Unlimited duration.
        ui.click(200, 568, "APP_PERMISSION")
        assert b"gps: Rule { mode: Always, expires_at: None }" in guest.status()
        ui.capture(label + "-permission")
        ui.click(200, 358, "APP_PERMISSION")
        assert b"gps: Rule { mode: Deny, expires_at: None }" in guest.status()
        ui.click(434, 102, "UI_PRIVACY: Application(")
        ui.click(434, 102, "UI_PRIVACY: Applications")
        ui.click(200, 190, "UI_PRIVACY: System")
        ui.capture(label + "-system")
        no_faults(guest)
        print(f"PASS {label}: list, app, permission, global controls, scoped grant and denial", flush=True)
    finally:
        guest.close()


def assert_native_rule(guest, mode):
    start = len(guest.output)
    guest.send("audit", "AUDIT")
    lines = [line for line in guest.output[start:].splitlines()
             if b"app: Some(Subject {" in line and b"resource: Some(DataShare)" in line
             and b"RuleChanged" in line]
    assert lines and f"mode: {mode}, expires_at: None".encode() in lines[-1], lines


def signed_app(kernel, gic, display, backend, node):
    subprocess.run(["cargo", "build", "--locked", "--offline", "-p", "gen-app-tool"], cwd=ROOT, check=True)
    subprocess.run(["cargo", "build", "--locked", "--offline", "--release", "--target", TARGET,
                    "--target-dir", "target/user", "-p", "gen-user-counter"], cwd=ROOT, check=True)
    with tempfile.TemporaryDirectory(prefix="ogen-privacy-") as directory:
        folder = Path(directory)
        key, recovery = folder / "publisher.sealed", folder / "publisher.recovery"
        package, disk = folder / "counter.ogenapp", folder / "system.img"
        tool("keygen", key, recovery)
        tool("pack", ROOT / "user/counter/manifest.json",
             ROOT / f"target/user/{TARGET}/release/gen-user-counter", key, recovery, package)
        inspected = json.loads(tool("inspect", package))
        tool("provision", disk, folder / "device.recovery", secret=PASSWORD)
        tool("install", disk, package, inspected["publisher"], secret=PASSWORD)
        previous = os.environ.get("GEN_OS_DISK")
        os.environ["GEN_OS_DISK"] = str(disk)
        try:
            for restart in (False, True):
                label = f"privacy-signed-{backend}-gic{gic}-{'restored' if restart else 'grant'}"
                guest = Guest(kernel, label, gic, graphics=backend, rendernode=node)
                try:
                    unlock(guest)
                    ui = PrivacyUi(guest, display)
                    ui.open_app(2)  # Compteur, alphabetically after Atlas.
                    ui.capture(label + "-app")
                    # The signed manifest declares DataShare only: the first row
                    # must target it, without changing the foreground selection.
                    ui.click(200, 308, "UI_PRIVACY: Permission(")
                    if restart:
                        assert_native_rule(guest, "Always")
                        ui.capture(label + "-permission")
                        ui.click(200, 358)
                        assert_native_rule(guest, "Deny")
                    else:
                        ui.click(84, 674)
                        ui.click(200, 568)
                        assert_native_rule(guest, "Always")
                    no_faults(guest)
                finally:
                    guest.close()
        finally:
            if previous is None:
                os.environ.pop("GEN_OS_DISK", None)
            else:
                os.environ["GEN_OS_DISK"] = previous
    print("PASS: signed application, declared access, encrypted consent across reboot, explicit revocation", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gic", type=int, choices=(2, 3), default=3)
    parser.add_argument("--screen", default="phone-qhd")
    parser.add_argument("--graphics", choices=("auto", "ramfb", "virgl"), default="auto")
    parser.add_argument("--render-node")
    parser.add_argument("--secure", action="store_true")
    args = parser.parse_args()
    if os.environ.get("GEN_OS_DISK"):
        parser.error("unset GEN_OS_DISK: this test only uses disposable disks")
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics(args.graphics, args.render_node)
    ARTIFACTS.mkdir(exist_ok=True)
    kernel = build(args.gic, screen=args.screen)
    rendered_routes(kernel, args.gic, display, backend, node)
    if args.secure:
        signed_app(kernel, args.gic, display, backend, node)
