#!/usr/bin/env python3
"""Real QEMU UI: register a Cloud account and create/rotate/revoke a key.

The HTTPS peer, SQLite fixture, certificates, identity, vault and keys are
disposable. The peer exercises the gen-node controllers and real ML-DSA/WASM
verification. This does not validate Mongo, a public ingress or deployment.
Only public UI geometry and bounded metadata are read from serial diagnostics.
"""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import time

from build_kernel import build
from display_profiles import resolve
from qemu_common import ROOT
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock
from test_certificates import certificates


@contextmanager
def environment(values):
    previous = {key: os.environ.get(key) for key in values}
    os.environ.update(values)
    try:
        yield
    finally:
        for key, value in previous.items():
            if value is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = value


def await_state(guest, predicate, description, timeout=60):
    deadline = time.monotonic() + timeout
    state = b""
    while time.monotonic() < deadline:
        state = guest.desktop()
        if predicate(state):
            return state
        time.sleep(.1)
    raise AssertionError(f"{description}: {state!r}")


def point(state, prefix, name):
    match = re.search(prefix + re.escape(name.encode())
                      + rb" x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)", state)
    if not match:
        return None
    x, y, width, height = map(int, match.groups())
    assert width > 0 and height > 0, (name, match.groups())
    return x + width // 2, y + height // 2


def click_setup(ui, name):
    state = await_state(ui.guest,
                        lambda state: point(state, rb"UI_RECT name=", name) is not None,
                        f"active account target {name}", timeout=8)
    ui.click(*point(state, rb"UI_RECT name=", name))


def click_wallet(ui, action):
    # The service/view may still own its 220ms transition. First wait for that
    # visible target; only then reveal lower controls using the real viewport.
    started = time.monotonic()
    for _ in range(16):
        state = ui.guest.desktop()
        target = point(state, rb"KEY_PORTFOLIO_TARGET action=", action)
        if target is not None:
            ui.click(*target)
            return
        if time.monotonic() - started < .7:
            time.sleep(.1)
            continue
        x, y, width, height = ui.rectangle("settings_viewport", state)
        ui.swipe((x + width // 2, y + height - 32),
                 (x + width // 2, y + 32))
    raise AssertionError(f"wallet control {action} never became visible: {state!r}")


def wallet_revision(state, *, version=None, revoked=False, empty=False):
    summary = re.search(
        rb"KEY_PORTFOLIO_STATE available=true pending=false keys=(\d+) revision=(\d+) error=(true|false)",
        state)
    if summary is None:
        return None
    assert summary[3] == b"false", "wallet service returned an error"
    if empty:
        return int(summary[2]) if int(summary[1]) == 0 else None
    key = re.search(
        rb"KEY_PORTFOLIO_KEY index=0 version=(\d+) state=(Active|Revoked) algorithm=MlDsa65(?:\s|$)",
        state)
    if (key is None or int(summary[1]) != 1 or int(key[1]) != version
            or key[2] != (b"Revoked" if revoked else b"Active")):
        return None
    return int(summary[2])


def no_fault(guest):
    for value in (b"KERNEL PANIC", b"GRAPHICS_FAILED", b"UNHANDLED EXCEPTION", b"FAULT esr="):
        assert value not in guest.output, guest.output.decode(errors="replace")


def run(args):
    label = f"cloud-gic{args.gic}"
    display = resolve(args.screen)
    subprocess.run(["cargo", "build", "--offline", "--locked", "-p", "gen-app-tool"],
                   cwd=ROOT, check=True)
    subprocess.run(["npm", "run", "build", "--prefix", "server/cloud"],
                   cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
    report = {
        "schema": 1, "gic": args.gic, "screen": args.screen,
        "public_deployment_tested": False, "mongo_tested": False,
        "personal_vault_used": False, "physical_hardware_used": False,
        "fixture": "local HTTPS, SQLite, actual gen-node controllers and ML-DSA WASM verifier",
    }
    with tempfile.TemporaryDirectory(prefix="ogen-cloud-smoke-") as directory:
        folder = Path(directory)
        certificates(folder, name="cloud.ogen.test")
        disk = folder / "system.img"
        tool("provision", disk, folder / "offline-recovery", secret=PASSWORD)
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        with (folder / "server.log").open("w+") as server_log:
            server = subprocess.Popen(
                ["node", str(ROOT / "server/cloud/dist/tests/transport-fixture.js"),
                 directory, str(port)], cwd=ROOT, stdout=server_log, stderr=server_log)
            guest = None
            try:
                deadline = time.monotonic() + 45
                while "CLOUD_TLS_FIXTURE_READY" not in (folder / "server.log").read_text():
                    if server.poll() is not None:
                        raise AssertionError((folder / "server.log").read_text())
                    if time.monotonic() >= deadline:
                        raise AssertionError("Cloud HTTPS fixture did not start")
                    time.sleep(.1)
                with environment({
                    "GEN_OS_CLOUD_CA": str(folder / "ca.der"),
                    "GEN_OS_CLOUD_HOST": "cloud.ogen.test",
                    "GEN_OS_CLOUD_IP": "10.0.2.2",
                    "GEN_OS_CLOUD_PORT": str(port),
                    "GEN_OS_DISK": str(disk),
                    "GEN_OS_NETWORK": "1",
                }):
                    kernel = build(args.gic, screen=args.screen)
                    report["kernel_sha256"] = hashlib.sha256(kernel.read_bytes()).hexdigest()
                    guest = Guest(kernel, label, args.gic)
                    unlock(guest)
                    ui = GuestUi(guest, display)
                    guest.send("ui settings", "UI: Settings")
                    time.sleep(.4)
                    ui.setting("account")
                    await_state(guest, lambda state: b"setup=true page=choices busy=false" in state,
                                "Cloud account choices")
                    click_setup(ui, "setup_register")
                    await_state(guest, lambda state: b"setup=true page=register busy=false" in state,
                                "Cloud registration form")
                    click_setup(ui, "setup_input")
                    for character in "cloudfixture":
                        guest.type_character(character)
                        time.sleep(.08)
                    click_setup(ui, "setup_primary")
                    await_state(guest,
                                lambda state: b"CLOUD_ACCOUNT active=true setup=false" in state,
                                "actual authenticated Cloud account binding")
                    no_fault(guest)
                    report["real_challenge_signature_and_account_binding"] = True
                    guest.send("ui settings", "UI: Settings")
                    time.sleep(.4)
                    ui.setting("key-portfolio", "UI: Setting(KeyPortfolio)")
                    state = await_state(guest, lambda state: wallet_revision(state, empty=True) is not None,
                                        "authenticated empty portfolio")
                    before = wallet_revision(state, empty=True)
                    click_wallet(ui, "create-signing")
                    click_wallet(ui, "confirm")
                    state = await_state(guest, lambda state: wallet_revision(state, version=1) is not None,
                                        "first locally sealed ML-DSA key")
                    created = wallet_revision(state, version=1)
                    assert created > before
                    guest.screenshot(label + "-key-created", ui.dimensions)
                    click_wallet(ui, "open0")
                    click_wallet(ui, "rotate")
                    click_wallet(ui, "confirm")
                    state = await_state(guest, lambda state: wallet_revision(state, version=2) is not None,
                                        "explicit rotation of the same key")
                    rotated = wallet_revision(state, version=2)
                    assert rotated > created
                    guest.screenshot(label + "-key-rotated", ui.dimensions)
                    click_wallet(ui, "open0")
                    click_wallet(ui, "revoke")
                    click_wallet(ui, "confirm")
                    state = await_state(guest,
                                        lambda state: wallet_revision(state, version=2, revoked=True) is not None,
                                        "explicit key revocation")
                    revoked = wallet_revision(state, version=2, revoked=True)
                    assert revoked > rotated
                    guest.screenshot(label + "-key-revoked", ui.dimensions)
                    report["portfolio_revisions"] = {"empty": before, "created": created,
                                                     "rotated": rotated, "revoked": revoked}
                    report["one_key_created_rotated_to_v2_and_revoked"] = True
                    guest.key("f12", "DEVICE_SCREEN: Off")
                    state = guest.desktop()
                    assert b"KEY_PORTFOLIO_KEY" not in state, "locked diagnostics retained key metadata"
                    assert b"KEY_PORTFOLIO_TARGET" not in state, "locked portfolio retained actions"
                    assert b"locked=true" in guest.status()
                    no_fault(guest)
                    report["lock_retires_portfolio_metadata_and_actions"] = True
            finally:
                if guest is not None:
                    guest.close()
                server.terminate()
                try:
                    server.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    server.kill()
                    server.wait()
                server_log.flush()
                public_log = (folder / "server.log").read_bytes()
                assert len(public_log) <= 65536, "Cloud fixture exceeded its diagnostic log bound"
                (ARTIFACTS / (label + "-server.log")).write_bytes(public_log)
    report["passed"] = True
    (ARTIFACTS / (label + ".json")).write_text(json.dumps(report, indent=2) + "\n")
    print("PASS: actual Cloud signup, ML-DSA verification, sealed-key creation/rotation/revocation and lock retirement", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gic", type=int, choices=(2, 3), default=3)
    parser.add_argument("--screen", default="480x800")
    args = parser.parse_args()
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK and GEN_OS_NETWORK: disposable local fixture only")
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)
