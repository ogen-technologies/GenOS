#!/usr/bin/env python3
"""Real QEMU Push: signed ELF, Cloud signup, locked spool and authenticated import.

Only a newly provisioned vault, local TLS certificates and disposable native
Mongo/Redis services are used. No notification is injected into the UI. The
producer publishes an actual ML-KEM/XGEN capsule through the gen-node Push
service; every control request validates the temporary CA and DNS identity.
"""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import shutil
import socket
import ssl
import subprocess
import tempfile
import time

from build_kernel import build
from display_profiles import resolve
from qemu_common import ROOT, TARGET
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock
from smoke_cloud import await_state, click_setup, environment, no_fault, point
from smoke_ecosystem import await_visible_frame, window_target
from test_certificates import certificates


class FixtureControl(http.client.HTTPSConnection):
    """Route loopback while retaining the certificate's actual DNS identity."""
    def connect(self):
        raw = socket.create_connection(("127.0.0.1", self.port), self.timeout)
        self.sock = self._context.wrap_socket(raw, server_hostname=self.host)


def control_request(config, path, method="GET"):
    context = ssl.create_default_context(cafile=str(Path(config["ca"]).with_suffix(".pem")))
    context.minimum_version = ssl.TLSVersion.TLSv1_3
    connection = FixtureControl(config["host"], config["port"], timeout=10, context=context)
    try:
        connection.request(method, path, body=b"" if method == "POST" else None,
                           headers={"x-fixture": config["controlToken"]})
        response = connection.getresponse()
        body = response.read(4097)
        assert len(body) <= 4096, "Push fixture response exceeded its bound"
        assert response.status == 200, f"Push fixture control returned HTTP {response.status}"
        value = json.loads(body)
        assert isinstance(value, dict), "Push fixture did not return metadata"
        return value
    finally:
        connection.close()


def await_server(config, predicate, description, timeout=30):
    deadline = time.monotonic() + timeout
    state = {}
    while time.monotonic() < deadline:
        state = control_request(config, "/fixture/state")
        if predicate(state):
            return state
        time.sleep(.1)
    raise AssertionError(f"{description}: {state}")


def latest_push_state(guest):
    matches = list(re.finditer(
        rb"PUSH_STATE enabled=(true|false) capability=(true|false) ready=(true|false) "
        rb"unlocked=(true|false) sealed=(\d+) public=(\d+) imported=(\d+)", guest.output))
    if not matches:
        return None
    values = matches[-1].groups()
    return {"enabled": values[0] == b"true", "capability": values[1] == b"true",
            "ready": values[2] == b"true", "unlocked": values[3] == b"true",
            "sealed": int(values[4]), "public": int(values[5]), "imported": int(values[6])}


def await_push(guest, predicate, description, timeout=45):
    deadline = time.monotonic() + timeout
    state = None
    while time.monotonic() < deadline:
        state = latest_push_state(guest)
        if state is not None and predicate(state):
            return state
        # Push emits a bounded public diagnostic only on an actual change.
        # Await that owner instead of repeatedly dumping the whole UI tree.
        guest.cursor = len(guest.output)
        try:
            guest.wait("PUSH_STATE ", timeout=max(.01, deadline - time.monotonic()))
            guest.wait("\n", timeout=max(.01, deadline - time.monotonic()))
        except AssertionError:
            break
    raise AssertionError(f"{description}: {state}")


def click_notification(ui, action):
    target = "notification_" + action
    state = await_state(ui.guest,
                        lambda value: point(value, rb"UI_RECT name=", target) is not None,
                        f"notification target {action}", timeout=8)
    ui.click(*point(state, rb"UI_RECT name=", target))


def irq_count(guest):
    start = len(guest.output)
    guest.send("ui stats", "NETWORK_IRQ")
    found = re.search(rb"NETWORK_IRQ supported=(true|false) count=(\d+)", guest.output[start:])
    assert found is not None and found[1] == b"true", "ARM network IRQ accounting unavailable"
    return int(found[2])


def signup(guest, ui):
    guest.send("ui settings", "UI: Settings")
    time.sleep(.4)  # The shared native window transition owns input for 320 ms.
    ui.setting("account")
    await_state(guest, lambda state: b"setup=true page=choices busy=false" in state,
                "Cloud account choices", timeout=8)
    click_setup(ui, "setup_register")
    await_state(guest, lambda state: b"setup=true page=register busy=false" in state,
                "Cloud registration form", timeout=8)
    click_setup(ui, "setup_input")
    for character in "pushfixture":
        guest.type_character(character)
        time.sleep(.08)
    click_setup(ui, "setup_primary")
    await_state(guest, lambda state: b"CLOUD_ACCOUNT active=true setup=false" in state,
                "verified Cloud account binding")


def app_registered(guest, ui):
    # Status is queried by a genuine app action, never by an OS render loop.
    # Node31 exists only after SDK Receipt::Committed/Unchanged was decoded.
    for _ in range(8):
        state = guest.desktop()
        if re.search(rb"NODE_RECT id=31 x=", state):
            return
        ui.click_node(2, "NATIVE_APP org.ogen.counter.pushfixture: Exit(0)")
    raise AssertionError("SDK notification registration never committed")


def unlock_existing(guest):
    # The shared initial-boot helper waits for BOOT_READY. A later unlock must
    # authenticate the current lock rather than await another boot marker.
    guest.send("unlock", "SECURE SESSION")
    for character in PASSWORD.decode():
        guest.qmp("send-key", {"keys": [{"type": "qcode", "data": character}], "hold-time": 20})
        time.sleep(.09)
    guest.qmp("send-key", {"keys": [{"type": "qcode", "data": "ret"}], "hold-time": 20})
    guest.wait("SYSTEM_STATE: Ready", timeout=55)
    assert b"locked=false" in guest.status()
    time.sleep(.4)


def package_fixture(folder):
    subprocess.run(["cargo", "build", "--offline", "--locked", "-p", "gen-app-tool"],
                   cwd=ROOT, check=True)
    subprocess.run(["cargo", "build", "--offline", "--locked", "--release", "--target", TARGET,
                    "--target-dir", "target/user", "-p", "gen-user-counter",
                    "--features", "notification-fixture"], cwd=ROOT, check=True)
    manifest = json.loads((ROOT / "user/counter/manifest.json").read_text())
    manifest.update({"bundle": "org.ogen.counter.pushfixture", "abi": 5,
                     "permissions": ["share", "notifications"],
                     "target": {"architecture": "aarch64", "surfaces": ["compact", "windowed"],
                                "viewport": {"minWidth": 320, "minHeight": 160,
                                             "maxWidth": 1600, "maxHeight": 1200},
                                "requiredInputs": ["touch"]}})
    manifest_file = folder / "manifest.json"
    manifest_file.write_text(json.dumps(manifest))
    signing = folder / "publisher.sealed"
    recovery = folder / "publisher.recovery"
    package = folder / "counter.ogenapp"
    tool("keygen", signing, recovery)
    tool("pack", manifest_file, ROOT / f"target/user/{TARGET}/release/gen-user-counter",
         signing, recovery, package)
    inspected = json.loads(tool("inspect", package))
    disk = folder / "system.img"
    tool("provision", disk, folder / "device.recovery", secret=PASSWORD)
    tool("install", disk, package, inspected["publisher"], secret=PASSWORD)
    tool("permission", disk, manifest["bundle"], "notifications", "always", secret=PASSWORD)
    return disk, inspected


def retain_peer_diagnostics(folder, destination):
    # The peer deliberately exposes only its readiness/error class publicly.
    # Native exception stacks may mention fixture credentials and stay private.
    log = (folder / "server.log").read_bytes()
    public = [line[:512] for line in log.splitlines()
              if line.startswith((b"CLOUD_PUSH_NATIVE_READY", b"CLOUD_PUSH_NATIVE_FAILED"))]
    (destination / "push-qemu-peer.log").write_bytes(b"\n".join(public[:8]) + b"\n")
    error = folder / "push-error.log"
    if error.is_file():
        private = Path(tempfile.mkdtemp(prefix="ogen-push-private-failure-"))
        private.chmod(0o700)
        output = private / "peer-error.log"
        with output.open("xb") as saved:
            saved.write(error.read_bytes()[:65536])
        output.chmod(0o600)
        print(f"PUSH_SMOKE private_fixture_diagnostic={output}", flush=True)


def run(args):
    infra = args.infra.resolve(strict=True)
    assert infra.stat().st_mode & 0o077 == 0, "Infrastructure credentials require a private file"
    display = resolve(args.screen)
    subprocess.run(["npm", "run", "build", "--prefix", "server/cloud"],
                   cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
    label = "ecosystem-next/push-qemu"
    destination = ARTIFACTS / "ecosystem-next"
    destination.mkdir(parents=True, exist_ok=True)
    report_file = destination / "push-qemu.json"
    report_file.unlink(missing_ok=True)
    report = {"schema": 1, "gic": args.gic, "screen": args.screen,
              "personal_vault_used": False, "physical_hardware_used": False,
              "native_mongo_redis": False, "notification_ui_injection": False,
              "fixture": "gen-node2.7.1 native Push over verified TLS; real signed ML-KEM/XGEN capsule",
              "prebuilt_kernel_test_only": args.kernel is not None}
    with tempfile.TemporaryDirectory(prefix="ogen-push-qemu-") as directory:
        folder = Path(directory)
        if args.tls_fixture is not None:
            tls = args.tls_fixture.resolve(strict=True)
            assert tls.is_dir() and tls.stat().st_mode & 0o077 == 0, "TLS fixture directory must be private"
            for name in ("ca.pem", "ca.der", "server.pem", "server.key"):
                shutil.copyfile(tls / name, folder / name)
            (folder / "server.key").chmod(0o600)
        else:
            certificates(folder, name="cloud.ogen.test")
        disk, inspected = package_fixture(folder)
        report["application_id"] = inspected["id"]
        port = args.port
        if not port:
            with socket.socket() as probe:
                probe.bind(("127.0.0.1", 0))
                port = probe.getsockname()[1]
        with (folder / "server.log").open("w+") as server_log:
            server = subprocess.Popen(
                ["node", str(ROOT / "server/cloud/scripts/qemu-push-fixture.cjs"),
                 str(infra), directory, str(port), inspected["id"]],
                cwd=ROOT / "server/cloud", stdout=server_log, stderr=server_log)
            guest = None
            config = None
            try:
                deadline = time.monotonic() + 45
                while "CLOUD_PUSH_NATIVE_READY" not in (folder / "server.log").read_text():
                    assert server.poll() is None, "Native Push fixture exited before readiness"
                    assert time.monotonic() < deadline, "Native Push fixture readiness timed out"
                    time.sleep(.1)
                control_file = folder / "push-control.json"
                assert control_file.stat().st_mode & 0o077 == 0
                config = json.loads(control_file.read_text())
                assert config["host"] == "cloud.ogen.test" and config["port"] == port
                initial = control_request(config, "/fixture/state")
                assert all(initial.get(key) == 0 for key in ("receivers", "queued", "acknowledged"))
                report["native_mongo_redis"] = True
                trust = args.tls_fixture.resolve() if args.tls_fixture is not None else folder
                with environment({"GEN_OS_CLOUD_CA": str(trust / "ca.der"),
                                  "GEN_OS_CLOUD_HOST": "cloud.ogen.test", "GEN_OS_CLOUD_IP": "10.0.2.2",
                                  "GEN_OS_CLOUD_PORT": str(port), "GEN_OS_DISK": str(disk),
                                  "GEN_OS_NETWORK": "1"}):
                    kernel = args.kernel.resolve(strict=True) if args.kernel else build(args.gic, screen=args.screen)
                    report["kernel_sha256"] = hashlib.sha256(kernel.read_bytes()).hexdigest()
                    guest = Guest(kernel, label, args.gic)
                    unlock(guest)
                    print("PUSH_SMOKE unlocked", flush=True)
                    ui = GuestUi(guest, display)
                    signup(guest, ui)
                    print("PUSH_SMOKE cloud_bound", flush=True)
                    report["verified_cloud_signup"] = True
                    guest.send("ui windowed", "UI: Home")
                    guest.send("ui apps", "UI: Applications")
                    time.sleep(.4)
                    ui.launcher_application(f"AppId({inspected['id']})",
                                            "NATIVE_APP org.ogen.counter.pushfixture: Exit(0)")
                    state = guest.desktop()
                    ui.click(*window_target(state, "maximize", f"AppId({inspected['id']})"))
                    app_registered(guest, ui)
                    print("PUSH_SMOKE channel_committed", flush=True)
                    report["sdk_registration_durable_receipt"] = True
                    state = guest.desktop()
                    ui.click(*window_target(state, "close", f"AppId({inspected['id']})"))
                    app_marker = f"app=AppId({inspected['id']})".encode()
                    await_state(guest, lambda value: app_marker not in value,
                                "the publisher app must be closed before Push")
                    guest.send("ui immersive", "UI: Home")
                    guest.send("ui controls", "Some(Controls)")
                    time.sleep(.4)
                    ui.click_target("notifications_button", "Some(Notifications)")
                    click_notification(ui, "preferences")
                    report["network_irq_before_push"] = irq_count(guest)
                    click_notification(ui, "push")
                    before = await_push(guest, lambda state: state["enabled"] and state["capability"]
                                        and state["ready"] and state["unlocked"], "registered Push receiver")
                    assert before["sealed"] == 0 and before["imported"] == 0
                    await_server(config, lambda state: state["receivers"] == 1, "durable server receiver")
                    print("PUSH_SMOKE receiver_ready", flush=True)
                    report["publisher_closed_before_receive"] = True
                    guest.key("f12", "DEVICE_SCREEN: Off")
                    await_push(guest, lambda state: not state["unlocked"] and state["capability"],
                               "ordinary lock must keep only receive authority")
                    # The background owner finishes its diagnostic before the
                    # console echoes another command into that serial line.
                    assert b"locked=true" in guest.status()
                    irq_before = irq_count(guest)
                    result = control_request(config, "/fixture/publish", "POST")
                    assert result.get("committed") is True and int(result["sequence"]) > 0
                    locked = await_push(guest, lambda state: not state["unlocked"] and state["sealed"] == 1
                                        and state["public"] == 1 and state["imported"] == 0,
                                        "sealed capsule committed while vault remains locked")
                    server_state = await_server(config, lambda state: state["queued"] == 0
                                                and state["acknowledged"] == 1,
                                                "ACK must follow the local spool commit")
                    assert b"PUSH_COMMIT pending=1" in guest.output, "missing commit-before-ACK owner evidence"
                    print("PUSH_SMOKE locked_spool_acknowledged", flush=True)
                    irq_after = irq_count(guest)
                    assert irq_after > irq_before, "delivery did not wake the ARM network IRQ owner"
                    state = guest.desktop()
                    assert b"UI_PUSH_PENDING count=1" in state
                    assert re.search(rb"UI_NOTIFICATIONS count=\d+ private_count=0 covered=true", state)
                    assert b"NODE_RECT" not in state and b"WINDOW_RECT" not in state
                    guest.screenshot(label + "-locked-off", ui.dimensions, expect_blank=True)
                    guest.key("f12", "DEVICE_SCREEN: Locked")
                    await_visible_frame(guest, ui.dimensions)
                    guest.screenshot(label + "-locked-pending", ui.dimensions)
                    report["locked_receive"] = {"sealed": locked["sealed"], "public": locked["public"],
                                                "imported": locked["imported"],
                                                "server_acknowledged": server_state["acknowledged"],
                                                "network_irq_before": irq_before, "network_irq_after": irq_after}
                    unlock_existing(guest)
                    imported = await_push(guest, lambda state: state["unlocked"] and state["sealed"] == 0
                                          and state["public"] == 0 and state["imported"] == 1,
                                          "authenticated capsule import")
                    state = await_state(guest, lambda value: b"UI_PUSH_PENDING count=0" in value
                                        and re.search(rb"UI_NOTIFICATIONS count=[1-9]\d* private_count=[1-9]\d* covered=false", value),
                                        "imported notification private projection")
                    report["unlock_import"] = imported
                    print("PUSH_SMOKE imported", flush=True)
                    guest.send("ui settings", "UI: Settings")
                    time.sleep(.4)
                    ui.setting("account")
                    click_setup(ui, "setup_sign-out")
                    click_setup(ui, "setup_primary")
                    await_state(guest, lambda value: b"CLOUD_ACCOUNT active=false" in value,
                                "explicit account sign-out")
                    revoked = await_push(guest, lambda value: not value["capability"] and not value["ready"],
                                         "sign-out must retire receive authority")
                    await_state(guest, lambda state: b"UI_PUSH_PENDING count=0" in state
                                and b"UI_NOTIFICATIONS count=0 private_count=0" in state,
                                "sign-out retires old-scope notification projections")
                    report["sign_out_revokes_local_receiver"] = revoked
                    no_fault(guest)
                    assert b"QEMU private push title" not in guest.output
                    assert b"QEMU private push body" not in guest.output
                    report["private_payload_absent_from_serial"] = True
            except BaseException:
                report["passed"] = False
                if guest is not None and latest_push_state(guest) is not None:
                    report["failure_push_state"] = latest_push_state(guest)
                    try:
                        report["network_irq_after_failure"] = irq_count(guest)
                    except Exception:
                        report["irq_diagnostic_unavailable"] = True
                if config is not None and server.poll() is None:
                    try:
                        report["peer_state_after_failure"] = control_request(config, "/fixture/state")
                    except Exception:
                        report["peer_diagnostic_unavailable"] = True
                report_file.write_text(json.dumps(report, indent=2) + "\n")
                raise
            finally:
                if guest is not None:
                    guest.close()
                server.terminate()
                try:
                    server.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    server.kill()
                    server.wait()
                retain_peer_diagnostics(folder, destination)
    report["passed"] = True
    report_file.write_text(json.dumps(report, indent=2) + "\n")
    print("PASS: real Cloud Push, locked durable spool, ARM network IRQ, authenticated import and sign-out retirement", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gic", type=int, choices=(2, 3), default=3)
    parser.add_argument("--screen", default="480x800")
    parser.add_argument("--infra", type=Path, required=True,
                        help="private env.json for owned disposable Mongo/Redis services")
    parser.add_argument("--tls-fixture", type=Path,
                        help="optional private directory of disposable certificates, retained between VM retries")
    parser.add_argument("--port", type=int, default=0, help="optional fixed loopback fixture port")
    parser.add_argument("--kernel", type=Path,
                        help="explicit non-promotable correctness test of an image built for these TLS/port inputs")
    args = parser.parse_args()
    if not 0 <= args.port <= 65535:
        parser.error("port must be 0..65535")
    if args.kernel and (args.tls_fixture is None or args.port == 0):
        parser.error("--kernel requires --tls-fixture and a fixed --port; TLS validation remains mandatory")
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK and GEN_OS_NETWORK: disposable fixture only")
    run(args)
