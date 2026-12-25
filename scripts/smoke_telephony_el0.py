#!/usr/bin/env python3
"""Exercise SVC21–24 in real EL0 using an exclusively disposable QEMU disk."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import selectors
import subprocess
import tempfile
import time

from build_kernel import build
from graphics_backend import cache_environment
from qemu_common import ROOT, command

SENTINEL = b"OGEN DISPOSABLE EL0 TELEPHONY FIXTURE v1\n"
ARTIFACTS = ROOT / "artifacts"


def run_case(kernel: Path, gic: int, valid: bool) -> int:
    with tempfile.TemporaryDirectory(prefix="ogen-el0-telephony-") as temporary:
        disk = Path(temporary) / "disposable.img"
        marker = SENTINEL if valid else b"NOT AN OGEN TEST FIXTURE\n"
        with disk.open("xb") as stream:
            os.fchmod(stream.fileno(), 0o600)
            stream.write(marker.ljust(512, b"\0"))
            stream.truncate(8192 * 512)
        original = hashlib.sha256(disk.read_bytes()).digest()
        # services=False ensures the adapter cannot attach any environment disk
        # or network. The only block device is the exclusive tempfile above.
        args = command(kernel, gic, services=False) + [
            "-drive", f"file={disk},if=none,id=fixture,format=raw,cache=none",
            "-device", "virtio-blk-device,drive=fixture",
            "-serial", "stdio", "-display", "none",
        ]
        label = f"telephony-el0-gic{gic}-{'valid' if valid else 'refused'}"
        output = bytearray()
        process = subprocess.Popen(args, cwd=ROOT, stdin=subprocess.DEVNULL,
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                   env=cache_environment(), bufsize=0)
        expected = b"EL0_TELEPHONY complete: PASS" if valid else b"EL0_TELEPHONY fixture-refused: no writes"
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                deadline = time.monotonic() + 180
                panic_until = None
                while expected not in output:
                    if process.poll() is not None or time.monotonic() >= deadline:
                        raise AssertionError(f"QEMU did not complete {label}:\n{output.decode(errors='replace')}")
                    for key, _ in selector.select(0.1):
                        output.extend(os.read(key.fileobj.fileno(), 65536))
                    if (b"KERNEL PANIC" in output or b"FAULT esr=" in output) and panic_until is None:
                        # UART writes can split the prefix, source location and
                        # message. Drain the diagnostic before killing the VM.
                        panic_until = time.monotonic() + 0.5
                    if panic_until is not None and time.monotonic() >= panic_until:
                        raise AssertionError(output.decode(errors="replace"))
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            ARTIFACTS.mkdir(exist_ok=True)
            (ARTIFACTS / f"{label}.log").write_bytes(output)
        assert b"BOOT_READY" not in output, "fixture must halt before ordinary bootstrap"
        if not valid:
            assert hashlib.sha256(disk.read_bytes()).digest() == original, "unmarked disk was modified"
            return 0
        probes = re.findall(rb"EL0_TELEPHONY ([a-z0-9-]+): PASS", output)
        assert len(probes) == 38 and len(set(probes)) == 38, probes
        assert b"SVC21-24 performed device I/O" not in output
        return len(probes)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gic", type=int, choices=(2, 3), default=2)
    parser.add_argument("--kernel", type=Path, help="reuse an already validated el0-selftest image")
    args = parser.parse_args()
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK and GEN_OS_NETWORK; this test accepts only its disposable disk")
    kernel = args.kernel or build(args.gic, ["el0-selftest"])
    run_case(kernel, args.gic, False)
    count = run_case(kernel, args.gic, True)
    print(f"PASS: {count} real EL0 telephony probes, zero I/O during SVC21–24, unmarked disk unchanged")


if __name__ == "__main__":
    main()
