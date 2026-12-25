#!/usr/bin/env python3
"""Prepare isolated, checksum-verified PC tools; never install host packages.

APT package hashes come from the host's authenticated package indexes. Rust
components use the official HTTPS distribution and its SHA-256 sidecar. The
compiler and the existing ARM target are preserved.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tarfile
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / ".tools"
RUST_VERSION = "1.93.0"
RUST_TARGETS = ("x86_64-unknown-none", "x86_64-unknown-uefi")
DEBIAN_PACKAGES = ("qemu-system-x86", "ovmf-generic", "seabios", "ipxe-qemu",
                   "sbsigntool", "python3-virt-firmware", "python3-pefile")
MAX_DOWNLOAD_BYTES = 128 * 1024 * 1024


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def download(url: str, path: Path, sha256: str) -> None:
    if path.is_file() and digest(path) == sha256:
        return
    if len(sha256) != 64 or any(c not in "0123456789abcdef" for c in sha256):
        raise ValueError("invalid distribution checksum")
    partial = path.with_suffix(path.suffix + ".partial")
    try:
        with urllib.request.urlopen(url, timeout=30) as response:
            if not response.url.startswith("https://"):
                raise ValueError("insecure distribution redirect")
            with partial.open("wb") as output:
                size = 0
                while chunk := response.read(1024 * 1024):
                    size += len(chunk)
                    if size > MAX_DOWNLOAD_BYTES:
                        raise ValueError("distribution exceeds download bound")
                    output.write(chunk)
        if digest(partial) != sha256:
            raise ValueError(f"checksum mismatch: {path.name}")
        partial.replace(path)
    finally:
        partial.unlink(missing_ok=True)


def apt_package(name: str) -> dict[str, str]:
    output = subprocess.check_output(["apt-cache", "show", name], text=True)
    first = output.split("\n\n", 1)[0]
    fields = dict(line.split(": ", 1) for line in first.splitlines() if ": " in line)
    if fields.get("Package") != name:
        raise ValueError(f"package metadata missing: {name}")
    filename = fields["Filename"]
    if not filename.startswith("pool/") or ".." in Path(filename).parts:
        raise ValueError("invalid package distribution path")
    return {
        "name": name,
        "version": fields["Version"],
        "filename": filename,
        "sha256": fields["SHA256"],
        "url": "https://archive.ubuntu.com/ubuntu/" + filename,
    }


def rust_checksum(url: str) -> str:
    with urllib.request.urlopen(url + ".sha256", timeout=30) as response:
        return response.read(512).decode("ascii").split()[0]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prepare", action="store_true", help="download and prepare local tools")
    args = parser.parse_args()
    packages = [apt_package(name) for name in DEBIAN_PACKAGES]
    rust = [{"target": target, "url": (
        f"https://static.rust-lang.org/dist/rust-std-{RUST_VERSION}-{target}.tar.xz"
    )} for target in RUST_TARGETS]
    if not args.prepare:
        print(json.dumps({"rust": rust, "packages": packages}, indent=2))
        return
    compiler = TOOLS / "rust/bin/rustc"
    version = subprocess.check_output([str(compiler), "--version"], text=True)
    if version.split()[1] != RUST_VERSION:
        raise ValueError("PC target components must match the local compiler exactly")
    cache = TOOLS / "pc-downloads"
    cache.mkdir(parents=True, exist_ok=True)
    report = ROOT / "artifacts/ecosystem-next/pc-tools.json"
    previous = json.loads(report.read_text()) if report.is_file() else {}
    for package in packages:
        path = cache / Path(package["filename"]).name
        print(f"Preparing {package['name']} {package['version']}", flush=True)
        download(package["url"], path, package["sha256"])
        subprocess.run(["dpkg-deb", "--extract", str(path), str(TOOLS / "qemu")], check=True)
    for component in rust:
        path = cache / component["url"].rsplit("/", 1)[1]
        sha256 = rust_checksum(component["url"])
        component["sha256"] = sha256
        print(f"Preparing Rust {component['target']}", flush=True)
        download(component["url"], path, sha256)
        installed = TOOLS / "rust/lib/rustlib" / component["target"] / "lib"
        recorded = next((c for c in previous.get("rust", [])
                         if c.get("target") == component["target"]), {})
        if installed.is_dir() and any(installed.glob("libcore-*.rlib")) and recorded == component:
            # Do not uninstall an already verified component while another
            # target is compiling with the shared toolchain.
            continue
        with tarfile.open(path) as archive:
            expected = path.name.removesuffix(".tar.xz")
            if any(not m.name.startswith(expected + "/") and m.name != expected for m in archive):
                raise ValueError("invalid Rust component archive")
            archive.extractall(cache, filter="data")
        subprocess.run([
            "sh", str(cache / expected / "install.sh"),
            "--prefix=" + str(TOOLS / "rust"), "--disable-ldconfig",
        ], check=True)
    report.parent.mkdir(parents=True, exist_ok=True)
    report.write_text(json.dumps({"schema": "ogen.pc.tools.v1", "rust": rust,
                                  "packages": packages}, indent=2) + "\n")
    environment = os.environ.copy()
    libraries = str(TOOLS / "qemu/usr/lib/x86_64-linux-gnu")
    environment["LD_LIBRARY_PATH"] = libraries + ":" + environment.get("LD_LIBRARY_PATH", "")
    subprocess.run([str(TOOLS / "qemu/usr/bin/qemu-system-x86_64"), "--version"],
                   check=True, env=environment)
    print("PC tools prepared in .tools; host packages unchanged", flush=True)


if __name__ == "__main__":
    main()
