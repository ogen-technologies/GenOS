#!/usr/bin/env python3
"""Real Rust WSS/PKI/shared-stream proof against a disposable gen-node fixture.

The fixture/control/Receive credentials stay in mode0600 files. Published
reports contain only outcomes and counts. No device or personal vault is used.
"""
import argparse
import json
import os
from pathlib import Path
import ssl
import stat
import subprocess
import tempfile
import time
import urllib.parse
import urllib.request

ROOT = Path(__file__).resolve().parents[1]


def private_write(path, text):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as stream:
        stream.write(text)


def configuration(folder, fixture, name, *, token=None, ca=None, host=None,
                  close=1000, messages=2, publisher_sequence=0):
    hello = json.dumps({"type": "push.hello", "data": {
        "v": 1, "receiverId": fixture["receiverId"], "cursor": "0", "credit": 1,
    }}, separators=(",", ":"))
    path = folder / (name + ".cfg")
    private_write(path, "\n".join(map(str, [
        fixture["port"], ca or fixture["ca"], fixture["utc"],
        token or fixture["token"], hello, host or fixture["host"], close, messages,
        "", publisher_sequence,
    ])) + "\n")
    return path


def run(fixture_path, output, publisher_sequence):
    assert stat.S_IMODE(fixture_path.stat().st_mode) & 0o077 == 0
    fixture = json.loads(fixture_path.read_text())
    target = urllib.parse.urlparse(fixture["publish"])
    assert target.scheme == "https" and target.hostname in ("127.0.0.1", "localhost")
    binary = ROOT / "target/debug/examples/websocket_probe"
    assert binary.is_file(), "build gen-network example websocket_probe first"
    report = {"schema": "ogen.wss.native-proof.v1", "backend": "native gen-node fixture", "personal_vault": False}
    with tempfile.TemporaryDirectory(prefix="ogen-rust-wss-") as temporary:
        folder = Path(temporary)
        config = configuration(folder, fixture, "receive", publisher_sequence=publisher_sequence)
        process = subprocess.Popen([str(binary), str(config)], cwd=ROOT,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        try:
            deadline = time.monotonic() + 25
            while not config.with_suffix(".ready").exists():
                if process.poll() is not None:
                    out, err = process.communicate()
                    raise RuntimeError("Rust WSS failed before ready: " + (out + err)[-900:])
                assert time.monotonic() < deadline, "fixture ready deadline"
                time.sleep(0.02)
            # Publication happens only after the consumer on replica B is ready;
            # delivery therefore exercises the Mongo watcher from producer A.
            request = urllib.request.Request(fixture["publish"], data=b"{}", method="POST",
                                             headers={"x-fixture": fixture["controlToken"],
                                                      "Content-Type": "application/json"})
            with urllib.request.urlopen(request, context=ssl.create_default_context(cafile=fixture["caPem"]), timeout=20) as response:
                assert response.status == 204
                response.read(4096)
            out, err = process.communicate(timeout=30)
            assert process.returncode == 0, "Rust WSS failed: " + (out + err)[-900:]
            assert "WSS_PROBE_OK" in out and "fixture_receipt_ack=true" in out and "pong=true" in out
            receipts = list(folder.glob("receive.sealed.*"))
            assert receipts and all(0 < path.stat().st_size <= 16384 for path in receipts)
            assert f"publisher_sequence={publisher_sequence}" in out
            report["tls_name_and_chain"] = True
            report["real_shared_system_stream_after_application_epoch_retirement"] = True
            report["replica_watcher_delivery"] = True
            report["synchronised_fixture_receipt_before_ack"] = True
            report["native_ping_pong_and_close"] = True
            report["publisher_sequence_after_ready"] = publisher_sequence
        finally:
            if process.poll() is None:
                process.kill()
                process.communicate(timeout=5)

        for name, options, expected in [
            ("denied", {"token": "0" * 64, "close": 4003, "messages": 0}, True),
            ("wrong-host", {"host": "wrong.ogen.test", "messages": 0}, False),
            ("wrong-ca", {"ca": ROOT / "crates/network/tests/fixtures/ca.der", "messages": 0}, False),
        ]:
            path = configuration(folder, fixture, name, **options)
            completed = subprocess.run([str(binary), str(path)], cwd=ROOT, capture_output=True, text=True, timeout=35)
            if expected:
                assert completed.returncode == 0 and "close=4003" in completed.stdout, "denial status lost"
            else:
                assert completed.returncode != 0 and "WSS transport result: Tls" in completed.stderr, "TLS identity must fail closed"
            report[name.replace("-", "_")] = True
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(report, indent=2) + "\n")
    print("PASS: Rust WSS, native gen-node, cross-replica delivery, fixture receipt/ACK, Ping/Pong, 4003 and PKI refusals")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fixture", type=Path, required=True)
    parser.add_argument("--output", type=Path, default=ROOT / "artifacts/ecosystem-next/wss-native.json")
    parser.add_argument("--publisher-sequence", type=int, default=1,
                        help="sequence of this fixture publication; fresh fixtures start at1")
    args = parser.parse_args()
    run(args.fixture, args.output, args.publisher_sequence)
