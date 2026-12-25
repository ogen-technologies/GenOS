"""Replay a private survey offline; normalize claims without inventing drivers."""
import json
from pathlib import Path
import re

from ..catalog import ROOT, catalogue
from ..boot_image import parse_header
from ..evidence import PROPERTIES
from . import bundle, dtb, kernel_config, storage_usage, graphics
from .transports import decode_batch, TEXT_LIMITS, TEXT_PROBES
from .dependencies import Index

DRIVERS = {
    "arm,gic-v3": ("interrupts", "kernel/src/drivers/gic.rs"),
    "arm,cortex-a15-gic": ("interrupts", "kernel/src/drivers/gic.rs"),
    "arm,pl011": ("console", "kernel/src/drivers/pl011.rs"),
    "arm,pl031": ("clock", "kernel/src/drivers/pl031.rs"),
    "mediatek,mt6735-uart": ("console-development-only", "devices/mt6763-tablet/port/src/uart.rs"),
}


def knowledge(firmware_hashes):
    result = []
    for path in sorted((ROOT / "devices" / "knowledge").glob("*.json")):
        rule = json.loads(bundle.read(path, 65536))
        if (rule.get("schema") != 1 or rule.get("kind") != "firmware-behavior"
                or not re.fullmatch(r"[a-f0-9]{64}", rule.get("firmware_sha256", ""))):
            raise ValueError("Invalid firmware knowledge record")
        if rule["firmware_sha256"] in firmware_hashes:
            result.append({"id": path.stem, "observed_sha256": rule["firmware_sha256"],
                           "behaviors": rule["behaviors"], "evidence": rule["evidence"],
                           "authority": "advisory exact-digest match; verify actual firmware before use"})
    return result


def tree_inventory(tree):
    memory, fixed, dynamic, controllers, errors = [], list(tree.reservations), [], [], []
    dependencies = Index(tree)
    root_compatibles = dtb.strings(tree.nodes["/"]["compatible"]) if tree.nodes["/"].get("compatible") else []
    for path, props in tree.nodes.items():
        active = props.get("status", b"okay\0") in (b"okay\0", b"ok\0")
        reserved = path.startswith("/reserved-memory/") and path.count("/") == 2
        is_memory = props.get("device_type") == b"memory\0"
        if reserved and "reg" not in props and props.get("status") != b"disabled\0":
            dynamic.append(path)
        regions = []
        if "reg" in props and (reserved or is_memory or "compatible" in props):
            try:
                regions = tree.regions(path)
                if reserved:
                    fixed += [{"node": path, **region} for region in regions]
                if is_memory and active:
                    memory += [{"node": path, **region} for region in regions]
                    if any(not region["physical_translation_known"] for region in regions):
                        errors.append({"node": path, "reason": "Physical memory bus translation is unresolved"})
            except ValueError as error:
                if reserved or is_memory:
                    errors.append({"node": path, "reason": str(error)})
        if "compatible" in props and active and path != "/":
            compatibles = dtb.strings(props["compatible"])
            matches = [(value, DRIVERS[value]) for value in compatibles if value in DRIVERS]
            controllers.append({"node": path, "compatible": compatibles, "declared_regions": regions,
                                "dependencies": dependencies.describe(path),
                                "generic_code_candidates": [{"compatible": value, "role": info[0], "source": info[1]}
                                                            for value, info in matches],
                                "board_runtime_verified": False})
    ordered = sorted(memory, key=lambda region: region["start"])
    if any(a["start"] + a["size"] > b["start"] for a, b in zip(ordered, ordered[1:])):
        errors.append({"reason": "Overlapping memory nodes"})
    return {"root_compatible": root_compatibles, "memory_ranges": memory,
            "declared_memory_bytes": sum(region["size"] for region in memory) if not errors else None,
            "fixed_reservations": fixed, "unresolved_reservations": dynamic,
            "controllers": controllers, "decoding_gaps": errors}


def analyze(directory):
    manifest, records = bundle.load(directory)
    items = manifest["records"]
    report = {"schema": 1, "kind": "ogen-port-analysis", "survey_adapter": manifest["adapter"],
              "survey_manifest_sha256": bundle.sha256(bundle.read(Path(directory) / "manifest.json", 65536)),
              "hardware_authenticated": False, "installation_ready": False,
              "observations": {}, "issues": [], "candidate_profiles": [], "matched_firmware_rules": []}
    facts, issues = report["observations"], report["issues"]
    if manifest["adapter"] == "adb-usb":
        if items.get("metadata", {}).get("status") != "ok":
            issues.append({"code": "metadata_unavailable", "action": "Obtain one complete read-only metadata capture"})
            metadata = {}
        else:
            metadata = decode_batch(records["metadata"])

        def value(key):
            item = metadata.get(key, {})
            return item.get("value", "").strip() if item.get("returncode") == 0 else ""

        properties = {name: value(f"property{index}") for index, name in enumerate(PROPERTIES)}
        facts["architecture"] = value("architecture") or "unknown"
        facts["declared_board"] = properties.get("ro.product.board", "")
        facts["declared_hardware"] = properties.get("ro.hardware", "")
        facts["root_already_available"] = value("identity").startswith("uid=0(")
        facts["capture_fields"] = {
            name: {"status": ("not-collected" if name not in metadata else "unavailable" if not value(name)
                              else "partial" if len(metadata[name]["value"].encode("utf-8")) >= TEXT_LIMITS.get(name, 65536) else "ok"),
                   "bytes": len(metadata.get(name, {}).get("value", "").encode("utf-8")), "source": "installed-os",
                   "returncode": metadata.get(name, {}).get("returncode")}
            for name in TEXT_PROBES}
        for key in ("fdt", "kernel_config"):
            facts["capture_fields"][key] = {"status": items.get(key,{}).get("status","not-collected"),
                                            "bytes": len(records.get(key,b"")), "source": "installed-os"}
        facts["kernel_release_claim"] = value("kernel_release")
        if items.get("kernel_config", {}).get("status") == "ok":
            try:
                facts["kernel_configuration"] = kernel_config.inspect(records["kernel_config"])
            except ValueError as error:
                issues.append({"code": "kernel_configuration_invalid", "reason": str(error)})
        facts["boot_security_claims"] = {name: properties[name] for name in properties
                                         if name.startswith("ro.boot.") and properties[name]}
        facts["runtime_context"] = {
            name: {"available": bool(value(name)),
                   "bytes": len(value(name).encode("utf-8")),
                   "possibly_truncated": len(value(name).encode("utf-8")) >= limit}
            for name, limit in (("regulator_state",32768),("clock_state",65536),
                                ("gpio_state",16384),("interrupt_state",16384),("pinmux_state",65536),
                                ("pinconf_state",32768),("pin_register_state",65536),
                                ("pin_function_state",32768))}
        bindings = []
        for line in value("driver_bindings").splitlines()[:1024]:
            columns = line.split("\t")
            if len(columns) == 3 and columns[0].startswith("/sys/bus/"):
                node = columns[2].split("/devicetree/base",1)
                bindings.append({"device_path": columns[0], "driver": columns[1].rsplit("/",1)[-1],
                                 "device_tree_node": node[1] if len(node)==2 else None,
                                 "authority": "installed-kernel binding"})
        facts["bound_drivers"] = bindings
        facts["same_boot_observed"] = (bool(value("boot_id")) and items.get("boot_id_after", {}).get("status") == "ok"
                                       and value("boot_id") == records["boot_id_after"].decode("ascii").strip())
        if not facts["same_boot_observed"]:
            issues.append({"code": "collection_coherence_unknown", "action": "Verify one device boot throughout the capture"})
        facts["storage_usage"] = storage_usage.describe(metadata, facts["capture_fields"],
                                                       same_boot=facts["same_boot_observed"])
        cpu_parts = re.findall(r"^CPU part\s*:\s*(0x[0-9a-fA-F]+)$", value("cpuinfo"), re.MULTILINE)
        facts["cpu_parts_declared_by_kernel"] = sorted(set(cpu_parts))
        facts["cpu_count_declared_by_kernel"] = len(re.findall(r"^processor\s*:", value("cpuinfo"), re.MULTILINE))
        match = re.fullmatch(r"MemTotal:\s*([0-9]+)\s*kB", value("memtotal"))
        facts["memtotal_claim_bytes"] = int(match[1]) * 1024 if match else None
        sectors = value("mmc_sectors")
        facts["mmc_capacity_claim_bytes"] = int(sectors) * 512 if sectors.isascii() and sectors.isdigit() else None
        dimensions = re.search(r"Physical size:\s*([0-9]+)x([0-9]+)", value("display_size"))
        facts["display_runtime_pixels"] = [int(dimensions[1]), int(dimensions[2])] if dimensions else None
        facts["partition_names"] = [name for name in value("partition_names").splitlines()
                                    if re.fullmatch(r"[A-Za-z0-9_-]{1,64}", name)][:256]
        facts["partition_hashes"] = {}
        for name in ("boot", "recovery", "dtbo", "lk"):
            digest = re.fullmatch(r"([a-f0-9]{64})\s+/dev/block/by-name/" + name, value(name + "_sha256"))
            if digest:
                facts["partition_hashes"][name] = digest[1]
        facts["boot_containers"] = {}
        for name in ("boot", "recovery"):
            header, size = value(name + "_header_hex"), value(name + "_bytes")
            if header and size.isascii() and size.isdigit():
                try:
                    facts["boot_containers"][name] = parse_header(bytes.fromhex(header), int(size))
                except ValueError as error:
                    issues.append({"code": "boot_format_adapter_needed", "partition": name, "reason": str(error)})
        for profile in catalogue():
            if (profile.inspection is not None and profile.inspection.board == facts["declared_board"]
                    and profile.inspection.hardware == facts["declared_hardware"]):
                report["candidate_profiles"].append({"device": profile.id, "status": profile.status,
                                                     "basis": "installed-OS selectors only; not hardware attestation"})
        if items.get("fdt", {}).get("status") == "ok":
            try:
                facts["device_tree"] = tree_inventory(dtb.parse(records["fdt"]))
            except (ValueError, UnicodeError) as error:
                issues.append({"code": "device_tree_invalid", "reason": str(error)})
        else:
            issues.append({"code": "device_tree_unavailable", "action": "Import firmware DTB or provide an appropriate read adapter"})
        tree = facts.get("device_tree", {})
        claimed, declared = facts["memtotal_claim_bytes"], tree.get("declared_memory_bytes")
        if claimed and declared and claimed > declared:
            issues.append({"code": "inflated_memory_claim", "claim_bytes": claimed, "dt_bytes": declared})
        if tree.get("unresolved_reservations"):
            issues.append({"code": "unresolved_memory_ownership", "nodes": tree["unresolved_reservations"],
                           "action": "Resolve real allocations before a production memory map"})
        report["matched_firmware_rules"] = knowledge(set(facts["partition_hashes"].values()))
    elif manifest["adapter"] == "linux-local":
        from . import linux
        observed, gaps = linux.analyze(records, items)
        facts.update(observed); issues.extend(gaps)
        if items.get('fdt',{}).get('status')=='ok':
            try: facts['device_tree']=tree_inventory(dtb.parse(records['fdt']))
            except (ValueError,UnicodeError) as error:
                issues.append({'code':'device_tree_invalid','reason':str(error)})
        if items.get('kernel_config',{}).get('status')=='ok':
            facts['kernel_configuration']=kernel_config.inspect(records['kernel_config'])
    elif manifest["adapter"] == "fastboot-usb":
        # Keep raw bootloader replies private. Parse only bounded named values.
        variables = {}
        for key, data in records.items():
            if items[key]["status"] != "ok" or re.search(rb"FAILED|error:", data, re.IGNORECASE):
                continue
            name = key.replace("partition_size_", "partition-size:").replace("_", "-")
            values = re.findall(r"^(?:\(bootloader\)\s*)?" + re.escape(name) + r":\s*(\S.{0,255})$",
                                data.decode("utf-8", errors="replace"), re.MULTILINE)
            if len(values) == 1:
                variables[name] = values[0].strip()
        facts["bootloader_variables"] = variables
        facts["architecture"] = "unknown"
        issues.append({"code": "bootloader_only", "action": "Obtain hardware tables/firmware evidence before selecting an ISA or drivers"})
    else:
        metadata=json.loads(records.get("usb_metadata",b"{}"))
        facts["usb_descriptors"]={key:metadata.get(key) for key in
                                  ("vendor_id","product_id","device_class","interfaces")}
        facts["architecture"]="unknown"
        issues.append({"code":"usb_descriptor_only","action":"Provide a named read-only OS/bootloader/firmware adapter; descriptors do not identify an ISA or board"})
    if facts.get("architecture") != "aarch64":
        issues.append({"code": "native_target_not_established", "action": "Provide an ISA-specific boot adapter; no ARM64 image inferred"})
    facts["graphics"] = graphics.inventory(facts, value("gpu_renderer") if manifest["adapter"] == "adb-usb" else "", value("gpu_identity") if manifest["adapter"] == "adb-usb" else "")
    issues.extend(facts["graphics"]["contradictions"])
    return report
