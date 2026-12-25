#!/usr/bin/env python3
"""Check Cargo dependency boundaries, including optional/target/build edges.

This checks declared package edges, not source spelling. Dev-only dependencies
are deliberately excluded: host test instruments do not enter the OS image.
"""
import json
import os
from pathlib import Path
import shlex
import subprocess

ROOT = Path(__file__).resolve().parents[1]

# A new dependency in a foundation requires an explicit architecture review.
# These are package names from Cargo, so renaming a dependency cannot bypass it.
FOUNDATIONS = {
    "gen-boot": set(),
    "gen-system": {"zeroize"},
    "gen-terminal": {"gen-system", "zeroize"},
    "gen-graphics": set(),
    "gen-vector": {"zeroize", "roxmltree", "svgtypes", "tiny-skia-path"},
    "gen-abi": set(),
    # Volatile erasure of bounded SSID/peer projections; no allocator, crypto,
    # transport owner or service is admitted through these dependencies.
    # Connectivity values live below both HAL and UI; app-contract must never
    # depend on HAL/services, preserving a single definition without a cycle.
    "gen-hal": {"gen-graphics", "gen-system", "gen-app-contract", "zeroize"},
    "gen-app-contract": {"gen-system", "gen-vector", "zeroize"},
    "gen-policy": {"gen-app-contract"},
    "gen-uix": {"gen-app-contract"},
    "gen-ui": {"gen-system", "gen-graphics", "gen-app-contract", "gen-desktop",
               "gen-hal", "gen-policy", "gen-shell", "gen-vector", "zeroize"},
}
UI_SERVICES = {"gen-terminal", "gen-crypto", "gen-storage", "gen-network", "gen-store", "gen-update", "gen-runtime",
               "gen-host", "gen-simulator", "gen-kernel", "gen-connectivity", "gen-telephony",
               "gen-ims", "gen-media", "gen-ipsec", "gen-ike", "gen-cloud"}


def violations(metadata):
    root = Path(metadata["workspace_root"]).resolve()
    packages = {p["name"]: p for p in metadata["packages"]}
    errors = [f"missing foundation package: {name}" for name in sorted(FOUNDATIONS.keys() - packages.keys())]
    graph = {}
    for name, package in packages.items():
        deps = [d for d in package["dependencies"] if d["kind"] != "dev"]
        graph[name] = {d["name"] for d in deps}
        if name in FOUNDATIONS:
            for dep in sorted(graph[name] - FOUNDATIONS[name]):
                errors.append(f"{name} -> {dep}: undeclared foundation dependency")
        manifest = Path(package["manifest_path"]).resolve()
        if not manifest.is_relative_to(root / "crates") or name in {"gen-host", "gen-simulator"}:
            continue
        for dep in deps:
            if not dep.get("path"):
                continue
            path = Path(dep["path"]).resolve()
            if (not path.is_relative_to(root / "crates") and not path.is_relative_to(root / "vendor")) or path in {
                root / "crates/host", root / "crates/simulator"
            }:
                errors.append(f"{name} -> {dep['name']}: device/host/tool dependency in shared OS code")

    # Prevent an indirect service dependency from entering the rendering/input
    # layer through an otherwise valid facade such as shell or desktop.
    pending, seen = [("gen-ui",)], set()
    while pending:
        chain = pending.pop()
        name = chain[-1]
        if name in seen:
            continue
        seen.add(name)
        if name in UI_SERVICES:
            errors.append(" -> ".join(chain) + ": blocking service reachable from UI")
        pending.extend((*chain, child) for child in sorted(graph.get(name, ())))
    return errors


def main():
    cargo = shlex.split(os.environ.get("CARGO", "cargo"))
    result = subprocess.run(cargo + ["metadata", "--offline", "--locked", "--no-deps",
                                    "--format-version", "1"], cwd=ROOT, check=True,
                            capture_output=True, text=True)
    errors = violations(json.loads(result.stdout))
    if errors:
        raise SystemExit("Core architecture failed:\n- " + "\n- ".join(errors))
    print("PASS core architecture: foundation, device and UI/service boundaries")


if __name__ == "__main__":
    main()
