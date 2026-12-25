"""QEMU-only execution of the exact native timer IRQ vector and CPU handler."""
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

import port

MANIFEST = port.BOARD / "irq-test" / "Cargo.toml"


def validate_output(output, entry_el):
    matches = re.findall(r"^IRQ_VECTOR_PASS entry_el=([12]) count=([0-9]+) elapsed=([0-9]+) hz=([0-9]+) unexpected=0$", output, re.MULTILINE)
    if len(matches) != 1 or "IRQ_VECTOR_FAIL" in output:
        raise RuntimeError("Native IRQ vector self-test did not complete: " + output[-2048:])
    level, count, elapsed, hz = map(int, matches[0])
    if level != entry_el or not 100 <= count <= 200 or not 1_000_000 <= hz <= 1_000_000_000 or not hz * 9 // 10 <= elapsed <= hz * 2:
        raise RuntimeError("Native IRQ vector counters or entry state differ from the test contract")
    return {"entry_el": level, "interrupts": count, "elapsed_ticks": elapsed, "timer_hz": hz, "unexpected": 0, "passed": True}


def run():
    port.require_isolated_profile()
    args = ["--locked", "--offline", "--release", "--target", port.TARGET,
            "--manifest-path", str(MANIFEST), "--target-dir", str(port.CACHE)]
    port.cargo(["fmt", "--manifest-path", str(MANIFEST), "--", "--check"])
    port.cargo(["clippy", *args, "--", "-D", "warnings"])
    port.cargo(["build", *args])
    elf = port.CACHE / port.TARGET / "release" / "ogen-t40-irq-selftest"
    raw = elf.read_bytes()
    command, env = port.qemu_model()
    results = []
    with tempfile.TemporaryDirectory(prefix="ogen-native-irq-") as folder:
        staged = Path(folder) / "irq-selftest.elf"
        staged.write_bytes(raw)
        staged.chmod(0o400)
        for entry in (1, 2):
            machine = "virt-8.2,gic-version=3" + (",virtualization=on" if entry == 2 else "")
            completed = subprocess.run(command + ["-machine", machine, "-cpu", "cortex-a53", "-m", "256",
                "-kernel", str(staged), "-nographic", "-monitor", "none", "-nic", "none", "-no-reboot"],
                cwd=port.ROOT, env=env, capture_output=True, text=True, timeout=15, check=True)
            output = completed.stdout + completed.stderr
            results.append(validate_output(output, entry))
            print(output, end="", flush=True)
    report = {"schema": 1, "kind": "qemu-only-native-irq-vector-selftest", "device_mutations": False,
              "verified_at_utc": datetime.now(timezone.utc).isoformat(), "elf_sha256": hashlib.sha256(raw).hexdigest(),
              "physical_device_emulation": False, "native_tablet_execution_confirmed": False,
              "distributor_model": "QEMU single security state, distinct from the physical tablet", "results": results}
    destination = port.ROOT / "artifacts" / "devices" / "mt6763-tablet" / "native-irq-vector-qemu.json"
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(report, indent=2) + "\n")
    return destination
