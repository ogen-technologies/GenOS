"""Full first-device survey and native test contracts, never success claims.

Every domain remains present on an unknown device. A missing adapter or an
inaccessible source is a reported gap, not an omitted test.
"""
from ..lab_adapters import ADAPTERS
from .graphics import TESTS as GPU_TESTS, test_plan


DOMAINS = (
    ("identity", "Identité, architecture et SoC",
     ("architecture", "cpuinfo", "identity"),
     ("native-cpu-id", "entry-el", "isa-features")),
    ("boot", "Firmware, chargeur et récupération",
     ("boot_arguments", "boot_header_hex", "recovery_header_hex", "boot_sha256", "recovery_sha256", "lk_sha256"),
     ("boot-abi", "native-entry", "reset", "return-to-fastboot", "normal-path", "rollback-readback",
      "independent-rescue", "failed-boot-fallback", "maintenance-without-ui")),
    ("memory", "RAM, réservations, cache et DMA",
     ("fdt", "memtotal", "memory_zones", "iomem", "page_size"),
     ("reservation-ownership", "paging-wx", "guard-pages", "cache-coherency", "dma-bounds")),
    ("interrupts", "Interruptions et timer",
     ("fdt", "interrupt_state"),
     ("timer-frequency", "timer-irq", "irq-ack", "unexpected-irq")),
    ("power", "Alimentation, batterie, charge et veille",
     ("regulator_state", "power_supplies", "gpio_state", "clock_state"),
     ("watchdog", "rail-status", "power-buttons", "charge-state", "suspend-resume", "power-off",
      "reference-charging", "native-charging", "low-battery-guard", "thermal-protection", "sustained-runtime")),
    ("display", "Dalle, affichage et GPU",
     ("display_size", "display_topology", "fb_modes", "fb_stride", "fb_bpp", "driver_bindings", "fdt", "gpu_renderer", "gpu_identity", "gpu_power"),
     ("scanout-format", "first-frame", "framebuffer-lifetime", "vblank", "gpu-isolation", *("gpu-" + t[0] for t in GPU_TESTS))),
    ("input", "Tactile, touches et capteurs d'entrée",
     ("input_capabilities", "driver_bindings", "pinmux_state", "pinconf_state", "pin_register_state", "pin_function_state", "gpio_state", "regulator_state", "clock_state"),
     ("bus-status", "pinmux", "reset", "power-rail", "firmware-ready", "contact-data", "calibration", "cancel-on-error", "hal-events")),
    ("storage", "Stockage et volumes",
     ("storage_controllers", "block_topology", "mmc_sectors", "mmc_bus_state", "mmc_card_config", "mounted_filesystems", "filesystem_config", "partition_names", "fdt"),
     ("controller-state", "card-info", "controller-id", "bounded-read", "partition-layout", "disposable-file-write", "reset-readback", "factory-encrypted-volume", "owned-volume-write", "power-loss", "encrypted-mount")),
    ("usb", "USB et protocoles de déploiement",
     ("usb_device_roles", "driver_bindings"),
     ("transport-identity", "transfer-integrity", "disconnect-recovery", "host-interruption", "lost-acknowledgement")),
    ("radios", "Modem, réseau, Wi-Fi, Bluetooth et GNSS",
     ("network_drivers", "driver_bindings", "firmware_inventory", "fdt"),
     ("firmware-contract", "radio-power", "permission-gates", "revoke-access")),
    ("media", "Caméras, audio et micro",
     ("audio_devices", "video_devices", "driver_bindings", "regulator_state", "fdt"),
     ("controller-contract", "stream-bounds", "permission-gates", "revoke-stream")),
    ("sensors", "Capteurs et thermique",
     ("sensor_devices", "thermal_state", "driver_bindings", "fdt"),
     ("sensor-contract", "thermal-read", "throttle-observation")),
    ("security", "Entropie, isolation et confidentialité",
     ("security_state", "kernel_config", "fdt"),
     ("entropy-health", "el0-isolation", "iommu-policy", "key-lifecycle", "encrypted-first-run")),
)

# Ordered stages, not a request to reboot between batches. A trusted native
# adapter may execute successive ready groups in the same bounded session.
BATCHES = (
    ("entry", (), ("identity", "boot"), ("verified-originals", "stable-reference-power", "physical-rescue", "boot-abi")),
    ("foundation", ("entry",), ("memory", "interrupts"), ("owned-memory", "controller-contracts")),
    ("platform", ("foundation",), ("power", "display"), ("mapped-resources", "bounded-reset")),
    ("input", ("platform",), ("input",), ("bus", "clock", "pinmux", "reset", "power-rail", "firmware")),
    ("storage", ("foundation",), ("storage",), ("controller-contract", "owned-test-volume")),
    ("communications", ("platform",), ("usb", "radios"), ("controller-contracts", "radio-authorization")),
    ("media-sensors", ("platform",), ("media", "sensors"), ("controller-contracts", "sensor-authorization")),
    ("integration", ("input", "storage"), ("security",), ("entropy-source", "isolated-apps", "owned-encrypted-volume")),
)

# Device-tree paths are not missing evidence on an ACPI PC. Keep the same full
# domain and native-test catalogue while asking for the applicable sources.
PC_PROBES = {
    'identity': ('architecture', 'cpuinfo', 'cpu_present', 'cpu_online'),
    'boot': ('uefi', 'acpi', 'smbios'),
    'memory': ('memtotal', 'memory_zones', 'iomem', 'acpi'),
    'interrupts': ('interrupt_state', 'acpi'),
    'display': ('display_topology', 'pci'),
    'storage': ('block_topology', 'pci'),
    'security': ('iommu_groups', 'uefi', 'kernel_config'),
}


def describe(facts, device=None):
    fields = facts.get("capture_fields", {})
    adapter = ADAPTERS.get(device)
    implemented = adapter.native_tests if adapter else frozenset()
    resources = {domain: required for _, _, domains, required in BATCHES for domain in domains}
    result = []
    for identifier, title, probes, native in DOMAINS:
        if facts.get('pc') and facts.get('architecture') == 'x86_64':
            probes = PC_PROBES.get(identifier, probes)
        collected = [key for key in probes if fields.get(key, {}).get("status") == "ok"]
        missing = [key for key in probes if key not in collected]
        tests = []
        for name in native:
            key = identifier + "." + name
            tests.append({
                "id": key,
                "status": "not-run" if key in implemented else "not-implemented",
                "implementation": "registered-board-adapter" if key in implemented else "adapter-required",
                "required_resources": list(resources[identifier]), "hardware_passed": False,
            })
        if identifier == "display":
            gpu = {t["id"]: t for t in test_plan(implemented)}
            tests = [gpu.get(t["id"], t) for t in tests]
        result.append({
            "id": identifier, "title": title, "initial_scope": "full",
            "collection_status": "collected" if not missing else "partial" if collected else "unavailable",
            "collected_probes": collected, "missing_probes": missing,
            "probes": [{"id": key, **fields.get(key, {"status": "not-collected"})} for key in probes],
            "native_tests": tests, "hardware_passed": False,
        })
    return result


def batches(domains):
    """Every test occurs once, including unimplemented tests on unknown boards."""
    by_domain = {domain["id"]: domain for domain in domains}
    result = []
    for identifier, dependencies, names, resources in BATCHES:
        tests = [test for name in names for test in by_domain[name]["native_tests"]]
        available = [test["id"] for test in tests if test["implementation"] == "registered-board-adapter"]
        result.append({
            "id": identifier, "depends_on": list(dependencies), "domains": list(names),
            "tests": [test["id"] for test in tests], "implemented_tests": available,
            "unimplemented_tests": [test["id"] for test in tests if test["id"] not in available],
            "required_resources": list(resources),
            "execution_status": "requires-validated-native-session" if available else "adapter-required",
            "session_policy": "Group ready checks in one native session; do not reboot per test",
            "hardware_passed": False,
        })
    return result
