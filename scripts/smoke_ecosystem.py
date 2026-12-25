#!/usr/bin/env python3
"""Real QEMU integration for windows, notifications, energy and Assistant.

Only a newly provisioned disposable vault is attached. Window/control actions
use geometry reported by the actual UI. No alert is injected, no radio is
emulated, and this correctness scenario is not an FPS or power benchmark.
The optional Assistant has no engine: preferences persist, Search remains.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from build_kernel import build
from display_profiles import resolve
from device_support.artifacts import verify_image
from device_support.qemu import recipe_for_image
from ppm_to_png import read_ppm
from qemu_common import ROOT
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock


def await_state(guest, predicate, description, timeout=8):
    deadline = time.monotonic() + timeout
    state = b""
    while time.monotonic() < deadline:
        state = guest.desktop()
        if predicate(state):
            return state
        time.sleep(.05)
    raise AssertionError(f"{description}: {state!r}")


def await_visible_frame(guest, dimensions, timeout=8):
    # DEVICE_SCREEN reports the input transition before refresh/presentation.
    # In particular, a wake can still expose the preceding safe black cover.
    # Await the actual framebuffer, not an assumed render duration or the log.
    probe = Path(guest.temp.name) / "visible-frame.ppm"
    deadline = time.monotonic() + timeout
    try:
        while time.monotonic() < deadline:
            guest.qmp("screendump", {"filename": str(probe)})
            width, height, rgb = read_ppm(probe)
            assert (width, height) == dimensions, (width, height)
            if len(set(rgb)) > 10:
                return
            time.sleep(.05)
        raise AssertionError("wake did not present a visible locked frame")
    finally:
        probe.unlink(missing_ok=True)


def window(state, app="Notes"):
    match = re.search(
        rb"WINDOW_RECT app=" + re.escape(app.encode())
        + rb" x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+) minimized=(true|false) maximized=(true|false)",
        state,
    )
    if not match:
        return None
    values = match.groups()
    return tuple(map(int, values[:4])) + (values[4] == b"true", values[5] == b"true")


def window_target(state, action, app="Notes"):
    match = re.search(
        rb"WINDOW_TARGET app=" + re.escape(app.encode())
        + rb" action=" + re.escape(action.encode())
        + rb" x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)", state)
    assert match, (app, action, state)
    x, y, width, height = map(int, match.groups())
    assert width > 0 and height > 0, (app, action, match.groups())
    return x + width // 2, y + height // 2


def task_target(state, app="Notes"):
    match = re.search(
        rb"OPEN_TASK index=\d+ app=" + re.escape(app.encode())
        + rb" x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)", state)
    assert match, (app, state)
    x, y, width, height = map(int, match.groups())
    return x + width // 2, y + height // 2


def control_target(state, control):
    match = re.search(
        rb"CONTROL_RECT control=" + re.escape(control.encode())
        + rb" x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)", state)
    assert match, (control, state)
    x, y, width, height = map(int, match.groups())
    return x + width // 2, y + height // 2


def energy_state(state, enabled):
    flag = b"true" if enabled else b"false"
    return re.search(rb"ENERGY_STATE enabled=" + flag
                     + rb" preferred=Maximum effective="
                     + (b"Balanced presentation_hz=30" if enabled else b"Maximum presentation_hz=120")
                     + rb"(?:\s|$)", state)


def assistant_state(guest):
    # Restrict parsing to this command's reply, never an older successful ACK.
    start = len(guest.output)
    guest.send("ui assistant", "ASSISTANT_STATE ")
    state = guest.output[start:]
    match = re.search(
        rb"ASSISTANT_STATE availability=(\w+) phase=(\w+)"
        rb" enabled=(true|false) voice_preference=(true|false)"
        rb" providers=(\d+) persisted=(true|false) pending=(true|false)"
        rb" home=(true|false) error=(None|Some\(\w+\))(?:\r?\n|$)", state)
    assert match, ("missing bounded Assistant metadata", state)
    availability, phase, enabled, voice, providers, persisted, pending, home, error = match.groups()
    return {
        "availability": availability.decode(), "phase": phase.decode(),
        "enabled": enabled == b"true", "voice_preference": voice == b"true",
        "providers": int(providers), "persisted": persisted == b"true",
        "pending": pending == b"true", "home": home == b"true",
        "error": error.decode(),
    }


def await_assistant(guest, enabled, voice, *, persisted=True, timeout=8):
    deadline = time.monotonic() + timeout
    state = {}
    while time.monotonic() < deadline:
        state = assistant_state(guest)
        if (state["availability"] == "Unavailable" and state["phase"] == "Idle"
                and state["providers"] == 0 and not state["home"]
                and state["enabled"] == enabled and state["voice_preference"] == voice
                and state["persisted"] == persisted and not state["pending"]
                and state["error"] == "None"):
            return state
        time.sleep(.05)
    raise AssertionError(f"Assistant preferences were not acknowledged without inventing an engine: {state!r}")


def assistant_settings(guest, ui):
    guest.send("ui settings", "UI: Settings")
    time.sleep(.4)  # Let the existing navigation settle before touching rows.
    ui.setting("general", "UI: Setting(General)")
    time.sleep(.3)
    ui.setting("assistant", "UI: Setting(Assistant)")
    time.sleep(.3)


def verify_home_search_without_engine(guest, ui, *, enabled, voice):
    guest.send("ui home", "UI: Home")
    time.sleep(.4)
    await_assistant(guest, enabled, voice)
    ui.click_target("search_button", "search=true")
    await_state(guest, lambda s: b"screen=Home " in s and b"search_active=true " in s,
                "the actual Home affordance must still expand Search without an Assistant engine")
    # Leave the remaining shared scenario on its original Home route.
    guest.send("ui home", "UI: Home")
    time.sleep(.3)


def no_fault(guest):
    for error in (b"KERNEL PANIC", b"GRAPHICS_FAILED", b"UNHANDLED EXCEPTION", b"FAULT esr="):
        assert error not in guest.output, guest.output.decode(errors="replace")


def run(args):
    display = resolve(args.screen)
    kernel = args.kernel.resolve(strict=True) if args.kernel else build(args.gic, screen=args.screen)
    assert kernel.is_file(), kernel
    subprocess.run(["cargo", "build", "--offline", "--locked", "-p", "gen-app-tool"], cwd=ROOT, check=True)
    label = args.label or f"ecosystem-gic{args.gic}"
    # Publishing another TLS-configured recipe may replace the shared boot
    # pathname between these two guest boots. Retain this exact normal inode.
    recipe = recipe_for_image(kernel, args.gic)
    metadata = verify_image(kernel, recipe)
    digest = hashlib.sha256(kernel.read_bytes()).hexdigest()
    frozen = ARTIFACTS / (label + "-" + digest[:16] + ".elf")
    if not frozen.exists():
        os.link(kernel, frozen)
    assert hashlib.sha256(frozen.read_bytes()).hexdigest() == digest
    frozen.with_suffix(".json").write_text(json.dumps(metadata, indent=2) + "\n")
    verify_image(frozen, recipe)
    kernel = frozen
    report_path = ARTIFACTS / (label + ".json")
    report_path.unlink(missing_ok=True)  # A failed rerun must not leave a stale PASS.
    report = {
        "schema": 1, "gic": args.gic, "screen": args.screen,
        "kernel_sha256": hashlib.sha256(kernel.read_bytes()).hexdigest(),
        "physical_hardware_measured": False, "fps_measured": False,
        "personal_vault_used": False, "notification_injection": False,
    }
    guest = None
    with tempfile.TemporaryDirectory(prefix="ogen-ecosystem-") as directory:
        folder = Path(directory)
        disk = folder / "system.img"
        tool("provision", disk, folder / "offline-recovery", secret=PASSWORD)
        os.environ["GEN_OS_DISK"] = str(disk)
        try:
            guest = Guest(kernel, label, args.gic)
            unlock(guest)
            ui = GuestUi(guest, display)
            assert energy_state(guest.desktop(), False)

            guest.send("ui windowed", "UI: Home")
            assert b"window_mode=Windowed" in guest.desktop()
            guest.send("ui apps", "UI: Applications")
            time.sleep(.4)
            ui.launcher_application("Notes", "NATIVE_APP os.notes: Exit(0)")
            state = await_state(guest, lambda s: b"screen=Home " in s and window(s) is not None,
                                "windowed launch must return to Home")
            original = window(state)
            assert original and not original[4]
            time.sleep(.6)  # Observe the settled target after the launcher/window transition.
            guest.screenshot(label + "-window", ui.dimensions)

            start = window_target(state, "move")
            ui.swipe(start, (start[0] + 20, start[1] + 24))
            state = await_state(guest, lambda s: window(s) is not None and window(s)[:2] != original[:2],
                                "drag must move the actual window")
            moved = window(state)
            start = window_target(state, "resize")
            ui.swipe(start, (start[0] - 64, start[1] - 64))
            state = await_state(guest, lambda s: window(s) is not None and window(s)[2] < moved[2]
                                and window(s)[3] < moved[3], "corner resize must reflow the native slot")
            resized = window(state)
            ui.click(*window_target(state, "maximize"))
            state = await_state(guest, lambda s: window(s) is not None and window(s)[5], "maximize")
            ui.click(*window_target(state, "maximize"))
            state = await_state(guest, lambda s: window(s) is not None and window(s)[:4] == resized[:4]
                                and not window(s)[5], "restore must retain the previous geometry")
            ui.click(*window_target(state, "minimize"))
            state = await_state(guest, lambda s: window(s) is not None and window(s)[4]
                                and b"modal=None " in s, "minimize must retain a task on Home")
            ui.click(*task_target(state), "NATIVE_APP os.notes: Exit(0)")
            state = await_state(guest, lambda s: window(s) is not None and not window(s)[4], "task-bar restore")
            time.sleep(.25)
            ui.click(*window_target(state, "close"))
            state = await_state(guest, lambda s: window(s) is None, "close must remove only its window")
            guest.send("ui immersive", "UI: Home")
            assert b"window_mode=Immersive" in guest.desktop()
            report["windowed_launch_move_resize_minimize_restore_close"] = True

            await_assistant(guest, False, False)
            assistant_settings(guest, ui)
            ui.setting("assistant.enabled")
            await_assistant(guest, True, False)
            ui.setting("assistant.voice")
            report["assistant_durable_ack_without_engine"] = await_assistant(guest, True, True)
            guest.screenshot(label + "-assistant-settings", ui.dimensions)
            verify_home_search_without_engine(guest, ui, enabled=True, voice=True)
            report["assistant_unavailable_keeps_real_home_search"] = True

            guest.send("ui controls", "Some(Controls)")
            time.sleep(.4)
            ui.click_target("notifications_button", "Some(Notifications)")
            state = guest.desktop()
            assert b"modal=Some(Notifications)" in state
            # The fresh fixture has no operator traffic or app publications.
            # This checks the real empty center, not fabricated delivery/privacy.
            assert b"UI_NOTIFICATIONS count=0 private_count=0 covered=false" in state
            guest.screenshot(label + "-notification-center", ui.dimensions)
            report["real_empty_notification_center"] = True
            guest.send("ui home", "UI: Home")

            guest.send("ui controls", "Some(Controls)")
            time.sleep(.4)
            ui.click(*control_target(guest.desktop(), "EnergySaver"))
            state = await_state(guest, lambda s: energy_state(s, True), "energy settings must await durable acknowledgement")
            policy = b"ENERGY_POLICY enabled=true normal_cpu_budget_us=30000 period_us=100000 presentation_hz=30"
            assert policy in guest.output, guest.output.decode(errors="replace")
            guest.send("ui stats", "ENERGY_STATS enabled=true")
            assert b"budget_percent=30 period_us=100000" in guest.output
            guest.screenshot(label + "-energy", ui.dimensions)
            report["energy_policy_acknowledged"] = {"presentation_hz": 30, "ordinary_cpu_budget_us": 30000, "period_us": 100000}

            # The policy ACK precedes the separate encrypted notification commit.
            # Do not interrupt that real background job with F12 before testing
            # delivery; otherwise this would exercise only an empty lock cover.
            await_state(guest, lambda s: re.search(
                rb"UI_NOTIFICATIONS count=[1-9]\d* private_count=[1-9]\d* covered=false", s),
                "the committed energy change must publish a system notification", timeout=45)
            guest.send("ui home", "UI: Home")
            time.sleep(.4)
            guest.screenshot(label + "-home-notification", ui.dimensions)
            report["real_system_notification_after_energy_commit"] = True

            guest.key("f12", "DEVICE_SCREEN: Off")
            assert b"locked=true" in guest.status()
            state = guest.desktop()
            assert re.search(rb"UI_NOTIFICATIONS count=[1-9]\d* private_count=0 covered=true", state), state
            assert b"WINDOW_RECT" not in state
            guest.screenshot(label + "-locked-off", ui.dimensions, expect_blank=True)
            guest.key("f12", "DEVICE_SCREEN: Locked")
            await_visible_frame(guest, ui.dimensions)
            assert b"locked=true" in guest.status(), "waking must not authenticate"
            state = guest.desktop()
            assert b"device_screen=Locked" in state
            assert re.search(rb"UI_NOTIFICATIONS count=[1-9]\d* private_count=0 covered=true", state), state
            guest.screenshot(label + "-locked", ui.dimensions)
            await_assistant(guest, False, False, persisted=False)
            report["locked_assistant_projection_contains_no_private_preferences"] = True
            no_fault(guest)
            guest.close()
            guest = None

            guest = Guest(kernel, label + "-reboot", args.gic)
            unlock(guest)
            state = await_state(guest, lambda s: energy_state(s, True), "energy preference must survive authenticated reboot")
            report["encrypted_energy_persistence_across_reboot"] = True
            report["lock_private_count_zero_and_off_blank"] = True
            ui = GuestUi(guest, display)
            report["encrypted_assistant_persistence_across_reboot"] = await_assistant(guest, True, True)
            verify_home_search_without_engine(guest, ui, enabled=True, voice=True)
            report["assistant_home_search_survives_reboot"] = True
            # Restore the original preference in the disposable fixture too.
            guest.send("ui controls", "Some(Controls)")
            time.sleep(.3)
            ui.click(*control_target(guest.desktop(), "EnergySaver"))
            await_state(guest, lambda s: energy_state(s, False), "leaving energy mode must restore Maximum")
            report["energy_exit_restores_preferred_profile"] = True
            no_fault(guest)
        finally:
            if guest:
                guest.close()
            os.environ.pop("GEN_OS_DISK", None)
    report["passed"] = True
    report_path.write_text(json.dumps(report, indent=2) + "\n")
    print("PASS: real windowed native task lifecycle, notification center, durable energy/Assistant preferences, Search fallback and locked cover", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gic", type=int, choices=(2, 3), default=3)
    parser.add_argument("--screen", default="480x800")
    parser.add_argument("--kernel", type=Path, help="reuse the final validated normal QEMU image")
    parser.add_argument("--label", help="distinct artifact prefix, preserving previous binary-bound proofs")
    args = parser.parse_args()
    if args.label and not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}", args.label):
        parser.error("--label must be a simple artifact name of at most 64 characters")
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK and GEN_OS_NETWORK: this scenario provisions only its own disposable disk")
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)
