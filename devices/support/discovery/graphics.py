"""GPU/display inventory and dependency plan. Claims never enable a driver.

No MMIO, executable snippets or flash policy is accepted from a capture. GPU
identity, GPU address translation and display translation are separate proofs.
"""
import re

TESTS = (
    ("identity", (), "GPU ID, revision and feature registers", ("power-state", "mapped-resources")),
    ("reset", ("identity",), "Bounded reset and stopped DMA", ("reset-contract", "recovery-path")),
    ("irqs", ("reset",), "GPU/job/MMU interrupt delivery and acknowledgement", ("interrupt-routing",)),
    ("memory", ("irqs",), "Private page tables, cache visibility and guarded DMA", ("owned-arena", "gpu-mmu", "cache-contract")),
    ("clear", ("memory",), "Offscreen pattern and exact readback", ("job-encoder", "readback-contract")),
    ("primitives", ("clear",), "Geometry, textures, glyphs and premultiplied blending", ("trusted-shaders",)),
    ("effects", ("primitives",), "Gradients, blur and optical glass at each profile", ("trusted-shaders",)),
    ("present", ("effects",), "Shared buffers, ordered display release and vblank", ("display-mapping", "scanout-switch", "vblank")),
    ("recovery", ("present",), "Injected hang, stopped DMA and public CPU recovery", ("cpu-fallback",)),
    ("security", ("recovery",), "Lock/revocation during queued work; no stale private frame", ("security-epoch",)),
    ("power", ("security",), "Public cover, illumination off, resume without stale pixels", ("panel-power",)),
    ("performance", ("power",), "Equal profile/resolution, cold/warm/tail latency and thermal load", ("timing", "thermal-observation")),
)


def family(value):
    value = value.lower()
    if any(s in value for s in ("bifrost", "mali-g71", "mali-g72")):
        return "mali-bifrost"
    if any(s in value for s in ("midgard", "mali-t", "malit")):
        return "mali-midgard"
    if "valhall" in value:
        return "mali-valhall"
    if "adreno" in value:
        return "adreno"
    if "virtio" in value or "virgl" in value:
        return "virtio-gpu"
    return "unknown"


def inventory(facts, renderer_claim="", identity_claim=""):
    tree = facts.get("device_tree", {})
    controllers = tree.get("controllers", [])
    gpus, display, dependencies = [], [], []
    for controller in controllers:
        compatible = controller.get("compatible", [])
        text = " ".join(compatible).lower()
        if any(s in text for s in ("mali-midgard", "mali-bifrost", "mali-valhall", "malit", "mali-t", "adreno", "virtio,gpu")):
            deps = controller.get("dependencies", {})
            gpus.append({"node": controller["node"], "compatible": compatible,
                         "family_claim": family(text), "declared_regions": controller.get("declared_regions", []),
                         "dependencies": deps, "provenance": "device-tree", "native_verified": False})
            dependencies.extend(deps.get("references", []))
        if any(s in text for s in ("disp_", "display", "dsi", "m4u", "iommu", "smi_", "panel")):
            display.append({"node": controller["node"], "compatible": compatible,
                            "dependencies": controller.get("dependencies", {}), "native_verified": False})
    # Export technical names only, never the raw installed-OS strings/logs.
    model = re.search(r"\b(?:Mali-[A-Za-z0-9-]{1,24}|Adreno[ (]*[0-9]{3,4}|virgl)\b", renderer_claim[:8192], re.I)
    model = model.group(0) if model else None
    claimed_id = re.search(r"\bgpu_id\s*[=:]\s*(0x[0-9a-fA-F]{1,8})\b", identity_claim[:16384])
    claims = []
    if model:
        claims.append({"model": model, "family": family(model), "provenance": "installed-os", "native_verified": False})
    if claimed_id:
        claims.append({"gpu_id": int(claimed_id[1], 16), "provenance": "installed-os", "native_verified": False})
    families = {g["family_claim"] for g in gpus} | {c.get("family", "unknown") for c in claims}
    families.discard("unknown")
    contradictions = []
    if len(families) > 1:
        contradictions.append({"code": "gpu-family-conflict", "families": sorted(families),
                               "next": "Read native GPU ID only after its power and MMIO contracts are qualified"})
    return {"schema": 1, "gpus": gpus, "claims": claims, "display_controllers": display,
            "contradictions": contradictions, "native_identity": None, "accelerated_ready": False,
            "display_pixels_claim": facts.get("display_runtime_pixels"),
            "mode": "cpu-until-qualified",
            "dependencies": dependencies, "native_tests": test_plan()}


def test_plan(implemented=()):
    implemented = frozenset(implemented)
    return [{"id": "display.gpu-" + name, "depends_on": ["display.gpu-" + d for d in deps],
             "acceptance": acceptance, "required_resources": list(resources),
             "implementation": "registered-board-adapter" if "display.gpu-" + name in implemented else "adapter-required",
             "status": "not-run" if "display.gpu-" + name in implemented else "not-implemented",
             "hardware_passed": False}
            for name, deps, acceptance, resources in TESTS]


def ready_batch(tests, passed=(), resources=()):
    """Select a dependency closure for one session; this never runs hardware.

    The runner must still check each predecessor's success before executing the
    next test. Passed IDs come from journal-bound native results, never claims.
    """
    passed, resources = set(passed), set(resources)
    known = {test["id"] for test in tests}
    if not passed <= known: raise ValueError("Unknown graphics evidence")
    available, blocked, scheduled = [], [], set(passed)
    for test in tests:
        if test["id"] in passed: continue
        gaps = list(set(test["required_resources"]) - resources)
        if test["implementation"] != "registered-board-adapter": gaps.append("native-adapter")
        gaps += [d for d in test["depends_on"] if d not in scheduled]
        if gaps: blocked.append({"id": test["id"], "missing": sorted(gaps)})
        else: available.append(test["id"]); scheduled.add(test["id"])
    return {"tests": available, "blocked": blocked, "abort_dependents_on_failure": True,
            "session_policy": "one bounded session for compatible ready tests; resume verified journal"}
