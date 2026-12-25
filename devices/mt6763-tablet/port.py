#!/usr/bin/env python3
"""Local T40 port development. No USB command or partition write is exposed.

Builds reuse the existing small diagnostic caches. The Rust development crate
has its own workspace/lock and cannot select a production OS platform.
"""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

BOARD = Path(__file__).resolve().parent
ROOT = BOARD.parents[1]
MANIFEST = BOARD / "port" / "Cargo.toml"
CACHE = ROOT / "target" / "device-probe" / "port-contracts"
TARGET = "aarch64-unknown-none-softfloat"


def read_plan(path=BOARD / "porting.json"):
    sys.path.insert(0, str(ROOT / "scripts"))
    from device_support.discovery.planning import read_port_plan
    return read_port_plan(path, device="mt6763-tablet", scopes=("tablet-only",))


def require_isolated_profile():
    profile = json.loads((BOARD / "device.json").read_text())
    if (profile.get("id") != "mt6763-tablet" or profile.get("status") != "research"
            or profile.get("kernel") is not None or profile["deployment"]["adapter"] != "unavailable"
            or profile["deployment"]["persistent_writes"] is not False):
        raise ValueError("This kit requires the isolated research profile, not a production BSP")


def environment():
    env = os.environ.copy()
    local = ROOT / ".tools" / "rust" / "bin"
    if (local / "cargo").is_file():
        env["PATH"] = str(local) + os.pathsep + env.get("PATH", "")
    if (ROOT / ".tools" / "cargo-home").is_dir():
        env.setdefault("CARGO_HOME", str(ROOT / ".tools" / "cargo-home"))
    return env


def qemu_model():
    """Host-only ARM CPU test runner; never selects a physical deployment."""
    env = environment()
    local = ROOT / ".tools" / "qemu" / "usr"
    qemu = os.environ.get("QEMU") or shutil.which("qemu-system-aarch64")
    if not qemu:
        qemu = str(local / "bin" / "qemu-system-aarch64")
    if Path(qemu) == local / "bin" / "qemu-system-aarch64":
        env["LD_LIBRARY_PATH"] = str(local / "lib" / "x86_64-linux-gnu") + os.pathsep + env.get("LD_LIBRARY_PATH", "")
        env["QEMU_MODULE_DIR"] = str(local / "lib" / "x86_64-linux-gnu" / "qemu")
    return [qemu, "-L", os.environ.get("QEMU_DATA", str(local / "share" / "qemu"))], env


def cargo(arguments):
    subprocess.run([os.environ.get("CARGO", "cargo"), *arguments],
                   cwd=ROOT, env=environment(), check=True)


def kit_arguments():
    return ["--locked", "--offline", "--manifest-path", str(MANIFEST), "--target-dir", str(CACHE)]


def verify():
    read_plan()
    require_isolated_profile()
    cargo(["fmt", "--manifest-path", str(MANIFEST), "--", "--check"])
    cargo(["test", *kit_arguments()])
    cargo(["clippy", *kit_arguments(), "--all-targets", "--", "-D", "warnings"])
    cargo(["clippy", *kit_arguments(), "--release", "--target", TARGET, "--lib", "--", "-D", "warnings"])
    subprocess.run([sys.executable, "-m", "unittest", "discover", "-s", str(BOARD / "port" / "tests"),
                    "-p", "test_*.py"], cwd=ROOT, check=True)


def build_probe(mode):
    require_isolated_profile()
    if mode not in ("trace", "visual"):
        raise ValueError("Unknown probe mode")
    cache = ROOT / "target" / ("device-probe-trace" if mode == "trace" else "device-probe")
    cache.mkdir(parents=True, exist_ok=True)
    with (cache / ".native-build.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        args = ["build", "--locked", "--offline", "--release", "--target", TARGET,
                "--target-dir", str(cache), "-p", "gen-boot-probe", "--no-default-features"]
        if mode == "trace":
            args += ["--features", "trace-only"]
        cargo(args)
        return binary_artifact(cache / TARGET / "release" / "gen-boot-probe", cache)


def binary_artifact(elf, cache):
    env = environment()
    tool = shutil.which("rust-objcopy", path=env["PATH"]) or shutil.which("llvm-objcopy", path=env["PATH"])
    if tool is None:
        candidates = list((ROOT / ".tools" / "rust" / "lib" / "rustlib").glob("*/bin/rust-objcopy"))
        if len(candidates) != 1:
            raise RuntimeError("Install rust-objcopy or llvm-objcopy on the development host")
        tool = str(candidates[0])
    rust_lib = ROOT / ".tools" / "rust" / "lib"
    if rust_lib.is_dir():
        env["LD_LIBRARY_PATH"] = str(rust_lib) + os.pathsep + env.get("LD_LIBRARY_PATH", "")
    with tempfile.TemporaryDirectory(dir=cache, prefix="raw-") as folder:
        temporary = Path(folder) / "probe.bin"
        subprocess.run([tool, "-O", "binary", str(elf), str(temporary)], cwd=ROOT, env=env, check=True)
        raw = temporary.read_bytes()
        checksum = hashlib.sha256(raw).hexdigest()
        result = cache / ("native-" + checksum + ".bin")
        if result.exists():
            if result.read_bytes() != raw:
                raise RuntimeError("Existing native artifact differs from its content address")
        else:
            temporary.rename(result)
        return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    commands.add_parser("status", help="show milestones; no hardware access")
    commands.add_parser("verify", help="host tests, no_std ARM64 checks and isolation checks")
    commands.add_parser("verify-mmu", help="exercise exact 4 KiB mappings and CPU protection faults on QEMU only")
    commands.add_parser("verify-irq", help="exercise the native vector and CPU timer IRQ handler on QEMU only")
    memory = commands.add_parser("package-memory", help="prepare one native memory checkpoint with a fresh session; no USB")
    memory.add_argument("--snapshot", type=Path, required=True)
    memory.add_argument("--output", type=Path, required=True)
    memory.add_argument("--hardware-survey", action="store_true", help="also inspect the GIC and service the inherited watchdog; tablet-only")
    memory.add_argument("--timer-irq", action="store_true", help="also check native PPI30 delivery after a verified watchdog/GIC survey")
    memory.add_argument("--entropy-survey", action="store_true", help="probe the exact observed firmware RNG ABI, without seeding cryptography")
    memory_model = commands.add_parser("verify-memory", help="execute the prepared memory binary in a QEMU model, never on USB")
    memory_model.add_argument("--image", type=Path, required=True)
    memory_model.add_argument("--dtb", type=Path, required=True)
    core_preview = commands.add_parser("package-core-preview", help="build the shared OS core in a bounded tablet-only development image; no USB")
    core_preview.add_argument("--snapshot", type=Path, required=True)
    core_preview.add_argument("--output", type=Path, required=True)
    core_preview.add_argument('--calibration-profile',type=Path,help='reuse a verified unit-bound touch calibration')
    core_preview.add_argument('--storage-info',action='store_true',help='explicit bounded read-only eMMC EXT_CSD probe')
    core_preview.add_argument('--storage-layout',action='store_true',help='explicit read-only verification of both whole GPT copies')
    core_preview.add_argument('--write-fixture',type=Path,help='private verified file fixture; permits only its two sectors in this diagnostic')
    core_preview.add_argument('--native-scene', action='store_true',
                              help='build the storage-free GPU compositor preview offline')
    core_model = commands.add_parser("verify-core-handoff", help="check the exact native core's early CPU/DTB/memory handoff on QEMU only")
    core_model.add_argument("--image", type=Path, required=True)
    core_model.add_argument("--dtb", type=Path, required=True)
    core_model.add_argument("--native-scene", action="store_true",
                            help="validate the offline GPU compositor preview")
    ram = commands.add_parser("prepare-ram-handoff", help="prepare an experimental LK DTB buffer; no USB or flashing")
    ram.add_argument("--mode", choices=("trace", "visual"), default="trace")
    ram.add_argument("--snapshot", type=Path, required=True)
    ram.add_argument("--lk", type=Path, required=True)
    ram.add_argument("--output", type=Path, required=True)
    inspect = commands.add_parser("inspect", help="validate a private local runtime DTB")
    inspect.add_argument("--dtb", type=Path, required=True)
    touch = commands.add_parser("inspect-touch", help="read the exact private original kernel's touch protocol; no USB")
    touch.add_argument("--kernel", type=Path, required=True)
    touch.add_argument("--dtb", type=Path, required=True)
    for action in ("build-probe", "package-probe"):
        command = commands.add_parser(action, help="build a diagnostic, never a complete OS image")
        command.add_argument("--mode", choices=("trace", "visual"), default="trace")
        if action == "package-probe":
            command.add_argument("--snapshot", type=Path, required=True)
            command.add_argument("--output", type=Path, required=True)
            command.add_argument("--recovery", action="store_true", help="include the original recovery overlay; no flashing")
    args = parser.parse_args(argv)
    try:
        require_isolated_profile()
        plan = read_plan()
        if args.action == "status":
            print("T40 / isolated port development / production deployment unavailable")
            for milestone in plan["milestones"]:
                print(f"{milestone['id']:14} {milestone['state']:18} {milestone['acceptance']}")
        elif args.action == "verify":
            verify()
        elif args.action == "verify-mmu":
            import mmu_check
            print(mmu_check.run())
        elif args.action == "verify-irq":
            import irq_check
            print(irq_check.run())
        elif args.action == "package-memory":
            import memory_check
            print(memory_check.prepare(args.snapshot.resolve(), args.output.resolve(), hardware_survey=args.hardware_survey,
                                       timer_irq=args.timer_irq, entropy_survey=args.entropy_survey))
        elif args.action == "verify-memory":
            import memory_qemu
            result = memory_qemu.run(args.image.resolve(), args.dtb.resolve())
            print(json.dumps({"kind": result["kind"], "image_sha256": result["image_sha256"],
                              "physical_controller_emulation": False,
                              "results": [{"entry_el": value["entry_el"], "checks_passed": value["memory_translation_checks_passed"],
                                           "table_pages": value["native_table_pages"]} for value in result["results"]]}, indent=2))
        elif args.action == "package-core-preview":
            import core_preview
            print(core_preview.prepare(args.snapshot.resolve(), args.output.resolve(),calibration_profile=args.calibration_profile,
                                       storage_info=args.storage_info,storage_layout=args.storage_layout,write_fixture=args.write_fixture,
                                       native_scene=args.native_scene, normal_boot=args.native_scene,
                                       return_to_fastboot=args.native_scene))
        elif args.action == "verify-core-handoff":
            import core_check
            from functools import partial
            validator = partial(core_check.core_preview.validate, offline_scene=True) if args.native_scene else None
            print(json.dumps(core_check.run(args.image.resolve(), args.dtb.resolve(), validator=validator), indent=2))
        elif args.action == "inspect":
            cargo(["run", *kit_arguments(), "--example", "inspect", "--", str(args.dtb.resolve())])
        elif args.action == "inspect-touch":
            import touch_check
            print(json.dumps(touch_check.inspect(args.kernel, args.dtb), indent=2))
        elif args.action == "prepare-ram-handoff":
            import ram_image
            ram_image.prepare(build_probe(args.mode), args.snapshot, args.lk, args.output, args.mode)
            print(args.output.resolve())
        else:
            raw = build_probe(args.mode)
            if args.action == "package-probe":
                sys.path.insert(0, str(ROOT / "scripts"))
                from device_support.catalog import load
                from device_support.probe_image import package_probe
                snapshot = args.snapshot.resolve()
                package_probe(load("mt6763-tablet"), raw, snapshot / "boot.img", args.output.resolve(),
                              stock_recovery=snapshot / "recovery.img" if args.recovery else None, mode=args.mode)
                print(args.output.resolve())
            else:
                print(raw)
    except (ValueError, KeyError, OSError, RuntimeError, subprocess.SubprocessError) as error:
        parser.exit(2, str(error) + "\n")


if __name__ == "__main__":
    main()

