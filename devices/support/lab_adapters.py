"""Trusted companion adapters, separate from OS and production deployment.

Device manifests describe hardware. Only reviewed code here can register a
test runner. Survey data, USB IDs and marketing names cannot add executable
commands or grant access to MMIO, a bootloader or a partition.
"""
from dataclasses import dataclass
from pathlib import Path
from typing import Callable, TYPE_CHECKING

if TYPE_CHECKING:
    from .lab_safety import Request
    from .safety import Qualification

from .catalog import ROOT


def _mt6763_safety(request, root):
    # Fixed reviewed code, never a path supplied by an inventory or receipt.
    import importlib.util
    spec = importlib.util.spec_from_file_location(
        'ogen_t40_qualification', ROOT / 'devices/mt6763-tablet/qualification.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.evaluate(request, root)


def _mt6763_campaign(context, root):
    # Offline decoder only; its entry is fixed in reviewed code, never in data.
    import importlib.util
    spec = importlib.util.spec_from_file_location(
        'ogen_t40_campaign', ROOT / 'devices/mt6763-tablet/campaign.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.inspect(context, root)


def _mt6763_job_recovery(path, unit, root):
    # Fixed read-only owner decoder; no journal can choose executable code.
    import importlib.util
    spec = importlib.util.spec_from_file_location(
        'ogen_t40_job_recovery', ROOT / 'devices/mt6763-tablet/job_recovery.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.inspect(path, unit, root)


@dataclass(frozen=True)
class Adapter:
    offline_entry: Path
    native_entry: Path
    native_tests: frozenset[str]
    native_options: tuple[str, ...] = ()
    results_entry: Path | None = None
    snapshot_files: tuple[str, ...] = ()
    offline_checks: frozenset[str] = frozenset()
    write_offline_checks: frozenset[str] = frozenset()
    return_offline_checks: frozenset[str] = frozenset()
    normal_boot_offline_checks: frozenset[str] = frozenset()
    return_timeout_option: str | None = None
    calibration_entry: Path | None = None
    calibration_kinds: frozenset[str] = frozenset()
    probe_entry: Path | None = None
    probe_kinds: frozenset[str] = frozenset()
    probe_requires_profile: frozenset[str] = frozenset()
    graphics_entry: Path | None = None
    gpu_dependency_offline_checks: frozenset[str] = frozenset()
    gpu_identity_offline_checks: frozenset[str] = frozenset()
    gpu_reset_offline_checks: frozenset[str] = frozenset()
    gpu_irq_offline_checks: frozenset[str] = frozenset()
    gpu_memory_offline_checks: frozenset[str] = frozenset()
    gpu_dma_offline_checks: frozenset[str] = frozenset()
    gpu_clear_offline_checks: frozenset[str] = frozenset()
    gpu_job_irq_offline_checks: frozenset[str] = frozenset()
    gpu_fault_offline_checks: frozenset[str] = frozenset()
    gpu_shader_offline_checks: frozenset[str] = frozenset()
    gpu_sampled_offline_checks: frozenset[str] = frozenset()
    gpu_effects_offline_checks: frozenset[str] = frozenset()
    gpu_vertex_offline_checks: frozenset[str] = frozenset()
    gpu_raster_offline_checks: frozenset[str] = frozenset()
    gpu_materials_offline_checks: frozenset[str] = frozenset()
    display_irq_offline_checks: frozenset[str] = frozenset()
    display_path_offline_checks: frozenset[str] = frozenset()
    display_update_offline_checks: frozenset[str] = frozenset()
    gpu_scanout_offline_checks: frozenset[str] = frozenset()
    display_stream_offline_checks: frozenset[str] = frozenset()
    native_scene_offline_checks: frozenset[str] = frozenset()
    charger_read_offline_checks: frozenset[str] = frozenset()
    power_read_offline_checks: frozenset[str] = frozenset()
    charge_trial_offline_checks: frozenset[str] = frozenset()
    runtime_trial_offline_checks: frozenset[str] = frozenset()
    recovery_trial_offline_checks: frozenset[str] = frozenset()
    usb_report_offline_checks: frozenset[str] = frozenset()
    owned_probe_entry: Path | None = None
    owned_probe_kinds: frozenset[str] = frozenset()
    offline_data_files: tuple[str, ...] = ()
    # Read-only, reviewed board verifier. No manifest or CLI can register it.
    # Returns raw-measurement-derived, unit/firmware/image-bound evidence.
    safety_evaluator: Callable[['Request', Path], 'Qualification'] | None = None
    qualification_entry: Path | None = None
    # A verifier for one image family cannot enable unrelated physical tools.
    qualification_flows: frozenset[str] = frozenset()
    maintenance_entry: Path | None = None
    maintenance_actions: frozenset[str] = frozenset()
    reference_probe_entry: Path | None = None
    reference_results_entry: Path | None = None
    reference_profiles: tuple[str, ...] = ('baseline',)
    campaign_inspector: Callable[[dict, Path], dict] | None = None
    # Explicit native invocation only: reuse the board's read-only `identify`
    # action before admission. No survey can request a reboot or register a hook.
    refresh_identity_before_native: bool = False
    job_recovery_inspector: Callable[[Path, str, Path], list[dict]] | None = None


ADAPTERS = {
    "mt6763-tablet": Adapter(
        job_recovery_inspector=_mt6763_job_recovery,
        refresh_identity_before_native=True,
        campaign_inspector=_mt6763_campaign,
        safety_evaluator=_mt6763_safety,
        qualification_entry=ROOT / 'devices/mt6763-tablet/qualification.py',
        qualification_flows=frozenset({'owned-probe'}),
        maintenance_entry=ROOT / 'devices/mt6763-tablet/maintenance.py',
        maintenance_actions=frozenset({'inspect', 'identify', 'reference-recovery', 'refresh-fastboot', 'watch-rescue', 'confirm-rescue', 'finish'}),
        reference_probe_entry=ROOT / 'devices/mt6763-tablet/reference_probe.py',
        reference_results_entry=ROOT / 'devices/mt6763-tablet/reference_result.py',
        reference_profiles=('baseline','charger-readback','charger-log'),
        graphics_entry=ROOT / "devices/mt6763-tablet/gpu_check.py",
        gpu_dependency_offline_checks=frozenset({'original-gpu-dependency-read-contract','owned-host-recovery-replay'}),
        gpu_identity_offline_checks=frozenset({'original-gpu-power-sequence','original-gpu-clock-shutdown'}),
        gpu_reset_offline_checks=frozenset({'original-gpu-reset-properties'}),
        gpu_irq_offline_checks=frozenset({'qemu-gpu-spi-lease','original-gic-polarity'}),
        gpu_memory_offline_checks=frozenset({'original-gpu-memory-abi'}),
        gpu_dma_offline_checks=frozenset({'original-gpu-dma-abi','gpu-submission-lifecycle'}),
        gpu_clear_offline_checks=frozenset({'pinned-gpu-clear-descriptors'}),
        gpu_job_irq_offline_checks=frozenset({'original-gpu-job-irq-abi'}),
        gpu_fault_offline_checks=frozenset({'original-gpu-fault-abi'}),
        gpu_shader_offline_checks=frozenset({'pinned-gpu-flat-fragment-abi','original-gpu-job-irq-abi'}),
        gpu_sampled_offline_checks=frozenset({'pinned-gpu-sampled-fragment-abi'}),
        gpu_effects_offline_checks=frozenset({'pinned-gpu-compositor-effects-abi'}),
        gpu_vertex_offline_checks=frozenset({'pinned-gpu-compositor-vertex-abi'}),
        display_path_offline_checks=frozenset({'original-display-path-read-abi'}),
        display_update_offline_checks=frozenset({'display-update-state-machine'}),
        gpu_scanout_offline_checks=frozenset({'gpu-scanout-mapping-and-pixels'}),
        display_stream_offline_checks=frozenset({'display-stream-lifecycle'}),
        charger_read_offline_checks=frozenset({'original-charger-bus-topology','bounded-charger-read-protocol','owned-host-recovery-replay'}),
        power_read_offline_checks=frozenset({'original-gauge-current-abi','native-power-read-models','original-thermistor-abi','native-thermistor-models'}),
        charge_trial_offline_checks=frozenset({'original-gauge-current-abi','native-power-read-models','original-thermistor-abi','native-thermistor-models','bounded-charge-control-models'}),
        recovery_trial_offline_checks=frozenset({'original-watchdog-recovery-contract','original-rtc-fastboot-flag'}),
        runtime_trial_offline_checks=frozenset({'bounded-full-runtime-lifecycle','bounded-charge-only-lifecycle',
            'original-rtc-recovery-guard',
            'original-pmic-power-protocol','original-status-overlay-protocol',
            'original-charger-bus-topology','bounded-charger-read-protocol',
            'original-gauge-current-abi','native-power-read-models','original-thermistor-abi','native-thermistor-models','bounded-charge-control-models',
            'original-gpu-dependency-read-contract','owned-host-recovery-replay',
            'original-gpu-power-sequence','original-gpu-clock-shutdown',
            'original-gpu-reset-properties','qemu-gpu-spi-lease','original-gic-polarity',
            'original-gpu-memory-abi','original-gpu-dma-abi','gpu-submission-lifecycle',
            'original-display-control-abi','original-display-frame-irq-abi',
            'original-display-path-read-abi','display-update-state-machine','display-stream-lifecycle'}),
        native_scene_offline_checks=frozenset({
            'original-gpu-dependency-read-contract','owned-host-recovery-replay',
            'original-gpu-power-sequence','original-gpu-clock-shutdown',
            'original-gpu-reset-properties','qemu-gpu-spi-lease','original-gic-polarity',
            'original-gpu-memory-abi','original-gpu-dma-abi','gpu-submission-lifecycle',
            'original-display-control-abi','original-display-frame-irq-abi',
            'original-display-path-read-abi','display-update-state-machine','display-stream-lifecycle',
            'public-ogen-scene-campaign'}),
        display_irq_offline_checks=frozenset({'original-display-control-abi','original-display-frame-irq-abi'}),
        gpu_raster_offline_checks=frozenset({'pinned-gpu-quad-raster-abi','pinned-gpu-compositor-raster-probe-abi','original-display-control-abi'}),
        gpu_materials_offline_checks=frozenset({'pinned-gpu-compositor-materials-abi'}),
        usb_report_offline_checks=frozenset({'original-usb-phy-and-boot-policy','native-usb-wire-roundtrip'}),
        owned_probe_entry=ROOT / "devices/mt6763-tablet/owned_probe.py",
        owned_probe_kinds=frozenset({'gpu-dependencies','gpu-identity','gpu-reset','gpu-irqs','gpu-memory','gpu-dma','gpu-clear','gpu-job-irqs','gpu-mmu-faults','gpu-shaders','gpu-textures','gpu-effects','gpu-materials','gpu-vertices','gpu-raster','display-irqs','display-path','display-update','gpu-scanout','display-stream','native-scene','charger-read','power-read','charge-trial','runtime-trial','runtime-recovery','system-soak','system-boot-fault','system-closure'}),
        offline_data_files=('port/tests/test_native_update.py',
                            'recovery_guard_check.py','port/tests/recovery_guard.rs','port/src/pwrap/recovery.rs','core-preview/runtime/boot_guard.rs',
            'charge_mode_check.py','port/tests/boot_charge.rs','../../crates/system/src/power/charging.rs','../../crates/system/tests/charging.rs','../../kernel/src/charge_only.rs','recovery_watchdog_check.py','recovery_trial_result.py','port/src/watchdog.rs','port/tests/watchdog.rs','core-preview/runtime/recovery_trial.rs','runtime_trial_check.py','runtime_trial_result.py','port/src/runtime_trial.rs','port/tests/runtime_trial.rs','core-preview/runtime/runtime_trial.rs','../../devices/lab-agent/src/runtime.rs','../../kernel/src/runtime_lab.rs','charge_trial_check.py','charge_trial_result.py','thermal_check.py','reference/thermistor-current.txt','port/src/thermal.rs','port/src/eta6963.rs','port/src/eta6963/snapshot.rs','port/src/eta6963/service.rs','port/tests/thermal.rs','port/tests/eta6963.rs','port/tests/charge_snapshot.rs','port/tests/charge_service.rs','port/tests/charge_resident.rs','port/tests/i2c_charge_write.rs','gauge_current_check.py','power_read_result.py',
            'port/src/pwrap/gauge.rs','port/src/pwrap/analog.rs','port/tests/gauge_current.rs','port/tests/analog.rs','reference/gauge-current.hex',
            'charger_bus_check.py','charger_read_check.py','charger_read_result.py',
            'port/src/i2c.rs','port/src/i2c/charger.rs','port/src/charger_observation.rs',
            'port/tests/i2c_charger.rs','port/tests/charger_observation.rs',
            'native_scene_check.py','native_scene_result.py','port/tests/gpu_space.rs','port/src/gpu/scene/verification.rs','../../devices/lab-agent/src/scene.rs','core-preview/runtime/native_scene/campaign.rs','port/src/gpu/scanout.rs','port/src/gpu/scanout_image.rs','port/tests/support/scanout_model.rs','port/tests/support/display_model.rs','reference/gpu-clear-bgra-layouts.hex','port/tests/gpu_dma.rs','port/tests/gpu_bifrost.rs','port/src/scanout/update.rs','port/tests/scanout_update.rs','port/examples/diagnostic_wire.rs','reference/gpu-quad-raster.hex','port/src/gpu/shaders/compositor-raster.bindings',
            'port/src/gpu/shaders/compositor-raster.inputs','port/src/gpu/shaders/compositor-raster.outputs',
            'port/src/gpu/shaders/compositor-raster.rgba','port/src/gpu/shaders/ui.vert.bin','port/src/gpu/shaders/compositor-vertex.origin.json',
            'port/src/gpu/shaders/compositor-vertex.bindings','port/src/gpu/shaders/compositor-vertex.inputs',
            'port/src/gpu/shaders/compositor-vertex.outputs','../../kernel/src/drivers/shaders/ui.vert.tgsi','reference/gpu-power-trace.txt','reference/gpu-control-properties.txt','reference/gpu-dma-jobs.hex','reference/gpu-clear-descriptors.hex','reference/gpu-clear-raster-v2.hex','reference/gpu-clear-layouts.hex','reference/usb-phy-trace.txt','reference/gpu-flat-fragment.hex','reference/gpu-sampled-fragment.hex','reference/gpu-compositor-effects.hex','reference/gpu-texture-layouts.hex',
            'reference/gpu-quad-inputs.hex',
            'port/src/gpu/shaders/layer.frag.bin','port/src/gpu/shaders/blur.frag.bin','port/src/gpu/shaders/compositor-effects.rgba',
            'port/src/gpu/shaders/compositor-materials.bindings','port/src/gpu/shaders/compositor-materials.rgba','port/src/gpu/shaders/compositor-materials.mask',
            'port/src/gpu/shaders/ui.frag.bin','port/src/gpu/shaders/glass.frag.bin',
            '../../kernel/src/drivers/shaders/ui.frag.tgsi','../../kernel/src/drivers/shaders/glass.frag.tgsi','port/src/gpu/shaders/compositor-effects.origin.json',
            '../../kernel/src/drivers/shaders/layer.frag.tgsi','../../kernel/src/drivers/shaders/blur.frag.tgsi',
            '../../kernel/src/drivers/shaders/texture.frag.tgsi','../../kernel/src/drivers/shaders/backdrop.frag.tgsi',
            'port/src/gpu/shaders/texture.frag.bin','port/src/gpu/shaders/backdrop.frag.bin',
            'reference/gpu-quad-vertex.hex','reference/gpu-system-programs.hex',
            'reference/gpu-scene-chain.hex','reference/gpu-texture-asset-formats.hex',
            'port/src/gpu/scene.rs','port/src/gpu/scene/assets.rs','port/src/gpu/scene/layout.rs',
            'port/src/gpu/scene/packets.rs','port/src/gpu/scene/run.rs','port/src/gpu/programs.rs',
            'port/src/gpu/scene/device.rs','port/src/gpu/scene/space.rs',
            'port/src/gpu/memory.rs','port/src/gpu/dma.rs','port/src/interrupts/spi.rs',
            'port/src/scanout/stream.rs','port/src/scanout/update.rs',
            'core-preview/runtime/native_scene.rs','core-preview/runtime/display_irq.rs',
            '../../crates/graphics/src/device.rs','../../crates/graphics/src/lib.rs',
            'port/src/gpu/batch.rs','port/src/gpu/cache.rs','port/src/gpu/frame.rs','port/src/gpu/job.rs',
            'port/src/gpu/bifrost.rs','port/src/gpu/bifrost/raster.rs','port/src/gpu/bifrost/vertex.rs',
            'port/src/gpu/bifrost/geometry.rs','port/src/gpu/bifrost/varyings.rs','port/src/gpu/bifrost/tiler.rs',
            'port/tests/gpu_frame.rs','port/tests/gpu_scene.rs','port/tests/gpu_texture.rs',
            'port/Cargo.toml','port/Cargo.lock','../../crates/graphics/src/submission.rs',
            '../../crates/graphics/src/batch.rs','../../crates/graphics/src/instance.rs',
            'port/tests/test_owned_probe.py',
            '../../tools/gpu-shaders/compiler.lock.json',
            'irq-test/Cargo.toml','irq-test/Cargo.lock','irq-test/build.rs','irq-test/src/main.rs','irq-test/src/spi.rs',
            '../boot-probe/entry.S','memory-probe/linker.ld'),
        offline_entry=ROOT / "devices/mt6763-tablet/lab_check.py",
        native_entry=ROOT / "devices/mt6763-tablet/retained_trial.py",
        native_options=("--core-preview",),
        return_timeout_option="--return-timeout",
        calibration_entry=ROOT / 'devices/mt6763-tablet/lab_calibrate.py',
        calibration_kinds=frozenset({'touch'}),
        probe_entry=ROOT / 'devices/mt6763-tablet/lab_calibrate.py',
        probe_kinds=frozenset({'storage-info','storage-layout','storage-write','storage-volume','boot-return','normal-boot'}),
        probe_requires_profile=frozenset({'storage-info','storage-layout','storage-write','storage-volume','boot-return','normal-boot'}),
        results_entry=ROOT / "devices/mt6763-tablet/lab_result.py",
        snapshot_files=("boot.img", "recovery.img", "runtime.dtb"),
        offline_checks=frozenset({"image-and-controller-integrity", "original-resource-contracts",
            "original-pwrap-touch-protocol", "original-i2c-short-transfers", "original-touch-reset-protocol",
            "original-msdc-read-only-registers",
            "original-msdc-read-only-commands",
            "cpu-handoff-el1-el2", "bootloader-dtb-window", "bootloader-inflate","original-status-overlay-protocol"}),
        write_offline_checks=frozenset({'original-msdc-bounded-write-commands'}),
        return_offline_checks=frozenset({'original-rtc-fastboot-flag'}),
        normal_boot_offline_checks=frozenset({'normal-boot-container-and-rollback'}),
        # Implemented by the current shared-core diagnostic. This does not
        # assert that they passed, or promote the research BSP to production.
        native_tests=frozenset({
            "boot.native-entry", "boot.reset", "boot.return-to-fastboot", "boot.normal-path", "interrupts.timer-irq",
            "display.first-frame", "power.watchdog", "input.bus-status",
            "input.pinmux", "input.reset", "input.firmware-ready",
            "input.contact-data",
            "input.calibration", "input.cancel-on-error", "input.hal-events",
            "storage.controller-state",
            "storage.card-info",
            "storage.bounded-read", "storage.partition-layout",
            "storage.disposable-file-write", "storage.reset-readback",
            "storage.factory-encrypted-volume",
        }),
    ),
}
