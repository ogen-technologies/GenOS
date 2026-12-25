#!/usr/bin/env python3
"""Build and execute the T40 page-table self-test on QEMU. Never use USB."""
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

import port

MANIFEST = port.BOARD / "mmu-test" / "Cargo.toml"


def validate_output(output, entry_el):
    expected = f"MMU4K_PASS entry_el={entry_el} faults=3 el0=denied firmware_neighbors=unmapped"
    if output.count(expected) != 1 or "MMU4K_FAIL" in output:
        raise RuntimeError("MMU self-test did not complete: " + output[-4000:])
    faults = re.findall(r"^EXPECTED_FAULT kind=([123]) esr=(0x[0-9a-f]+)$", output, re.MULTILINE)
    if faults != [("1", "0x9600004f"), ("2", "0x96000007"), ("3", "0x8600000f")]:
        raise RuntimeError("Missing or unexpected architectural fault syndromes")
    match = re.search(r"^MMU4K_ON tables=([0-9]+) bytes=([0-9]+)$", output, re.MULTILINE)
    if match is None or int(match[2]) != int(match[1]) * 4096 or not 1 <= int(match[1]) <= 32:
        raise RuntimeError("Unbounded or missing table usage")
    return {"entry_el": entry_el, "table_pages": int(match[1]), "table_bytes": int(match[2]),
            "fault_syndromes": [value for _, value in faults], "passed": True}


def run():
    port.require_isolated_profile()
    common = ["--locked", "--offline", "--release", "--target", port.TARGET,
              "--manifest-path", str(MANIFEST), "--target-dir", str(port.CACHE)]
    port.cargo(["fmt", "--manifest-path", str(MANIFEST), "--", "--check"])
    port.cargo(["clippy", *common, "--", "-D", "warnings"])
    port.cargo(["build", *common])
    elf = port.CACHE / port.TARGET / "release" / "ogen-t40-mmu-selftest"
    env = port.environment()
    qemu = os.environ.get("QEMU") or shutil.which("qemu-system-aarch64")
    local = port.ROOT / ".tools" / "qemu" / "usr"
    if not qemu and (local / "bin" / "qemu-system-aarch64").is_file():
        qemu = str(local / "bin" / "qemu-system-aarch64")
        env["LD_LIBRARY_PATH"] = str(local / "lib" / "x86_64-linux-gnu") + os.pathsep + env.get("LD_LIBRARY_PATH", "")
        env["QEMU_MODULE_DIR"] = str(local / "lib" / "x86_64-linux-gnu" / "qemu")
    if not qemu:
        raise RuntimeError("QEMU absent; CPU tests have not run")
    args = [qemu]
    data = os.environ.get("QEMU_DATA")
    if data:
        args += ["-L", data]
    elif qemu == str(local / "bin" / "qemu-system-aarch64"):
        args += ["-L", str(local / "share" / "qemu")]
    results = []
    tested_image = elf.read_bytes()
    # 1 GiB of guest RAM includes the tablet framebuffer addresses. Only touched
    # test pages consume host memory; no guest disk or persistent volume exists.
    with tempfile.TemporaryDirectory(prefix="ogen-t40-mmu-") as folder:
        staged = Path(folder) / "selftest.elf"
        staged.write_bytes(tested_image)
        staged.chmod(0o400)
        for entry_el in (1, 2):
            machine = "virt-8.2,gic-version=3" + (",virtualization=on" if entry_el == 2 else "")
            command = args + ["-machine", machine, "-cpu", "cortex-a53", "-m", "1024", "-kernel", str(staged),
                              "-nographic", "-monitor", "none", "-nic", "none", "-no-reboot"]
            result = subprocess.run(command, cwd=port.ROOT, env=env, text=True, capture_output=True, timeout=20, check=True)
            output = result.stdout + result.stderr
            results.append(validate_output(output, entry_el))
            print(output, end="", flush=True)
    report = {"schema": 1, "device": "mt6763-tablet", "kind": "qemu-only-mmu-selftest",
              "verified_at_utc": datetime.now(timezone.utc).isoformat(),
              "elf_sha256": hashlib.sha256(tested_image).hexdigest(),
              "native_tablet_execution_confirmed": False, "partition_writes": False, "results": results}
    destination = port.ROOT / "artifacts" / "devices" / "mt6763-tablet" / "mmu-selftest.json"
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(report, indent=2) + "\n")
    return destination


if __name__ == "__main__":
    print(run())
