#!/usr/bin/env python3
"""Prove a disposable OVMF signature gate; never write host EFI variables.

This fixture uses its own ephemeral RSA authority. It does not enroll a key on
a physical PC, publish a signing authority, or qualify a production EFI chain.
The prepared loader must already belong to the selected verified QEMU recipe.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from device_support.catalog import ROOT
from device_support.recipe import resolve_recipe
from device_support.pc import command


def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prepared", required=True, type=Path)
    parser.add_argument("--features", default="")
    parser.add_argument("--screen", choices=("1280x800", "1920x1080", "3440x1440"), default="1280x800")
    args = parser.parse_args()
    recipe = resolve_recipe("qemu-x86-64-uefi", "default", args.screen, "desktop",
                            features=tuple(filter(None, args.features.split(","))))
    report_dir = ROOT / "artifacts/ecosystem-next"
    report_dir.mkdir(parents=True, exist_ok=True)
    tools = ROOT / ".tools/qemu/usr"
    env = dict(os.environ, PYTHONPATH=str(tools / "lib/python3/dist-packages"))
    source = args.prepared.resolve(strict=True)
    record = json.loads((source / "manifest.json").read_text())
    results = []
    with tempfile.TemporaryDirectory(prefix="ogen-pc-secure-boot-") as temporary:
        root = Path(temporary)
        key, cert, variables = (root / name for name in ("fixture.key", "fixture.pem", "vars.fd"))
        subprocess.run(["/usr/bin/openssl", "req", "-new", "-x509", "-newkey", "rsa:2048",
                        "-nodes", "-sha256", "-days", "1", "-subj", "/CN=OGEN disposable VM only/",
                        "-keyout", str(key), "-out", str(cert)], check=True, capture_output=True, timeout=20)
        key.chmod(0o600)
        subprocess.run(["/usr/bin/python3", str(tools / "bin/virt-fw-vars"),
                        "--input", str(tools / "share/OVMF/OVMF_VARS_4M.fd"),
                        "--output", str(variables), "--enroll-cert", str(cert),
                        "--add-db", "3cb5dd53-48e6-45a6-a8c9-18e4d0a21443", str(cert),
                        "--no-microsoft", "--microsoft-kek", "none", "--sb"],
                       env=env, check=True, capture_output=True, timeout=20)
        signed = root / "signed.efi"
        subprocess.run([str(tools / "bin/sbsign"), "--key", str(key), "--cert", str(cert),
                        "--output", str(signed), str(source / "esp/EFI/BOOT/BOOTX64.EFI")],
                       check=True, capture_output=True, timeout=20)
        key.unlink()
        # Mutate a byte in the signed .text section, retaining the signature.
        tampered = bytearray(signed.read_bytes())
        pe = int.from_bytes(tampered[0x3c:0x40], "little")
        sections = int.from_bytes(tampered[pe + 6:pe + 8], "little")
        optional = int.from_bytes(tampered[pe + 20:pe + 22], "little")
        table = pe + 24 + optional
        for index in range(sections):
            section = table + 40 * index
            if tampered[section:section + 8].rstrip(b"\0") == b".text":
                offset = int.from_bytes(tampered[section + 20:section + 24], "little")
                if offset < table + sections * 40 or offset >= len(tampered):
                    raise ValueError("invalid PE text offset")
                tampered[offset] ^= 1
                break
        else:
            raise ValueError("PE executable text section absent")
        for name, data, admitted in (
                ("signed", signed.read_bytes(), True),
                ("tampered", tampered, False),
                ("unsigned", (source / "esp/EFI/BOOT/BOOTX64.EFI").read_bytes(), False)):
            case = root / name
            loader = case / "esp/EFI/BOOT/BOOTX64.EFI"
            loader.parent.mkdir(parents=True)
            loader.write_bytes(data)
            shutil.copyfile(source / "kernel.elf", case / "kernel.elf")
            if record.get("schema") == 2:
                for name in ("kernel.boot.elf", "kernel-payload.json"):
                    shutil.copyfile(source / name, case / name)
            shutil.copyfile(variables, case / "OVMF_VARS.secboot.fd")
            case_record = {**record, "loader_sha256": sha(loader)}
            (case / "manifest.json").write_text(json.dumps(case_record))
            disk = case / "system.img"
            with disk.open("xb") as stream:
                stream.truncate(64 * 1024 * 1024)
            log = report_dir / f"pc-secure-boot-{name}.log"
            with log.open("wb") as output:
                vm = subprocess.Popen(command(recipe, case, disk, network=False, headless=True),
                                      stdout=output, stderr=subprocess.STDOUT, cwd=ROOT)
                try:
                    deadline = time.monotonic() + 40
                    while vm.poll() is None and time.monotonic() < deadline:
                        text = log.read_text(errors="replace")
                        denied = ("Access Denied -- rejected probably by Secure Boot" in text or
                                  "Security Violation -- rejected probably by Secure Boot" in text)
                        if ((admitted and "MMU: ON" in text) or (not admitted and denied)):
                            break
                        time.sleep(0.2)
                finally:
                    if vm.poll() is None:
                        vm.terminate()
                    try:
                        vm.wait(timeout=3)
                    except subprocess.TimeoutExpired:
                        vm.kill()
                        vm.wait(timeout=3)
            text = log.read_text(errors="replace")
            entered = "OGEN UEFI / signed x86-64 kernel" in text
            flags = ("public boot flag 0: status=0 bytes=1 value=1" in text
                     and "public boot flag 1: status=0 bytes=1 value=0" in text)
            authenticated = "OGEN UEFI kernel authenticated" in text
            kernel_entered = "GEN OS " in text and "MMU: ON" in text
            denied = ("Access Denied -- rejected probably by Secure Boot" in text or
                      "Security Violation -- rejected probably by Secure Boot" in text)
            ok = (entered and flags and authenticated and kernel_entered) if admitted else (
                not entered and denied)
            results.append({"case": name, "passed": ok, "loader_entered": entered,
                            "kernel_authenticated": authenticated, "kernel_entered": kernel_entered,
                            "loader_sha256": sha(loader), "log": str(log.relative_to(ROOT))})
    report = {"schema": "ogen.pc.secure-boot-fixture.v1", "scope": "disposable-qemu-only",
              "production_authority_qualified": False, "host_firmware_mutations": False,
              "os_ui_qualified": False,
              "kernel_sha256": record["kernel_sha256"], "checks": results}
    (report_dir / "pc-secure-boot.json").write_text(json.dumps(report, indent=2) + "\n")
    if not all(item["passed"] for item in results):
        raise SystemExit("Secure Boot fixture failed; see artifacts/ecosystem-next/pc-secure-boot.json")
    print("Secure Boot VM: signed accepted, modified and unsigned refused; no host EFI writes")


if __name__ == "__main__":
    main()
