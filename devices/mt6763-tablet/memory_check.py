"""Prepare an isolated, native MMU checkpoint; never opens a USB device."""
import fcntl
import json
from pathlib import Path
import secrets
import subprocess
import sys

import port

sys.path.insert(0, str(port.ROOT / "scripts"))
from check_elf import check_window
from device_support.catalog import load
from device_support.probe_image import package_probe
from device_support.probe_profile import ProbeProfile
from device_support.probe_session import extract
from device_support.discovery.bundle import read as bounded_read

MANIFEST = port.BOARD / "memory-probe" / "Cargo.toml"


def prepare(snapshot, output, *, hardware_survey=False, timer_irq=False, entropy_survey=False):
    port.require_isolated_profile()
    plan = port.read_plan()
    if next(stage for stage in plan["milestones"] if stage["id"] == "entry")["state"] != "hardware-verified":
        raise ValueError("The exact board entry must be verified before preparing its native MMU check")
    if entropy_survey:
        if next((stage for stage in plan["milestones"] if stage["id"] == "timer-checkpoint"), {}).get("state") != "hardware-verified":
            raise ValueError("The native timer IRQ checkpoint must pass before testing the RNG firmware ABI")
        import rng_check
        rng_check.run(snapshot)
        timer_irq = True
    if timer_irq:
        checkpoint = next((stage for stage in plan["milestones"] if stage["id"] == "watchdog-checkpoint"), {})
        proof = port.BOARD / checkpoint.get("hardware_evidence", "missing")
        if (checkpoint.get("state") != "hardware-verified" or not proof.resolve().is_relative_to(port.BOARD)
                or proof.stat().st_size > 65536):
            raise ValueError("A restored, hardware-verified watchdog/GIC checkpoint is required before timer IRQs")
        observed = json.loads(bounded_read(proof, 65536))
        facts = observed.get("observation", {})
        if (observed.get("device") != "mt6763-tablet" or observed.get("restoration", {}).get("restore_pending") is not False
                or observed.get("restoration", {}).get("full_partition_readback_verified") is not True
                or facts.get("watchdog_progress_verified") is not True or facts.get("gic_readonly_survey_verified") is not True
                or facts.get("gic_distributor_control") != 0x12 or facts.get("gic_redistributor_typer") != 0):
            raise ValueError("The timer checkpoint requires this board's exact observed non-secure GIC handoff")
        hardware_survey = True
    device = load("mt6763-tablet")
    contract = ProbeProfile.load(device)
    output = Path(output)
    if output.exists() or output.with_suffix(".json").exists():
        raise ValueError("Choose new image paths; previous diagnostics are immutable")
    session = secrets.token_hex(16)
    env = port.environment()
    env["OGEN_PROBE_SESSION"] = session
    workload = 15 if hardware_survey else 0
    env["OGEN_SURVEY_SECONDS"] = str(workload)
    subprocess.run(["cargo", "fmt", "--manifest-path", str(MANIFEST), "--", "--check"],
                   cwd=port.ROOT, env=env, check=True)
    port.CACHE.mkdir(parents=True, exist_ok=True)
    args = ["--locked", "--offline", "--release", "--target", port.TARGET,
            "--manifest-path", str(MANIFEST), "--target-dir", str(port.CACHE)]
    if hardware_survey:
        args += ["--features", "entropy-survey" if entropy_survey else "timer-irq" if timer_irq else "hardware-survey"]
    with (port.CACHE / ".memory-build.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        for action, extra in (("clippy", ["--", "-D", "warnings"]), ("build", [])):
            subprocess.run(["cargo", action, *args, *extra], cwd=port.ROOT, env=env, check=True)
        elf = port.CACHE / port.TARGET / "release" / "ogen-t40-memory-probe"
        check_window(elf, contract.load_address, contract.load_address + contract.maximum_memory_bytes,
                     name="T40 native memory diagnostic only")
        raw = port.binary_artifact(elf, port.CACHE)
        if extract(raw.read_bytes()) != session:
            raise RuntimeError("Compiled diagnostic session differs from its prepared context")
        metadata = package_probe(device, raw, Path(snapshot) / "boot.img", output,
                                 stock_recovery=Path(snapshot) / "recovery.img", mode="trace",
                                 trace_workload_seconds=workload + (2 if timer_irq else 0) + (2 if entropy_survey else 0))
        if metadata["diagnostic_session"] != session:
            raise RuntimeError("Packaged diagnostic session differs from its native executable")
    return output
