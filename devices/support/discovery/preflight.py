"""Offline image checks against observed format and exact firmware knowledge.

Passing checks is not native boot proof, installation readiness or a flash API.
"""
import hashlib
from pathlib import Path

from ..boot_image import inspect_image
from .analysis import analyze


def check(directory, image):
    report = analyze(directory)
    container = inspect_image(image)
    issues = []
    kernel = container["components"]["kernel"]
    observations = report["observations"]
    original = observations.get("boot_containers", {}).get("boot")
    if original:
        expected = original["components"]["kernel"]["declared_load_address"]
        if kernel.get("declared_load_address") != expected:
            issues.append({"code": "load_address_differs_from_observed_handoff", "expected": expected})
        if container["format"] != original["format"] or container["page_bytes"] != original["page_bytes"]:
            issues.append({"code": "container_differs_from_observed_format"})
    for rule in report["matched_firmware_rules"]:
        for behavior in rule["behaviors"]:
            minimum = behavior.get("minimum_kernel_bytes")
            if minimum is not None and kernel["bytes"] < minimum:
                issues.append({"code": "known_firmware_kernel_underflow", "rule": rule["id"],
                               "actual_kernel_bytes": kernel["bytes"], "minimum_kernel_bytes": minimum})
    with Path(image).open("rb") as stream:
        checksum = hashlib.file_digest(stream, "sha256").hexdigest()
    return {"schema": 1, "kind": "ogen-image-preflight", "image_sha256": checksum,
            "container": container, "issues": issues, "known_checks_passed": not issues,
            "known_firmware_matches": len(report["matched_firmware_rules"]),
            "observed_boot_format_available": bool(original),
            "native_boot_confirmed": False, "installation_ready": False, "device_mutations": False}
