"""Port dependency plans and non-executable candidate generation.

Discovery may produce research scaffolding. Only the existing independent BSP
build/deployment contract can permit production; no survey can promote it.
"""
import json
from pathlib import Path
import re

from ..catalog import ROOT, identifier, load
from . import bundle
from .analysis import analyze

STAGES = (
    ("baseline-power", (), "Measure actual charging, stable supply and maintenance access under the reference system; percentage alone is insufficient."),
    ("recovery", ("baseline-power",), "Exact backups readable, independent physical rescue and restoration rehearsed; preserve the last working recovery path."),
    ("handoff", ("recovery",), "Fresh native CPU execution, independent of USB acknowledgements."),
    ("entry", ("handoff",), "CPU entry state, hardware tables and timer measured natively."),
    ("memory", ("entry",), "Resolve all reservations and ownership; validate image, stack, heap and DMA."),
    ("paging", ("memory",), "Native W^X, guard pages, firmware exclusions and EL0 isolation verified."),
    ("interrupts", ("entry", "memory"), "Interrupt controller and timer initialized and acknowledged natively."),
    ("display", ("memory", "interrupts"), "Real scanout, synchronization and panel lifetime validated."),
    ("power", ("interrupts",), "Native charging in runtime/screen-off/charge mode, protection, watchdog, buttons, shutdown and wake measured."),
    ("input", ("display", "power"), "Exact touch/input controller and firmware integrated with neutral HAL events."),
    ("storage", ("memory", "power"), "Bounded device-owned volume with reliable I/O and recovery."),
    ("entropy", ("entry",), "Actual entropy source established; never timer or serial-derived."),
    ("integration", ("paging", "input", "storage", "entropy"), "Shared OS, app isolation and encrypted first-run contracts validated."),
    ("maintenance", ("integration", "power", "recovery"), "Maintenance without candidate UI, failed-boot fallback, host interruption and storage fault injection verified; sustained power/thermal test passed."),
    ("deployment", ("maintenance",), "Current unit/firmware/candidate/rollback evidence admitted by Device Lab safety gates before userdata conversion or permanent boot."),
)


def read_port_plan(path, *, device, scopes=("device-port",)):
    plan = json.loads(bundle.read(path, 65536))
    if plan.get("schema") != 1 or plan.get("device") != device or plan.get("scope") not in scopes:
        raise ValueError("Wrong board or porting schema")
    stages = plan.get("milestones")
    if not isinstance(stages, list) or not 1 <= len(stages) <= 128:
        raise ValueError("Invalid milestone bounds")
    known = set()
    for stage in stages:
        name = stage.get("id")
        if (not isinstance(name, str) or re.fullmatch(r"[a-z][a-z0-9-]{0,63}", name) is None or name in known
                or stage.get("state") not in ("missing", "observed", "host-tested", "hardware-verified")
                or not isinstance(stage.get("acceptance"), str) or not stage["acceptance"]
                or not isinstance(stage.get("depends_on"), list)
                or any(dependency not in known for dependency in stage["depends_on"])):
            raise ValueError("Invalid state, duplicate, cycle or unresolved milestone dependency")
        known.add(name)
    if not {"entry", "memory", "integration", "deployment", "recovery"} <= known:
        raise ValueError("Essential port milestones missing")
    return plan


def plan(directory, device=None):
    return plan_from_report(analyze(directory), device)


def plan_from_report(report, device=None):
    """Reuse one verified analysis inside the host pipeline; no second capture."""
    milestones = [{"id": name, "state": "missing", "depends_on": list(dependencies), "acceptance": acceptance}
                  for name, dependencies, acceptance in STAGES]
    if device is not None:
        profile = load(device)
        if profile.inspection is not None and device not in {candidate["device"] for candidate in report["candidate_profiles"]}:
            raise ValueError("Survey declarations do not match the selected profile")
        path = profile.manifest.parent / "porting.json"
        if path.is_file():
            existing = read_port_plan(path, device=device, scopes=("device-port", "tablet-only"))
            milestones = existing["milestones"]
            expected = existing.get("evidence_binding", {}).get("partition_hashes", {})
            observed = report["observations"].get("partition_hashes", {})
            binding_matches = (bool(expected) and report["observations"].get("same_boot_observed") is True
                               and all(observed.get(key) == value for key, value in expected.items()))
            if not binding_matches:
                milestones = [{**stage, "previous_state": stage["state"], "state": "missing"} for stage in milestones]
                report["issues"].append({"code": "previous_evidence_binding_unverified",
                                         "action": "Revalidate firmware/original image hashes before reusing hardware milestones"})
    complete = {stage["id"] for stage in milestones if stage["state"] == "hardware-verified"}
    ready = [stage["id"] for stage in milestones if stage["id"] not in complete and set(stage["depends_on"]) <= complete]
    return {"schema": 1, "kind": "ogen-port-work-plan", "device": device,
            "survey_manifest_sha256": report["survey_manifest_sha256"],
            "installation_ready": False, "automatic_flash_available": False,
            "issues": report["issues"], "matched_firmware_rules": report["matched_firmware_rules"],
            "platform_work": report['observations'].get('pc',{}).get('port_plan'),
            "milestones": milestones, "next_work": ready,
            "next_native_batch": {"requires_verified_board_probe_contract": True,
                                  "capabilities": ["cpu-entry", "timer-progress", "memory-reservations", "paging-protection", "reset-result"],
                                  "selection": "Only already implemented checks with proven resources; never scan arbitrary MMIO"}}


def scaffold(directory, device_id, *, root=ROOT):
    identifier(device_id)
    report = analyze(directory)
    facts = report["observations"]
    guide = bundle.read(ROOT / 'devices/_template/DEVICE_LAB.md', 65536).decode('utf-8')
    target = Path(root) / "devices" / device_id
    target.mkdir(parents=True, exist_ok=False)
    evidence = target / "evidence"
    evidence.mkdir()
    dimensions = facts.get("display_runtime_pixels")
    profile = {"schema": 1, "id": device_id, "name": device_id + " — unverified research candidate",
               "status": "research", "architecture": facts.get("architecture", "unknown"),
               "evidence": f"devices/{device_id}/evidence/discovery.json",
               "display": {"default": "x".join(map(str, dimensions)) if dimensions else "unknown", "configurable": False},
               "deployment": {"adapter": "unavailable", "persistent_writes": False},
               "blockers": [acceptance for _, _, acceptance in STAGES]}
    board, hardware = facts.get("declared_board", ""), facts.get("declared_hardware", "")
    if all(re.fullmatch(r"[a-zA-Z0-9_-]{1,64}", value) for value in (board, hardware)):
        profile["inspection"] = {"adapter": "adb-usb", "board": board, "hardware": hardware}
    # Export normalized technical facts only, never the raw DTB or metadata.
    for path, value in ((target / "device.json", profile), (evidence / "discovery.json", report),
                        (target / "porting.json", {"schema": 1, "device": device_id, "scope": "device-port",
                                                 "milestones": plan(directory)["milestones"]})):
        with path.open("x") as output:
            json.dump(value, output, indent=2, ensure_ascii=False)
            output.write("\n")
    (target / 'DEVICE_LAB.md').write_text(guide)
    return target
