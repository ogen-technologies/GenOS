#!/usr/bin/env python3
"""Vérifier la chaîne de compilation et la machine QEMU sans démarrer l'OS."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

if sys.version_info < (3, 11):
    sys.exit("Python 3.11 ou plus récent est requis pour lire les profils TOML.")

import tomllib
from device_support.catalog import ROOT, load

RUST_VERSION = tomllib.loads((ROOT / "rust-toolchain.toml").read_text())["toolchain"]["channel"]


def output(*args):
    return subprocess.check_output(args, cwd=ROOT, timeout=30, text=True, stderr=subprocess.STDOUT)


def check_rust(device):
    version = RUST_VERSION
    installed = output("rustc", "--version").split()[1]
    if installed != version:
        raise ValueError(f"Rust {installed} actif, version attendue {version}. Voir rust-toolchain.toml.")
    targets = [device.kernel.target]
    if device.architecture == "x86_64":
        targets.append("x86_64-unknown-uefi")
    for target in targets:
        directory = Path(output("rustc", "--print", "target-libdir", "--target", target).strip())
        if not any(directory.glob("libcore-*.rlib")):
            raise ValueError(f"Cible absente. Exécuter rustup target add --toolchain {version} {target}")
    if not shutil.which("cc"):
        raise ValueError("Compilateur hôte cc absent. Installer build-essential sur Ubuntu.")
    cargo = os.environ.get("CARGO", "cargo")
    try:
        output(cargo, "metadata", "--offline", "--locked", "--format-version", "1")
    except subprocess.CalledProcessError as error:
        raise ValueError(f"{error.output.strip()}\nVérifier le cache avec cargo fetch --locked.") from error
    print(f"Rust {installed} · {', '.join(targets)} · dépendances Cargo disponibles hors ligne")


def check_emulator(device, headless):
    pc = device.architecture == "x86_64"
    executable = os.environ.get("QEMU_X86" if pc else "QEMU") or f"qemu-system-{device.architecture}"
    machine = device.deployment.machine
    available = output(executable, "-machine", "help")
    if not any(line.split()[:1] == [machine] for line in available.splitlines()):
        raise ValueError(f"Machine {machine} absente de {executable}. Vérifier la version de QEMU.")
    if pc:
        firmware = Path(os.environ.get("OVMF_DIR", ROOT / ".tools/qemu/usr/share/OVMF"))
        for name in ("OVMF_CODE_4M.secboot.fd", "OVMF_VARS_4M.fd"):
            if not (firmware / name).is_file():
                raise ValueError(f"{name} absent. Définir OVMF_DIR vers le dossier du couple OVMF 4M.")
    elif "use-legacy-x86-rom" not in output(executable, "-device", "ramfb,help"):
        raise ValueError("Option RAMFB use-legacy-x86-rom absente. Installer QEMU 10.2 ou ultérieur.")
    if not headless and "gtk" not in output(executable, "-display", "help").splitlines():
        raise ValueError("Interface GTK absente. Installer qemu-system-gui ou utiliser --headless.")
    print(f"{output(executable, '--version').splitlines()[0]} · {machine}")
    if not headless and not (os.environ.get("DISPLAY") or os.environ.get("WAYLAND_DISPLAY")):
        print("Session graphique non détectée. Pour la console série, utiliser --headless.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", nargs="?", default="pc",
                        choices=("pc", "pc-wide", "pc-ultrawide", "mobile", "iphone", "galaxy", "tablet"))
    parser.add_argument("--headless", action="store_true", help="omettre le contrôle du module GTK")
    args = parser.parse_args()
    device = load("qemu-x86-64-uefi" if args.profile.startswith("pc") else "qemu-virt")
    failures = 0
    for check, parameters in ((check_rust, (device,)), (check_emulator, (device, args.headless))):
        try:
            check(*parameters)
        except (ValueError, OSError, subprocess.SubprocessError) as error:
            print(f"Échec du contrôle · {error}", file=sys.stderr)
            failures += 1
    return int(failures != 0)


if __name__ == "__main__":
    raise SystemExit(main())
