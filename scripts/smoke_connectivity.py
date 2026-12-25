#!/usr/bin/env python3
"""QEMU connection pages through the real UI/service mailbox, without radios.

Only a disposable development session. Protocol success is covered by injected
transport tests; QEMU must keep missing hardware unavailable.
"""
import argparse
import os
import time

from build_kernel import build
from display_profiles import resolve
from smoke import ARTIFACTS, Guest, GuestUi


def run(gic):
    guest = Guest(build(gic, screen="480x800"), f"connectivity-gic{gic}", gic)
    try:
        guest.wait("BOOT_READY", timeout=40)
        guest.wait("gen> ")
        guest.send("unlock", "OK")
        time.sleep(.4)
        ui = GuestUi(guest, resolve("480x800"))
        guest.send("ui settings", "UI: Settings")
        time.sleep(.4)
        ui.setting("connections", "UI: Setting(Connections)")
        for key, page in (("wifi", "Wifi"), ("bluetooth", "Bluetooth"),
                          ("cellular", "Cellular"), ("usb", "Usb")):
            ui.setting(key, f"UI: Setting({page})")
            time.sleep(.4)
            state = guest.desktop()
            assert f"screen=Setting({page}) ".encode() in state, state
            guest.screenshot(f"connectivity-gic{gic}-{key}")
            guest.key("esc", "UI: Setting(Connections)")
            time.sleep(.35)
        guest.key("f12", "DEVICE_SCREEN: Off")
        assert b"locked=true" in guest.status()
        guest.key("f12", "DEVICE_SCREEN: Locked")
        assert b"locked=true" in guest.status()
        assert b"KERNEL PANIC" not in guest.output
        assert b"GRAPHICS_FAILED" not in guest.output
        print(f"PASS GICv{gic}: connection pages, service roundtrips, return and lock; no radio emulation")
    finally:
        guest.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gic", type=int, choices=(2, 3), default=3)
    args = parser.parse_args()
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK and GEN_OS_NETWORK: disposable local sessions only")
    ARTIFACTS.mkdir(exist_ok=True)
    run(args.gic)
