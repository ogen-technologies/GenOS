#!/usr/bin/env python3
"""Two real QEMU profiles: UI pairing, explicit key sharing and local import.

Both guests use one identical ELF, independent disposable vaults and the same
verified TLS/Mongo/Redis peer. Only UI input and public, unlocked metadata are
used. No ticket, bearer, private key or direct service request is injected.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile
import time

from build_kernel import build
from display_profiles import resolve
from qemu_common import ROOT
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock
from smoke_cloud import await_state, click_setup, click_wallet, environment, no_fault
from smoke_ecosystem import await_visible_frame
from test_certificates import certificates

HEX = rb"[a-f0-9]{64}"
PROFILE_ALIAS = "pairingfixture"
PROFILE_ADDRESS = PROFILE_ALIAS + "@ogen-technologies.com"
REPORT_PREFIX = "ecosystem-next/cloud-pairing-completion"


def wallet_state(state):
    match = re.search(
        rb"KEY_PORTFOLIO_STATE available=(true|false) pending=(true|false) "
        rb"keys=(\d+) revision=(\d+) error=(true|false) generation=(\d+) "
        rb"page=(keys|devices|receivers|history|versions|recovery|enrollment)(?:\s|$)", state)
    if match is None:
        return None
    return {"available": match[1] == b"true", "pending": match[2] == b"true",
            "keys": int(match[3]), "revision": int(match[4]), "error": match[5] == b"true",
            "generation": int(match[6]), "page": match[7].decode()}


def key_metadata(state, index=0):
    match = re.search(
        rb"KEY_PORTFOLIO_KEY index=" + str(index).encode()
        + rb" version=(\d+) state=(Active|Revoked) algorithm=([A-Za-z0-9]+) "
        rb"local=(Available|Absent|Unknown) fingerprint=(" + HEX + rb") recipients=(\d+)(?:\s|$)", state)
    if match is None:
        return None
    return {"version": int(match[1]), "state": match[2].decode(),
            "algorithm": match[3].decode(), "local": match[4].decode(),
            "fingerprint": match[5].decode(), "recipients": int(match[6])}


def enrollment_metadata(state):
    match = re.search(
        rb"KEY_PORTFOLIO_ENROLLMENT state=(AwaitingApproval|Review|Approved|Complete) "
        rb"code=([a-f0-9]{32}) device=(" + HEX + rb") receiving=(" + HEX
        + rb") expires=(\d+)(?:\s|$)", state)
    if match is None or int(match[5]) == 0:
        return None
    return {"state": match[1].decode(), "code": match[2].decode(),
            "device": match[3].decode(), "receiving": match[4].decode(), "expires": int(match[5])}


def devices_metadata(state):
    rows = []
    for match in re.finditer(
            rb"KEY_PORTFOLIO_DEVICE index=(\d+) current=(true|false) active=(true|false) "
            rb"epoch=(\d+) fingerprint=(" + HEX + rb") receiving=(" + HEX + rb"|none)(?:\s|$)", state):
        rows.append({"index": int(match[1]), "current": match[2] == b"true", "active": match[3] == b"true",
                     "epoch": int(match[4]), "device": match[5].decode(),
                     "receiving": None if match[6] == b"none" else match[6].decode()})
    assert len({row["index"] for row in rows}) == len(rows), "duplicate device metadata index"
    return rows


def ready(state, *, page=None, connected=True):
    summary = wallet_state(state)
    return bool(summary and not summary["pending"] and not summary["error"]
                and (not connected or summary["available"])
                and (page is None or summary["page"] == page))


def require_key(guest, *, local, version=1, recipients=None, fingerprint=None):
    def matches(state):
        summary, key = wallet_state(state), key_metadata(state)
        return (ready(state, page="keys") and summary["keys"] == 1 and key is not None
                and key["version"] == version and key["state"] == "Active" and key["algorithm"] == "MlDsa65"
                and key["local"] == local and (recipients is None or key["recipients"] == recipients)
                and (fingerprint is None or key["fingerprint"] == fingerprint))
    return await_state(guest, matches, f"one authenticated v{version} key, local={local}", timeout=60)


def require_enrollment(guest, expected):
    def matches(state):
        summary, enrollment = wallet_state(state), enrollment_metadata(state)
        return bool(summary and not summary["pending"] and not summary["error"]
                    and enrollment and enrollment["state"] == expected)
    return await_state(guest, matches, f"UI enrollment {expected}", timeout=45)


def public_input(ui, value):
    """Actual default AZERTY key events, including the account-address glyphs."""
    for char in value:
        if char.isascii() and (char.isalnum() or char == " "):
            ui.guest.type_character(char)
        else:
            keys = {"@": ["alt_r", "0"], ".": ["shift", "comma"], "-": ["6"], "_": ["8"]}.get(char)
            assert keys is not None, "unsupported fixture input character"
            ui.guest.qmp("send-key", {"keys": [{"type": "qcode", "data": key} for key in keys], "hold-time": 20})
        time.sleep(.065)


def open_wallet(guest, ui, *, connected=True):
    guest.send("ui settings", "UI: Settings")
    time.sleep(.4)
    ui.setting("key-portfolio", "UI: Setting(KeyPortfolio)")
    return await_state(guest, lambda state: ready(state, page="keys", connected=connected)
                       if connected else wallet_state(state) is not None and not wallet_state(state)["pending"],
                       "portfolio entry", timeout=45)


def signup(guest, ui):
    guest.send("ui settings", "UI: Settings")
    time.sleep(.4)
    ui.setting("account")
    await_state(guest, lambda state: b"setup=true page=choices busy=false" in state, "account choices", timeout=8)
    click_setup(ui, "setup_register")
    await_state(guest, lambda state: b"setup=true page=register busy=false" in state, "registration form", timeout=8)
    click_setup(ui, "setup_input")
    public_input(ui, PROFILE_ALIAS)
    click_setup(ui, "setup_primary")
    await_state(guest, lambda state: b"CLOUD_ACCOUNT active=true setup=false" in state,
                "actual owner account binding", timeout=60)


def same_enrollment(review, offered):
    return all(review.get(field) == offered.get(field) for field in ("code", "device", "receiving"))


def other_receiver(state, offered):
    matches = [row for row in devices_metadata(state) if row["device"] == offered["device"]]
    assert len(matches) <= 1, "one proposed device resolved to multiple receivers"
    if not matches:
        return None
    row = matches[0]
    assert not row["current"] and row["active"] and row["epoch"] > 0, "receiver is not a distinct authorized device"
    assert row["receiving"] == offered["receiving"], "receiver fingerprint changed after approval"
    return row


def freeze_kernel(source, folder):
    """Retain exact, validated image bytes while another target is built."""
    kernel = folder / "gen-kernel"
    kernel.write_bytes(source.read_bytes())
    manifest = kernel.with_suffix(".json")
    manifest.write_bytes(source.with_suffix(".json").read_bytes())
    digest = hashlib.sha256(kernel.read_bytes()).hexdigest()
    assert json.loads(manifest.read_text())["sha256"] == digest, "concurrent image/manifest replacement"
    for path in (kernel, manifest):
        path.chmod(0o400)
    provenance = source.with_suffix(".provenance.json")
    identity = None
    if provenance.is_file():
        value = json.loads(provenance.read_text())
        assert value["image"]["sha256"] == digest, "provenance belongs to another image"
        identity = {name: value[name] for name in ("source_sha256", "toolchain_sha256", "configuration_sha256", "bsp_sha256")}
    return kernel, digest, identity


def peer_diagnostics(folder, destination, name):
    # Native failure stacks remain in a separate private scratch file.
    data = (folder / "server.log").read_bytes()
    public = [line[:512] for line in data.splitlines()
              if line.startswith((b"CLOUD_PUSH_NATIVE_READY", b"CLOUD_PUSH_NATIVE_FAILED"))]
    (destination / (name + "-peer.log")).write_bytes(b"\n".join(public[:8]) + b"\n")
    error = folder / "push-error.log"
    if error.is_file():
        private = Path(tempfile.mkdtemp(prefix="ogen-pairing-private-failure-"))
        private.chmod(0o700)
        saved = private / "peer-error.log"
        saved.write_bytes(error.read_bytes()[:65536])
        saved.chmod(0o600)
        print(f"CLOUD_PAIRING private_fixture_diagnostic={saved}", flush=True)


def compile_clients():
    subprocess.run(["cargo", "build", "--offline", "--locked", "-p", "gen-app-tool"], cwd=ROOT, check=True)
    cloud = ROOT / "server/cloud"
    # Source declarations are generated once by the parent release gate; this
    # harness only compiles, never modifies generated contracts or packages.
    subprocess.run(["node", "node_modules/typescript/bin/tsc", "-p", "tsconfig.json"], cwd=cloud, check=True)
    subprocess.run(["node", "node_modules/tsc-alias/dist/bin/index.js", "-p", "tsconfig.json"], cwd=cloud, check=True)


def run(args):
    infra = args.infra.resolve(strict=True)
    assert infra.is_file() and infra.stat().st_mode & 0o077 == 0, "private disposable infrastructure configuration required"
    display = resolve(args.screen)
    destination = ARTIFACTS / "ecosystem-next"
    destination.mkdir(parents=True, exist_ok=True)
    label = REPORT_PREFIX + f"-gic{args.gic}"
    report_file = ARTIFACTS / (label + ".json")
    report_file.unlink(missing_ok=True)
    if not args.skip_builds:
        compile_clients()
    report = {"schema": 1, "gic": args.gic, "screen": args.screen, "profiles": 2,
              "same_binary": True, "personal_vault_used": False, "physical_hardware_used": False,
              "private_material_observed": False, "ticket_or_session_injected": False,
              "public_deployment_tested": False, "prebuilt_kernel_test_only": args.kernel is not None,
              "fixture": "two QEMU guests; native UI/verified TLS/gen-node/Mongo/Redis; no Push publication"}
    started = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="ogen-cloud-pairing-") as directory:
        folder = Path(directory)
        if args.tls_fixture is not None:
            tls = args.tls_fixture.resolve(strict=True)
            assert tls.is_dir() and tls.stat().st_mode & 0o077 == 0, "private TLS fixture required"
            for name in ("ca.pem", "ca.der", "server.pem", "server.key"):
                shutil.copyfile(tls / name, folder / name)
            (folder / "server.key").chmod(0o600)
        else:
            certificates(folder, name="cloud.ogen.test")
        owner_disk, target_disk = folder / "owner.img", folder / "target.img"
        for name, disk in (("owner", owner_disk), ("target", target_disk)):
            tool("provision", disk, folder / (name + ".recovery"), secret=PASSWORD)
        assert owner_disk.resolve() != target_disk.resolve()
        port = args.port
        if not port:
            with socket.socket() as probe:
                probe.bind(("127.0.0.1", 0))
                port = probe.getsockname()[1]
        with (folder / "server.log").open("w+") as server_log:
            # Reuse the native Gen.init TLS fixture only as an identity/wallet
            # peer. Its unused producer key is public and no Push is enabled.
            server = subprocess.Popen(["node", str(ROOT / "server/cloud/scripts/qemu-push-fixture.cjs"),
                                       str(infra), directory, str(port), "88" * 32],
                                      cwd=ROOT / "server/cloud", stdout=server_log, stderr=server_log)
            owner = target = None
            step = "peer-readiness"
            try:
                deadline = time.monotonic() + 45
                while "CLOUD_PUSH_NATIVE_READY" not in (folder / "server.log").read_text():
                    assert server.poll() is None, "native TLS peer exited before readiness"
                    assert time.monotonic() < deadline, "native peer readiness timed out"
                    time.sleep(.1)
                report["native_mongo_redis"] = True
                trust = args.tls_fixture.resolve() if args.tls_fixture is not None else folder
                common = {"GEN_OS_CLOUD_CA": str(trust / "ca.der"), "GEN_OS_CLOUD_HOST": "cloud.ogen.test",
                          "GEN_OS_CLOUD_IP": "10.0.2.2", "GEN_OS_CLOUD_PORT": str(port), "GEN_OS_NETWORK": "1"}
                with environment(common | {"GEN_OS_DISK": str(owner_disk)}):
                    source = args.kernel.resolve(strict=True) if args.kernel else build(args.gic, screen=args.screen)
                    kernel, digest, provenance = freeze_kernel(source, folder)
                    report["kernel_sha256"] = digest
                    report["build_provenance"] = provenance
                    owner = Guest(kernel, label + "-owner", args.gic)
                step = "owner-signup"
                unlock(owner)
                source_ui = GuestUi(owner, display)
                signup(owner, source_ui)
                report["real_owner_signup"] = True
                open_wallet(owner, source_ui)
                click_wallet(source_ui, "create-signing")
                click_wallet(source_ui, "confirm")
                source_key = key_metadata(require_key(owner, local="Available", recipients=1))
                report["created_fingerprint"] = source_key["fingerprint"]
                print("CLOUD_PAIRING owner_key_created", flush=True)

                step = "target-public-proposal"
                with environment(common | {"GEN_OS_DISK": str(target_disk)}):
                    target = Guest(kernel, label + "-target", args.gic)
                unlock(target)
                target_ui = GuestUi(target, display)
                state = open_wallet(target, target_ui, connected=False)
                assert b"CLOUD_ACCOUNT active=false" in state, "target must start without an account session"
                click_wallet(target_ui, "add-device")
                click_wallet(target_ui, "focus0")
                public_input(target_ui, "Pairing Target")
                click_wallet(target_ui, "focus1")
                public_input(target_ui, PROFILE_ADDRESS)
                click_wallet(target_ui, "submit-enrollment")
                offered = enrollment_metadata(require_enrollment(target, "AwaitingApproval"))
                report["target_public_code_displayed"] = True
                print("CLOUD_PAIRING proposal_visible", flush=True)

                step = "owner-explicit-approval"
                open_wallet(owner, source_ui)
                click_wallet(source_ui, "devices")
                state = await_state(owner, lambda state: ready(state, page="devices"), "authorized device list")
                own = [row for row in devices_metadata(state) if row["current"]]
                assert len(own) == 1 and own[0]["device"] != offered["device"], "profiles must own distinct identities"
                click_wallet(source_ui, "review-device")
                click_wallet(source_ui, "focus0")
                public_input(source_ui, offered["code"])
                click_wallet(source_ui, "submit-enrollment")
                reviewed = enrollment_metadata(require_enrollment(owner, "Review"))
                assert same_enrollment(reviewed, offered), "approval must show the exact offered fingerprints and code"
                await_visible_frame(owner, source_ui.dimensions)
                owner.screenshot(label + "-review", source_ui.dimensions)
                click_wallet(source_ui, "approve-enrollment")
                click_wallet(source_ui, "confirm")
                require_enrollment(owner, "Approved")
                report["explicit_approval_matches_both_fingerprints"] = True

                step = "target-finish-fresh-login"
                click_wallet(target_ui, "poll-enrollment")
                await_state(target, lambda state: b"CLOUD_ACCOUNT active=true setup=false" in state,
                            "target key proof, completion and fresh account login", timeout=60)
                report["target_fresh_login_and_scope_change"] = True
                open_wallet(target, target_ui)
                require_key(target, local="Absent", recipients=1, fingerprint=source_key["fingerprint"])
                report["key_absent_in_target_before_share"] = True
                print("CLOUD_PAIRING target_bound_without_private_key", flush=True)

                step = "owner-chosen-share"
                open_wallet(owner, source_ui)
                click_wallet(source_ui, "open0")
                click_wallet(source_ui, "receivers")
                state = await_state(owner, lambda state: ready(state, page="receivers") and other_receiver(state, offered) is not None,
                                    "same approved target with its current receiving key")
                receiver = other_receiver(state, offered)
                click_wallet(source_ui, "receiver" + str(receiver["index"]))
                click_wallet(source_ui, "share-key")
                click_wallet(source_ui, "confirm")
                # Adding a recipient commits a new envelope version while
                # preserving the exact underlying private-key fingerprint.
                require_key(owner, local="Available", version=2, recipients=2, fingerprint=source_key["fingerprint"])
                report["explicit_share_to_selected_device"] = True

                step = "target-explicit-import"
                open_wallet(target, target_ui)
                require_key(target, local="Absent", version=2, recipients=2, fingerprint=source_key["fingerprint"])
                click_wallet(target_ui, "open0")
                click_wallet(target_ui, "import-key")
                click_wallet(target_ui, "confirm")
                imported = key_metadata(require_key(target, local="Available", version=2, recipients=2, fingerprint=source_key["fingerprint"]))
                assert imported["fingerprint"] == source_key["fingerprint"]
                report["imported_fingerprint"] = imported["fingerprint"]
                report["explicit_import_verified_local_material"] = True
                await_visible_frame(target, target_ui.dimensions)
                target.screenshot(label + "-imported", target_ui.dimensions)
                print("CLOUD_PAIRING same_key_imported", flush=True)

                step = "lock-privacy"
                for guest in (owner, target):
                    no_fault(guest)
                    guest.key("f12", "DEVICE_SCREEN: Off")
                    state = guest.desktop()
                    assert b"KEY_PORTFOLIO_KEY" not in state and b"KEY_PORTFOLIO_ENROLLMENT" not in state
                    assert b"KEY_PORTFOLIO_DEVICE" not in state and b"KEY_PORTFOLIO_TARGET" not in state
                    assert b"locked=true" in guest.status()
                report["both_locks_retire_private_portfolio_projection"] = True
                report["passed"] = True
            except BaseException:
                report["passed"] = False
                report["failure_stage"] = step
                raise
            finally:
                for guest in (target, owner):
                    if guest is not None:
                        guest.close()
                server.terminate()
                try:
                    server.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    server.kill()
                    server.wait()
                server_log.flush()
                peer_diagnostics(folder, destination, Path(label).name)
                report["elapsed_host_seconds"] = round(time.monotonic() - started, 3)
                report_file.write_text(json.dumps(report, indent=2) + "\n")
    print("PASS: same-binary QEMU pairing, explicit share/import and matching verified fingerprint", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--infra", type=Path, required=True)
    parser.add_argument("--gic", type=int, choices=(2, 3), default=3)
    parser.add_argument("--screen", default="480x800")
    parser.add_argument("--kernel", type=Path)
    parser.add_argument("--tls-fixture", type=Path)
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--skip-builds", action="store_true", help="consume the parent's already compiled clients/peer")
    args = parser.parse_args()
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK and GEN_OS_NETWORK: disposable profiles only")
    if args.kernel and (args.tls_fixture is None or not args.port):
        parser.error("--kernel requires --tls-fixture and --port matching its compiled trust configuration")
    if args.port < 0 or args.port > 65535:
        parser.error("invalid fixture port")
    run(args)
