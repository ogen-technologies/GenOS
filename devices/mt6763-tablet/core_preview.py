"""Build/package the shared OGEN core for a bounded T40 preview, offline only.

The production device profile stays research. Its small diagnostic bound is
never widened: only this separate adapter admits the proven LK core/heap span.
"""
from dataclasses import replace
import fcntl
import hashlib
import json
from pathlib import Path
import re
import secrets
import struct
import subprocess
import sys

import port
sys.path.insert(0, str(port.ROOT / "scripts"))
from check_elf import check_window
from display_profiles import resolve
from device_support.catalog import load
from device_support.discovery.bundle import read
from device_support.probe_profile import ProbeProfile
from device_support.probe_image import assemble, board_dtb, decode_kernel, verify_probe_bytes
from device_support.boot_image import parse_header
from device_support.probe_session import extract
from observations import session_stages
from device_support.lab_findings import peripheral as peripheral_findings

KIND = "native-core-preview"
CORE = 0x40200000
CORE_END = 0x42200000
HEAP_END = 0x45200000
SECONDS = 45


def require_handoff_check(metadata, snapshot):
    """A new native core must pass its exact offline handoff before USB writes."""
    checksum = metadata["sha256"]
    path = port.ROOT / "artifacts" / "devices" / "mt6763-tablet" / ("native-core-" + checksum[:16] + "-handoff-qemu.json")
    report = json.loads(read(path, 16384))
    expected = {"schema": 1, "kind": "qemu-only-native-core-handoff", "image_sha256": checksum,
                "runtime_dtb_sha256": hashlib.sha256(read(Path(snapshot) / "runtime.dtb", 0x80000)).hexdigest(),
                "device_mutations": False, "native_tablet_execution_confirmed": False,
                "physical_controller_emulation": False, "full_core_boot_confirmed": False}
    if (any(report.get(key) != value for key, value in expected.items())
            or report.get("results") != [{"entry_el": 1, "early_contract_passed": True},
                                         {"entry_el": 2, "early_contract_passed": True}]):
        raise ValueError("Exact native core EL1/EL2 handoff check required before its USB trial")


def contract():
    port.require_isolated_profile()
    base = ProbeProfile.load(load("mt6763-tablet"))
    return replace(base, maximum_memory_bytes=HEAP_END - base.load_address)


def wrapped(native, profile):
    if not 64 <= len(native) <= CORE_END - CORE:
        raise ValueError("Shared core exceeds its reserved file span")
    header = struct.pack("<IIQQQQQQ4sI", 0x14000010, 0, 0x80000,
                         HEAP_END - profile.load_address, 0xa, 0, 0, 0, b"ARMd", 0)
    # Preserve x0 (the firmware DTB): MOVZ x1,#0x4020,LSL16; BR x1.
    stub = header + struct.pack("<2I", 0xd2a80401, 0xd61f0020)
    return stub.ljust(CORE - profile.load_address, b"\0") + native


def prepare(snapshot, output, *, calibration_profile=None, storage_info=False, storage_layout=False, write_fixture=None, volume_fixture=None, return_to_fastboot=False, normal_boot=False, installation_prefix=None, enrollment=False, gpu_checkpoint=False, gpu_identity=False, gpu_reset=False, gpu_irq=False, gpu_memory=False, gpu_dma=False, gpu_clear=False, gpu_job_irq=False, gpu_fault=False, gpu_shader=False, gpu_sampled=False, gpu_effects=False, gpu_materials=False, gpu_vertex=False, gpu_raster=False, display_irq=False, display_path=False, display_update=False, gpu_scanout=False, display_stream=False, lab_usb=False, short_usb=False, native_scene=False, native_graphics=False, charger_read=False, power_read=False, charge_trial=False, runtime_trial=False, recovery_trial=False, release_qualification=False):
    output = Path(output)
    if output.exists() or output.with_suffix(".json").exists():
        raise ValueError("Choose new immutable preview output paths")
    plan = port.read_plan()
    if type(return_to_fastboot)is not bool or (return_to_fastboot and (write_fixture is not None or volume_fixture is not None)):
        raise ValueError('The first fastboot-return qualification must not combine another writable fixture')
    complete = {stage["id"] for stage in plan["milestones"] if stage["state"] == "hardware-verified"}
    installation = installation_prefix is not None
    if type(release_qualification) is not bool or (release_qualification and (not installation or not native_graphics or enrollment)):
        raise ValueError('Release supervision requires the complete standalone native system')
    if type(recovery_trial) is not bool or (recovery_trial and (not runtime_trial or return_to_fastboot)):
        raise ValueError('Watchdog Recovery qualification requires its storage-free runtime and no Fastboot flag')
    if type(runtime_trial) is not bool or (runtime_trial and (
            installation or enrollment or native_graphics or native_scene or charger_read
            or gpu_checkpoint or not normal_boot or not (return_to_fastboot or recovery_trial) or not lab_usb
            or short_usb or calibration_profile is None or storage_info or storage_layout
            or write_fixture is not None or volume_fixture is not None)):
        raise ValueError("Runtime qualification requires its 45-second, storage-free USB scope")
    if type(native_graphics) is not bool or (native_graphics and (
            not installation or enrollment or native_scene or charger_read or gpu_checkpoint or lab_usb
            or storage_info or storage_layout or write_fixture is not None or volume_fixture is not None)):
        raise ValueError("Native system graphics requires a standalone owned-volume image without laboratory capabilities")
    if type(native_scene) is not bool or (native_scene and (
            installation or enrollment or gpu_checkpoint or not normal_boot
            or not return_to_fastboot or calibration_profile is None or storage_info
            or storage_layout or write_fixture is not None or volume_fixture is not None)):
        raise ValueError("Scene preview requires calibrated normal boot and Fastboot return, without storage")
    if type(charger_read)is not bool or (charger_read and (
            installation or enrollment or gpu_checkpoint or native_scene or not normal_boot
            or not return_to_fastboot or not lab_usb or not short_usb or calibration_profile is None
            or storage_info or storage_layout or write_fixture is not None or volume_fixture is not None)):
        raise ValueError('Charger reads require their isolated short USB boot without storage or GPU')
    if type(charge_trial)is not bool or (charge_trial and (not charger_read or power_read)):
        raise ValueError('Charge control requires its distinct bounded charger scope')
    if type(power_read)is not bool or (power_read and not charger_read):
        raise ValueError('Power metrology requires its isolated charger-read foundation')
    if type(lab_usb)is not bool or (lab_usb and (not (gpu_checkpoint or native_scene or charger_read or runtime_trial) or installation)):
        raise ValueError('USB reports are restricted to the isolated GPU laboratory boot')
    if type(short_usb)is not bool or (short_usb and not lab_usb):
        raise ValueError('The short boot budget requires an explicit USB report image')
    if type(display_stream)is not bool or (display_stream and not gpu_scanout):
        raise ValueError('Display stream requires its explicit public GPU scanout scope')
    if type(gpu_scanout)is not bool or (gpu_scanout and not display_update):
        raise ValueError('GPU scanout requires the explicit display update scope')
    if type(display_update)is not bool or (display_update and not display_path):
        raise ValueError('Display update trial requires the qualified path survey')
    if type(display_path)is not bool or (display_path and not display_irq):
        raise ValueError('Display path survey requires its explicit display IRQ batch')
    if type(display_irq)is not bool or (display_irq and (not lab_usb or not gpu_clear or gpu_shader or gpu_job_irq or gpu_fault)):
        raise ValueError('Display IRQs require their separate isolated pixel/USB scope')
    if type(gpu_raster)is not bool or (gpu_raster and (not gpu_shader or gpu_sampled or gpu_effects or gpu_materials or gpu_vertex)):
        raise ValueError('Raster commands require their distinct bounded tiler scope')
    if type(gpu_vertex)is not bool or (gpu_vertex and (not gpu_shader or gpu_sampled or gpu_effects or gpu_materials)):
        raise ValueError('Vertex commands require their distinct isolated JS1 scope')
    if type(gpu_materials)is not bool or (gpu_materials and (not gpu_shader or gpu_sampled or gpu_effects)):
        raise ValueError('Material shaders require their distinct isolated scope')
    if type(gpu_effects)is not bool or (gpu_effects and (not gpu_shader or gpu_sampled)):
        raise ValueError('Compositor effects require a separate trusted shader scope')
    if type(gpu_sampled)is not bool or (gpu_sampled and not gpu_shader):
        raise ValueError('GPU sampled shader requires the explicit shader scope')
    if type(gpu_shader)is not bool or (gpu_shader and (not lab_usb or not gpu_dma or gpu_clear or gpu_job_irq or gpu_fault)):
        raise ValueError('GPU shader requires the isolated DMA/code scope')
    if type(gpu_fault)is not bool or (gpu_fault and (not lab_usb or not gpu_dma or gpu_clear or gpu_job_irq)):
        raise ValueError('GPU fault qualification requires the separate DMA-only scope')
    if type(gpu_job_irq)is not bool or (gpu_job_irq and not gpu_clear):
        raise ValueError('GPU JOB IRQ qualification requires the bounded pixel test')
    if type(gpu_clear)is not bool or (gpu_clear and not gpu_dma):
        raise ValueError('GPU pixels require the explicit DMA qualification')
    if type(gpu_dma)is not bool or (gpu_dma and not gpu_memory):
        raise ValueError('GPU DMA requires the explicit empty-AS qualification')
    if type(gpu_memory)is not bool or (gpu_memory and not gpu_irq):
        raise ValueError('GPU memory requires the explicit IRQ qualification')
    if type(gpu_irq)is not bool or (gpu_irq and not gpu_reset):
        raise ValueError('GPU IRQ requires the explicit reset checkpoint')
    if type(gpu_reset)is not bool or (gpu_reset and not gpu_identity):
        raise ValueError('GPU reset requires the explicit identity power lease')
    if type(gpu_identity)is not bool or (gpu_identity and not gpu_checkpoint):
        raise ValueError('GPU identity requires the explicit dependency checkpoint')
    if type(gpu_checkpoint) is not bool or (gpu_checkpoint and
            (installation or enrollment or not normal_boot or not return_to_fastboot
             or calibration_profile is None or storage_info or storage_layout
             or write_fixture is not None or volume_fixture is not None)):
        raise ValueError('GPU checkpoint requires an isolated calibrated normal-boot preview with Fastboot return')
    if gpu_checkpoint or native_scene or charger_read or runtime_trial:
        from installation_image import native_binding
        source_binding = native_binding()
    if type(enrollment) is not bool or (enrollment and not installation):
        raise ValueError('Enrollment requires an explicit owned-volume installation')
    if installation:
        if (not {'normal-boot-checkpoint','storage-volume-checkpoint'} <= complete
                or calibration_profile is None or write_fixture is not None or volume_fixture is not None
                or storage_info or storage_layout or normal_boot):
            raise ValueError('Installation requires qualified normal boot, encrypted storage and a separate calibrated build')
        from installation_image import validate_prefix
        owned = validate_prefix(installation_prefix)
        from installation_image import native_binding
        source_binding = native_binding()
        normal_boot = True
        return_to_fastboot = enrollment
    if type(normal_boot)is not bool or (normal_boot and (('boot-return-checkpoint' not in complete) or (not return_to_fastboot and not installation and not recovery_trial))):
        raise ValueError('Normal-boot preview requires the verified native return path and its explicit activation')
    if write_fixture is not None and volume_fixture is not None:
        raise ValueError('Two distinct writable factory leases cannot share a boot')
    if volume_fixture is not None and 'storage-write-checkpoint' not in complete:
        raise ValueError('Encrypted volume qualification requires the verified native sector writer')
    if write_fixture is not None or volume_fixture is not None:
        storage_layout=True
        if 'storage-layout-checkpoint' not in complete or calibration_profile is None:
            raise ValueError('Write fixture requires the verified native GPT layout and measured input profile')
    if storage_layout:
        storage_info=True
        if 'storage-card-info-checkpoint' not in complete:
            raise ValueError('Read-only GPT probe requires verified native eMMC configuration')
    if not {"entry", "paging-checkpoint", "watchdog-checkpoint", "timer-checkpoint", "rng-checkpoint"} <= complete:
        raise ValueError("Native core preview requires the restored CPU/memory/watchdog/timer/RNG checkpoints")
    if storage_info and ('storage-controller-checkpoint' not in complete or calibration_profile is None):
        raise ValueError('Storage information probe requires the native controller checkpoint and measured touch profile')
    profile = contract()
    profile_data = json.loads(read(port.BOARD / "development.json", 16384))
    if (profile_data.get("purpose") != KIND or profile_data.get("persistent_installation") is not False
            or profile_data["kernel"]["load_start"] != CORE or profile_data["kernel"]["load_end"] != CORE_END):
        raise ValueError("Unexpected core-preview build contract")
    stock = read(snapshot / "boot.img", profile.boot_partition_bytes)
    recovery = read(snapshot / "recovery.img", profile.recovery_partition_bytes)
    dtb = board_dtb(stock, profile)
    if hashlib.sha256(recovery).hexdigest() != profile.stock_recovery_sha256:
        raise ValueError("Exact recovery snapshot required")
    import touch_check
    touch_contract = touch_check.inspect_snapshot(snapshot)
    if touch_contract["i2c_register_version"] != 1:
        raise ValueError("Native I2C checkpoint requires the exact original v1 protocol")
    from rng_check import original_kernel
    _, original = original_kernel(snapshot)
    firmware, _ = touch_check.firmware(original)
    calibration_data=b'';calibration_value=None
    if calibration_profile is not None:
        from device_support.lab_calibration import encode
        calibration_data,calibration_value=encode(calibration_profile,device='mt6763-tablet',
            fdt_sha256=hashlib.sha256(read(Path(snapshot)/'runtime.dtb',0x80000)).hexdigest(),
            firmware_sha256=touch_check.FIRMWARE_SHA256)
        if (calibration_value['width'],calibration_value['height'])!=(800,1280):
            raise ValueError('Calibration display differs from the exact native scanout')
    calibration_dir=port.CACHE/'input-calibration'
    calibration_dir.mkdir(mode=0o700,parents=True,exist_ok=True)
    calibration_path=calibration_dir/(hashlib.sha256(calibration_data).hexdigest()+'.bin')
    if calibration_path.exists():
        if read(calibration_path,64)!=calibration_data:raise ValueError('Cached input calibration changed')
    else:
        with calibration_path.open('xb') as stream:stream.write(calibration_data)
        calibration_path.chmod(0o400)
    fixture_data=b'';fixture_value=None;fixture_scope=None
    if write_fixture is not None:
        import storage_fixture
        from device_support import lab_fixture
        fixture_value=json.loads(read(write_fixture,65536))
        storage_fixture.validate_unit(fixture_value,calibration_value['hardware_binding']['unit_selector_sha256'])
        fixture_data=storage_fixture.encode(fixture_value)
        fixture_scope=lab_fixture.decode_plan(fixture_data)
    fixture_digest=hashlib.sha256(fixture_data).hexdigest()
    fixture_dir=port.CACHE/'storage-fixtures';fixture_dir.mkdir(mode=0o700,parents=True,exist_ok=True)
    fixture_path=fixture_dir/(fixture_digest+'.bin')
    if fixture_path.exists():
        if read(fixture_path,104)!=fixture_data:raise ValueError('Cached storage fixture changed')
    else:
        with fixture_path.open('xb') as stream:stream.write(fixture_data)
        fixture_path.chmod(0o400)
    volume_data=b'';volume_value=None;volume_scope=None
    if volume_fixture is not None:
        import storage_volume_fixture
        from device_support import lab_volume
        volume_value=json.loads(read(volume_fixture,65536))
        storage_volume_fixture.validate_unit(volume_value,calibration_value['hardware_binding']['unit_selector_sha256'])
        volume_data=lab_volume.encode(volume_value);volume_scope=lab_volume.decode_plan(volume_data)
    volume_digest=hashlib.sha256(volume_data).hexdigest()
    volume_path=fixture_dir/('volume-'+volume_digest+'.bin')
    if volume_path.exists():
        if read(volume_path,132)!=volume_data:raise ValueError('Cached factory volume plan changed')
    else:
        with volume_path.open('xb') as stream:stream.write(volume_data)
        volume_path.chmod(0o400)
    firmware_dir = port.CACHE / "touch-firmware"
    firmware_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    firmware_path = firmware_dir / (touch_check.FIRMWARE_SHA256 + ".bin")
    if firmware_path.exists():
        if read(firmware_path, 65536) != firmware:
            raise ValueError("Cached original controller firmware changed")
    else:
        with firmware_path.open("xb") as stream:
            stream.write(firmware)
        firmware_path.chmod(0o400)
    part = parse_header(recovery[:1660], len(recovery))["components"]["recovery_dtbo"]
    overlay = recovery[part["offset"]:part["offset"] + part["bytes"]]
    if normal_boot:overlay=b''
    session = secrets.token_hex(16)
    env = port.environment()
    env.update(resolve("800x1280", "adaptive").environment())
    user_dir = port.ROOT / "target" / "user"
    args = ["--locked", "--offline", "--release", "--target", port.TARGET]
    subprocess.run(["cargo", "build", *args, "-p", "gen-user-demo", "-p", "gen-user-builtin",
                    "--target-dir", str(user_dir)], cwd=port.ROOT, env=env, check=True)
    env.update(GEN_OS_DEVICE="mt6763-tablet", GEN_OS_DEVICE_VARIANT=("enrollment" if enrollment else "standalone") if installation else "preview", GEN_OS_BSP_STAGE="installation" if installation else "development",
               GEN_OS_TOUCH_FIRMWARE=str(firmware_path),
               GEN_OS_TOUCH_CALIBRATION=str(calibration_path),
               GEN_OS_STORAGE_FIXTURE=str(fixture_path),
               GEN_OS_STORAGE_VOLUME=str(volume_path),
               OGEN_T40_STORAGE_INFO='1' if storage_info else '0',
               OGEN_T40_STORAGE_LAYOUT='1' if storage_layout else '0',
               OGEN_T40_STORAGE_WRITE='1' if fixture_data else '0',
               OGEN_T40_STORAGE_VOLUME='1' if volume_data else '0',
               OGEN_T40_RETURN_FASTBOOT='1' if return_to_fastboot else '0',
               OGEN_T40_RECOVERY_TRIAL='1' if recovery_trial else '0',
               OGEN_T40_ARM_FASTBOOT_EARLY='1' if normal_boot and return_to_fastboot and not runtime_trial else '0',
               OGEN_T40_GPU_CHECKPOINT='1' if gpu_checkpoint else '0',
               OGEN_T40_GPU_IDENTITY='1' if gpu_identity else '0',
               OGEN_T40_GPU_RESET='1' if gpu_reset else '0',
               OGEN_T40_GPU_IRQ='1' if gpu_irq else '0',
               OGEN_T40_GPU_MEMORY='1' if gpu_memory else '0',
               OGEN_T40_GPU_DMA='1' if gpu_dma else '0',
               OGEN_T40_GPU_CLEAR='1' if gpu_clear else '0',
               OGEN_T40_GPU_SHADER='1' if gpu_shader else '0',
               OGEN_T40_GPU_SAMPLED='1' if gpu_sampled else '0',
               OGEN_T40_GPU_EFFECTS='1' if gpu_effects else '0',
               OGEN_T40_GPU_MATERIALS='1' if gpu_materials else '0',
               OGEN_T40_GPU_VERTEX='1' if gpu_vertex else '0',
               OGEN_T40_GPU_RASTER='1' if gpu_raster else '0',
               OGEN_T40_DISPLAY_IRQ='1' if display_irq else '0',
               OGEN_T40_DISPLAY_PATH='1' if display_path else '0',
               OGEN_T40_DISPLAY_UPDATE='1' if display_update else '0',
               OGEN_T40_GPU_SCANOUT='1' if gpu_scanout else '0',
               OGEN_T40_DISPLAY_STREAM='1' if display_stream else '0',
               OGEN_T40_NATIVE_SCENE='3' if runtime_trial else '2' if native_graphics else '1' if native_scene else '0',
               OGEN_T40_GPU_FAULT='1' if gpu_fault else '0',
               OGEN_T40_GPU_JOB_IRQ='1' if gpu_job_irq else '0',
               OGEN_T40_LAB_USB='8' if runtime_trial else '7' if charge_trial else '6' if power_read else '5' if charger_read else ('4' if short_usb else '3') if native_scene and lab_usb else '2' if short_usb else '1' if lab_usb else '0',
               OGEN_PROBE_SESSION=session, RUSTFLAGS='--cfg getrandom_backend="custom" --cfg sha2_backend="soft"',
               GEN_OS_USER_ELF=str(user_dir / port.TARGET / "release" / "gen-user-demo"),
               GEN_OS_APPS_ELF=str(user_dir / port.TARGET / "release" / "gen-user-builtin"))
    if installation:
        env.update(GEN_OS_VOLUME_DESCRIPTOR=str(owned['descriptor_path']),GEN_OS_ENROLLMENT_PREFIX=str(Path(installation_prefix).resolve()))
        if enrollment:
            legacy=Path(installation_prefix).resolve().parent/'legacy-head.bin'
            legacy_data=read(legacy,512)
            if len(legacy_data)!=512:raise ValueError('Exact selected-unit legacy preimage required')
            legacy_digest=hashlib.sha3_256(legacy_data).digest();legacy_path=legacy.with_suffix('.digest')
            if legacy_path.exists():
                if read(legacy_path,32)!=legacy_digest:raise ValueError('Prepared legacy preimage digest changed')
            else:
                with legacy_path.open('xb')as stream:stream.write(legacy_digest)
                legacy_path.chmod(0o400)
            env['GEN_OS_LEGACY_HEAD_DIGEST']=str(legacy_path)
    port.CACHE.mkdir(parents=True, exist_ok=True)
    with (port.CACHE / ".core-preview-build.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        kernel_features = "platform-mt6763," + (
            ("device-enrollment" if enrollment else "development-installation") if installation
            else "development-preview" + (",runtime-lab" if runtime_trial else ""))
        if release_qualification:kernel_features += ',release-qualification'
        if native_scene:kernel_features += ',lab-pixel-readback'
        kernel_args = args + ["-p", "gen-kernel", "--target-dir", str(port.CACHE), "--no-default-features",
                              "--features", kernel_features]
        for action, extra in (("clippy", ["--", "-D", "warnings"]), ("build", [])):
            subprocess.run(["cargo", action, *kernel_args, *extra], cwd=port.ROOT, env=env, check=True)
        elf = port.CACHE / port.TARGET / "release" / "gen-kernel"
        check_window(elf, CORE, CORE_END, name="T40 shared-core development preview")
        native = port.binary_artifact(elf, port.CACHE).read_bytes()
        require_touch_payload(native, firmware, lab_usb and not runtime_trial)
        if fixture_data and native.count(fixture_data)!=1:
            raise ValueError('Exact fixture write scope not found once in the native artifact')
        if volume_data and native.count(volume_data)!=1:
            raise ValueError('Exact factory volume plan not found once in the native artifact')
        raw = wrapped(native, profile)
        require_charger_read_mode(raw, charger_read)
        require_power_read_mode(raw, power_read)
        require_charge_trial_mode(raw, charge_trial)
        require_native_scene_mode(raw, native_scene)
        require_system_graphics_mode(raw, native_graphics)
        require_resident_charge_mode(raw, native_graphics or runtime_trial)
        require_recovery_guard_mode(raw, native_graphics or runtime_trial)
        require_runtime_trial_mode(raw, runtime_trial)
        require_recovery_trial_mode(raw, recovery_trial)
        if extract(raw) != session:
            raise ValueError("Core executable and development session differ")
        image = assemble(raw, dtb, stock[:2048], profile, overlay)
        verify_probe_bytes(image, profile, recovery=not normal_boot)
        meta = {"schema": 1, "device": profile.device, "kind": KIND,
                "sha256": hashlib.sha256(image).hexdigest(), "bytes": len(image),
                "native_payload_sha256": hashlib.sha256(raw).hexdigest(),
                "kernel_elf_sha256": hashlib.sha256(elf.read_bytes()).hexdigest(),
                "diagnostic_session": session, "persistent_installation": False,
                "uses_shared_kernel": True, "stock_template_sha256": profile.stock_boot_sha256,
                "board_dtb_sha256": profile.board_dtb_sha256, "boot_path": "boot" if normal_boot else "recovery",
                "load_address": profile.load_address, "kernel_entry": CORE,
                "diagnostic_mode": "visual", "auto_reset_seconds": 65 if recovery_trial else 20 if short_usb else SECONDS,
                "firmware_command_line": profile.firmware_command_line, "input_available": False,
                "system_volume_owned": False, "production_bsp": False,
                "system_power_enabled": bool((installation and not enrollment) or runtime_trial),
                "system_status_enabled": bool((installation and not enrollment) or runtime_trial),
                "panel_power_enabled": bool((installation and not enrollment) or runtime_trial),
                "scanout_regions_enabled":True,
                "diagnostic_capabilities": ["shared-core", "touch-i2c", "touch-dependencies-v1", "touch-rail-lease-v1",
                                            "touch-guided-calibration-v1", "touch-neutral-hal-v1", "storage-msdc-read-only-v1"],
                "input_mode":"lab-disabled" if lab_usb and not runtime_trial else "build-profile" if calibration_value else "guided-five-point-calibration",
                "storage_info_probe":bool(storage_info),
                "storage_layout_probe":bool(storage_layout),
                "storage_write_probe":bool(fixture_data),
                "storage_fixture_sha256":fixture_digest if fixture_data else None,
                "storage_fixture_unit_sha256":fixture_value['unit_selector_sha256'] if fixture_data else None,
                "storage_write_scope":fixture_scope,
                "storage_volume_probe":bool(volume_data),
                "storage_volume_sha256":volume_digest if volume_data else None,
                "storage_volume_unit_sha256":volume_value['unit_selector_sha256'] if volume_data else None,
                "storage_volume_scope":volume_scope,
                "return_to_fastboot":return_to_fastboot,
                "normal_boot_probe":normal_boot,
                "gpu_dependency_probe":gpu_checkpoint,
                "gpu_identity_probe":gpu_identity,
                "gpu_reset_probe":gpu_reset,
                "gpu_irq_probe":gpu_irq,
                "gpu_memory_probe":gpu_memory,
                "gpu_dma_probe":gpu_dma,
                "gpu_clear_probe":gpu_clear,
                "gpu_job_irq_probe":gpu_job_irq,
                "gpu_fault_probe":gpu_fault,
                "gpu_shader_probe":gpu_shader,
                "gpu_sampled_probe":gpu_sampled,
                "gpu_effects_probe":gpu_effects,
                "gpu_materials_probe":gpu_materials,
                "gpu_vertex_probe":gpu_vertex,
                "gpu_raster_probe":gpu_raster,
                "scanout_observation":gpu_raster or display_irq,
                "display_irq_probe":display_irq,
                "display_path_probe":display_path,
                "display_update_probe":display_update,
                "gpu_scanout_probe":gpu_scanout,
                "display_stream_probe":display_stream,
                "display_stream_version":2 if display_stream else 0,
                "display_stream_tables_bytes":32768 if display_stream else 0,
                "gpu_scanout_tables_bytes":16384 if gpu_scanout else 0,
                "gpu_shader_arena_bytes":557056 if gpu_raster else 16384 if gpu_sampled or gpu_effects or gpu_materials or gpu_vertex else 12288 if gpu_shader else 0,
                "native_graphics_enabled":native_graphics,
                "resident_charge_enabled":native_graphics or runtime_trial,
                "recovery_guard_enabled":native_graphics or runtime_trial,
                "runtime_trial_probe":runtime_trial,
                "recovery_trial_probe":recovery_trial,
                "lab_usb_report":lab_usb,
                "lab_usb_short":short_usb,
                "gpu_dma_arena_bytes":32768 if gpu_dma else 0,
                "gpu_private_arena_bytes":16384 if gpu_memory else 0,
                "input_calibration_unit_sha256":calibration_value['hardware_binding']['unit_selector_sha256'] if calibration_value else None,
                "input_calibration_binding_sha256":calibration_value['binding_sha256'] if calibration_value else None,
                "trace_record_capacity": 192,
                "touch_firmware_sha256": None if lab_usb and not runtime_trial else touch_check.FIRMWARE_SHA256}
        if lab_usb and not runtime_trial:
            # A divergent diagnostic cannot initialize touch or storage. Keep
            # the selected-unit binding, but do not advertise pruned drivers.
            meta['diagnostic_capabilities'] = ['shared-core']
        if storage_info:meta['diagnostic_capabilities'].append('storage-extcsd-read-only-v1')
        if gpu_checkpoint:meta['diagnostic_capabilities'].append('gpu-dependencies-read-only-v1')
        if gpu_identity:meta['diagnostic_capabilities'].append('gpu-identity-power-lease-v1')
        if gpu_reset:meta['diagnostic_capabilities'].append('gpu-reset-properties-v1')
        if gpu_irq:meta['diagnostic_capabilities'].append('gpu-control-irq-v1')
        if gpu_memory:meta['diagnostic_capabilities'].append('gpu-empty-address-space-v1')
        if gpu_dma:meta['diagnostic_capabilities'].append('gpu-private-dma-v1')
        if gpu_clear:meta['diagnostic_capabilities'].append('gpu-tile-clear-v2')
        if gpu_job_irq:meta['diagnostic_capabilities'].append('gpu-job-irq-v1')
        if gpu_fault:meta['diagnostic_capabilities'].append('gpu-mmu-fault-v1')
        if gpu_shader:meta['diagnostic_capabilities'].append('gpu-compositor-raster-v2' if gpu_raster else 'gpu-compositor-vertex-v1' if gpu_vertex else 'gpu-compositor-materials-v1' if gpu_materials else 'gpu-compositor-effects-v1' if gpu_effects else 'gpu-sampled-shader-v1' if gpu_sampled else 'gpu-flat-shader-v1')
        if gpu_raster or display_irq:meta['diagnostic_capabilities'].append('display-inherited-read-only-v1')
        if display_irq:meta['diagnostic_capabilities'].append('display-frame-irqs-v1')
        if display_path:meta['diagnostic_capabilities'].append('display-path-read-only-v1')
        if display_update:meta['diagnostic_capabilities'].append('display-update-trial-v1')
        if gpu_scanout:meta['diagnostic_capabilities'].append('gpu-scanout-public-v1')
        if display_stream:meta['diagnostic_capabilities'].append('display-stream-public-v2')
        if lab_usb:meta['diagnostic_capabilities'].append('lab-usb-public-report-v1')
        if gpu_checkpoint:
            if source_binding != native_binding():raise ValueError('GPU checkpoint sources changed during compilation')
            meta['gpu_native_source_binding'] = source_binding
        if charger_read:
            if source_binding != native_binding():raise ValueError('Charger reader sources changed during compilation')
            meta.update(charger_read_probe=True,charger_read_source_binding=source_binding)
            meta['diagnostic_capabilities'].append('native-charger-read-only-v1')
        if charge_trial:
            meta['charge_trial_probe']=True
        if power_read:
            meta['power_read_probe']=True
            meta['diagnostic_capabilities'].append('native-power-sensors-read-v1')
        if runtime_trial:
            if source_binding != native_binding():
                raise ValueError("Runtime trial sources changed during compilation")
            meta.update(runtime_trial_source_binding=source_binding, accelerated_ready=False)
            meta['diagnostic_capabilities'] = ['shared-core', 'touch-neutral-hal-v1',
                'native-runtime-lifecycle-v1', 'lab-usb-public-report-v1']
        if native_scene:
            if source_binding != native_binding():
                raise ValueError("Native scene sources changed during compilation")
            meta.update(native_scene_preview=True, native_scene_source_binding=source_binding,
                        panel_power_enabled=True, accelerated_ready=False,
                        native_scene_probe=lab_usb)
            meta["diagnostic_capabilities"].append("ogen-native-scene-preview-v1")
        if storage_layout:meta['diagnostic_capabilities'].append('storage-gpt-bounded-read-v1')
        if fixture_data:meta['diagnostic_capabilities'].append('storage-two-file-sectors-write-v1')
        if installation:
            if source_binding != native_binding():raise ValueError('Native installation sources changed during compilation')
            meta.update(kind='native-core-installation',persistent_installation=True,
                        system_volume_owned=True,normal_boot_probe=False,input_available=True,
                        auto_reset_seconds=SECONDS if enrollment else None,
                        installation_mode='enrollment' if enrollment else 'standalone',
                        ownership_descriptor_sha256=owned['descriptor_sha256'],
                        native_source_binding=source_binding,
                        legacy_preimage_sha256=hashlib.sha256(legacy_data).hexdigest() if enrollment else None,
                        enrollment_prefix_sha256=owned['sha256'],
                        ownership=owned['geometry'])
        output.parent.mkdir(parents=True, exist_ok=True)
        if release_qualification:
            from device_support import supervised_image
            policy_offset=supervised_image.elf_policy(elf,raw,profile.load_address)
            if raw[policy_offset:policy_offset+64]!=supervised_image.policy('permanent'):
                raise ValueError('Release build must start with its permanent immutable policy')
            frozen_elf=output.with_suffix('.elf')
            with frozen_elf.open('xb') as stream:stream.write(read(elf,32*1024**2))
            frozen_elf.chmod(0o400)
            meta.update(release_qualification_capable=True,release_policy_mode='permanent',
                        release_policy_offset=policy_offset,release_elf_sha256=hashlib.sha256(read(frozen_elf,32*1024**2)).hexdigest())
        with output.open("xb") as stream:
            stream.write(image)
        with output.with_suffix(".json").open("x") as stream:
            stream.write(json.dumps(meta, indent=2) + "\n")
    return output


def require_write_mode(raw,declared):
    enabled=raw.count(b'OGEN_NATIVE_WRITE_ENABLED_V1')
    if type(declared)is not bool or enabled!=(1 if declared else 0):
        raise ValueError('Native write-mode marker differs from the declared diagnostic capabilities')


def require_volume_mode(raw,declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_VOLUME_ENABLED_V1')!=(1 if declared else 0):
        raise ValueError('Native volume-mode marker differs from declared factory capabilities')


def require_return_mode(raw,declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_FASTBOOT_RETURN_ENABLED_V1')!=(1 if declared else 0):
        raise ValueError('Native fastboot-return marker differs from declared factory capabilities')


def require_normal_mode(raw,declared,guard=False):
    if (type(declared)is not bool or type(guard)is not bool
            or raw.count(b'OGEN_NATIVE_FASTBOOT_EARLY_ARM_V1')!=(1 if declared and not guard else 0)):
        raise ValueError('Native early return arming differs from the normal-boot contract')


def require_recovery_guard_mode(raw,declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_RECOVERY_GUARD_V1')!=(1 if declared else 0):
        raise ValueError('Native recovery guard differs from the checked lifetime')


def require_gpu_mode(raw, declared):
    if type(declared) is not bool or raw.count(b'OGEN_NATIVE_GPU_DEPENDENCIES_READ_V1') != (1 if declared else 0):
        raise ValueError('Native GPU dependency capability differs from the checked image')


def require_gpu_identity_mode(raw, declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_GPU_ID_POWER_LEASE_V1')!=(1 if declared else 0):
        raise ValueError('Native GPU power lease differs from the checked image')


def require_gpu_reset_mode(raw, declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_GPU_RESET_PROBE_V1')!=(1 if declared else 0):
        raise ValueError('Native GPU reset capability differs from the checked image')


def require_gpu_irq_mode(raw, declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_GPU_IRQ_PROBE_V1')!=(1 if declared else 0):
        raise ValueError('Native GPU IRQ capability differs from the checked image')


def require_gpu_memory_mode(raw, declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_GPU_EMPTY_AS_PROBE_V1')!=(1 if declared else 0):
        raise ValueError('Native GPU address-space capability differs from the checked image')


def require_gpu_dma_mode(raw, declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_GPU_PRIVATE_DMA_PROBE_V1')!=(1 if declared else 0):
        raise ValueError('Native GPU DMA capability differs from the checked image')


def require_gpu_clear_mode(raw, declared):
    if (type(declared)is not bool
            or b'OGEN_NATIVE_GPU_TILE_CLEAR_PROBE_V1' in raw
            or raw.count(b'OGEN_NATIVE_GPU_TILE_CLEAR_PROBE_V2')!=(1 if declared else 0)):
        raise ValueError('Native GPU pixel capability differs from the checked image')


def require_gpu_job_irq_mode(raw, declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_GPU_JOB_IRQ_PROBE_V1')!=int(declared):
        raise ValueError('Native GPU JOB IRQ capability differs from the checked image')


def require_gpu_fault_mode(raw, declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_GPU_MMU_FAULT_PROBE_V1')!=int(declared):
        raise ValueError('Native GPU MMU fault capability differs from the checked image')


def require_gpu_shader_mode(raw, declared, sampled=False, effects=False, materials=False, vertex=False, raster=False):
    if (type(declared)is not bool or type(sampled)is not bool or type(effects)is not bool or type(materials)is not bool or type(vertex)is not bool or type(raster)is not bool
            or sum((sampled,effects,materials,vertex,raster))>1 or ((sampled or effects or materials or vertex or raster) and not declared)
            or raw.count(b'OGEN_NATIVE_GPU_FLAT_SHADER_PROBE_V1')!=int(declared and not sampled and not effects and not materials and not vertex and not raster)
            or raw.count(b'OGEN_NATIVE_GPU_SAMPLED_SHADER_PROBE_V1')!=int(sampled)
            or raw.count(b'OGEN_NATIVE_GPU_COMPOSITOR_EFFECTS_PROBE_V1')!=int(effects)
            or raw.count(b'OGEN_NATIVE_GPU_COMPOSITOR_MATERIALS_PROBE_V1')!=int(materials)
            or raw.count(b'OGEN_NATIVE_GPU_COMPOSITOR_VERTEX_PROBE_V1')!=int(vertex)
            or raw.count(b'OGEN_NATIVE_GPU_COMPOSITOR_RASTER_PROBE_V2')!=int(raster)
            or b'OGEN_NATIVE_GPU_COMPOSITOR_RASTER_PROBE_V1' in raw):
        raise ValueError('Native GPU shader capability differs from the checked image')


def require_scanout_observation(raw, declared, raster=False, usb=False, display_irq=False):
    if (any(type(v)is not bool for v in (declared,raster,usb,display_irq))
            or (declared and (not (raster or display_irq) or not usb))
            or raw.count(b'OGEN_NATIVE_SCANOUT_OBSERVATION_V1')!=int(declared)):
        raise ValueError('Display observation requires an explicit isolated raster or display IRQ image')


def require_display_irq_mode(raw, declared, usb=False, pixels=False, shader=False, job=False, fault=False):
    if (any(type(v)is not bool for v in (declared,usb,pixels,shader,job,fault))
            or (declared and (not usb or not pixels or shader or job or fault))
            or raw.count(b'OGEN_NATIVE_DISPLAY_FRAME_IRQ_V1')!=int(declared)):
        raise ValueError('Display IRQs require their exact isolated pixel/USB scope')


def require_display_path_mode(raw, declared, irq=False, usb=False):
    if (any(type(v)is not bool for v in (declared,irq,usb))
            or declared and not (irq and usb)
            or raw.count(b'OGEN_NATIVE_DISPLAY_PATH_READ_ONLY_V1')!=int(declared)):
        raise ValueError('Display path survey requires its explicit isolated IRQ/USB scope')


def require_display_update_mode(raw, declared, path=False, irq=False, usb=False):
    if (any(type(v)is not bool for v in (declared,path,irq,usb))
            or declared and not (path and irq and usb)
            or raw.count(b'OGEN_NATIVE_DISPLAY_UPDATE_TRIAL_V1')!=int(declared)):
        raise ValueError('Display updates require the exact isolated path/IRQ/USB scope')


def require_gpu_scanout_mode(raw, declared, update=False, tables=0):
    if (type(declared)is not bool or type(update)is not bool or type(tables)is not int
            or declared and not update or tables != (16384 if declared else 0)
            or raw.count(b'OGEN_NATIVE_GPU_SCANOUT_PUBLIC_V1') != int(declared)):
        raise ValueError('GPU scanout requires its isolated display transaction and exact tables')


def require_display_stream_mode(raw, declared, gpu_scanout=False, version=None, tables=0):
    # v1 reports remain readable; v2 adds six immutable L3 tables and renders
    # changing public frames in one AS. Neither scope is a permanent renderer.
    if version is None: version = 1 if declared else 0
    if (type(declared)is not bool or type(gpu_scanout)is not bool
            or type(version)is not int or type(tables)is not int
            or version not in ((1, 2) if declared else (0,))
            or tables != (32768 if version == 2 else 0)
            or declared and not gpu_scanout
            or raw.count(b'OGEN_NATIVE_DISPLAY_STREAM_PUBLIC_V1') != int(declared and version == 1)
            or raw.count(b'OGEN_NATIVE_DISPLAY_STREAM_PUBLIC_V2') != int(declared and version == 2)):
        raise ValueError('Display stream requires the isolated GPU scanout image')


def require_lab_usb_mode(raw, declared, short=False, scene=False, charger=False, power=False, charge=False, runtime=False):
    if (any(type(v)is not bool for v in (declared,short,scene,charger,power,charge,runtime))
            or (runtime and (not declared or short or scene or charger or power or charge))
            or (short and not declared) or (scene and not declared)
            or (charger and (not declared or not short or scene))
            or (power and not charger)
            or (charge and (not charger or power))
            or raw.count(b'OGEN_NATIVE_LAB_USB_REPORT_V1')!=int(declared and not short and not scene and not charger and not runtime)
            or raw.count(b'OGEN_NATIVE_LAB_USB_REPORT_SHORT_V1')!=int(short and not scene and not charger)
            or raw.count(b'OGEN_NATIVE_LAB_USB_SCENE_REPORT_V1')!=int(scene and not short)
            or raw.count(b'OGEN_NATIVE_LAB_USB_SCENE_REPORT_SHORT_V1')!=int(scene and short)
            or raw.count(b'OGEN_NATIVE_LAB_USB_CHARGER_REPORT_SHORT_V1')!=int(charger and not power and not charge)
            or raw.count(b'OGEN_NATIVE_LAB_USB_POWER_REPORT_SHORT_V1')!=int(power)
            or raw.count(b'OGEN_NATIVE_LAB_USB_RUNTIME_REPORT_V1')!=int(runtime)
            or raw.count(b'OGEN_NATIVE_LAB_USB_CHARGE_REPORT_SHORT_V1')!=int(charge)):
        raise ValueError('Native USB laboratory capability differs from the checked image')


def require_charger_read_mode(raw,declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_CHARGER_READ_V1')!=int(declared):
        raise ValueError('Charger reader differs from its isolated image scope')


def require_charge_trial_mode(raw, declared):
    count=sum(raw.count(f'OGEN_NATIVE_CHARGE_CONTROL_TRIAL_V{v}'.encode()) for v in (1,2))
    if type(declared)is not bool or count!=int(declared):
        raise ValueError('Charge write scope differs from its explicit isolated image')


def require_power_read_mode(raw,declared):
    if type(declared)is not bool or raw.count(b'OGEN_NATIVE_POWER_SENSORS_READ_V1')!=int(declared):
        raise ValueError('Power metrology differs from its isolated image scope')


def require_lab_usb_scope(declared,dependency,scene,charger,runtime=False):
    if (any(type(value)is not bool for value in (declared,dependency,scene,charger,runtime))
            or declared and sum((dependency,scene,charger,runtime))!=1
            or (scene or charger or runtime)and not declared):
        raise ValueError('USB export requires one isolated, typed diagnostic scope')


def require_touch_payload(raw, firmware, lab_usb):
    """The isolated report image has no input driver; ordinary images retain it."""
    if (type(lab_usb)is not bool or not firmware
            or raw.count(firmware)!=(0 if lab_usb else 1)):
        raise ValueError('Touch controller payload differs from the explicit diagnostic scope')


def require_system_graphics_mode(raw, declared):
    if (type(declared) is not bool
            or raw.count(b"OGEN_NATIVE_SYSTEM_COMPOSITOR_V1") != int(declared)
            or (declared and b"OGEN_NATIVE_SCENE_PREVIEW_V1" in raw)):
        raise ValueError("Native system compositor differs from the explicit image mode")


def require_resident_charge_mode(raw, declared):
    if (type(declared) is not bool
            or raw.count(b"OGEN_NATIVE_RESIDENT_CHARGE_SERVICE_V1") != int(declared)
            or raw.count(b"OGEN_NATIVE_CHARGE_ONLY_V1") != int(declared)
            or (declared and b"OGEN_NATIVE_CHARGE_ONLY_DISABLED_V1" in raw)
            or (declared and b"OGEN_NATIVE_RESIDENT_CHARGE_SERVICE_DISABLED_V1" in raw)):
        raise ValueError("Resident charging differs from the explicit image mode")


def require_runtime_trial_mode(raw, declared):
    if (type(declared) is not bool
            or raw.count(b"OGEN_NATIVE_RUNTIME_COMPOSITOR_TRIAL_V1") != int(declared)):
        raise ValueError("Runtime trial differs from its explicit storage-free image")


def require_recovery_trial_mode(raw, declared):
    if type(declared) is not bool or raw.count(b'OGEN_NATIVE_WATCHDOG_RECOVERY_TRIAL_V1') != int(declared):
        raise ValueError('Watchdog Recovery fault injection differs from its explicit declaration')

def require_native_scene_mode(raw, declared):
    present = b"OGEN_NATIVE_SCENE_PREVIEW_V1" in raw
    if type(declared) is not bool or present != declared:
        raise ValueError("Native scene preview requires its explicit offline validation path")
    if raw.count(b'OGEN_PUBLIC_SCENE_PIXEL_READBACK_V1') != int(declared):
        raise ValueError('Pixel readback is confined to the explicit storage-free public scene preview')


def validate(device, image, *, offline_scene=False):
    profile = contract()
    image = Path(image).resolve()
    meta = json.loads(read(image.with_suffix(".json"), 16384))
    normal=meta.get('normal_boot_probe',False)
    recovery_trial=meta.get('recovery_trial_probe',False)
    if type(recovery_trial) is not bool:
        raise ValueError('Typed watchdog Recovery qualification required')
    if type(normal)is not bool:raise ValueError('Typed boot preview mode required')
    short_usb=meta.get('lab_usb_short',False)
    if type(short_usb)is not bool or (short_usb and meta.get('lab_usb_report')is not True):
        raise ValueError('Short boot budget is confined to an explicit USB report image')
    expected = {"schema": 1, "device": device.id, "kind": KIND, "persistent_installation": False,
                "production_bsp": False, "uses_shared_kernel": True, "kernel_entry": CORE,
                "system_volume_owned": False, "input_available": False,
                "auto_reset_seconds": 65 if recovery_trial else 20 if short_usb else SECONDS, "load_address": profile.load_address,
                "boot_path": "boot" if normal else "recovery", "diagnostic_mode": "visual",
                "stock_template_sha256": profile.stock_boot_sha256,
                "board_dtb_sha256": profile.board_dtb_sha256,
                "firmware_command_line": profile.firmware_command_line}
    if any(meta.get(key) != value for key, value in expected.items()):
        raise ValueError("Preview metadata differs from the explicit native core contract")
    from device_support.probe_session import MAX_TRACE_RECORDS
    if "trace_record_capacity" in meta and (type(meta["trace_record_capacity"]) is not int
            or not 1 <= meta["trace_record_capacity"] <= MAX_TRACE_RECORDS):
        raise ValueError("Native diagnostic exceeds the collector record envelope")
    data = read(image, profile.recovery_partition_bytes)
    if len(data) != meta["bytes"] or hashlib.sha256(data).hexdigest() != meta["sha256"]:
        raise ValueError("Preview image changed")
    if verify_probe_bytes(data, profile, recovery=not normal) != meta["native_payload_sha256"]:
        raise ValueError("Preview native executable changed")
    part = parse_header(data[:1660], len(data))["components"]["kernel"]
    raw, _ = decode_kernel(data[part["offset"]:part["offset"] + part["bytes"]], profile)
    runtime_trial=meta.get('runtime_trial_probe',False)
    require_runtime_trial_mode(raw,runtime_trial)
    require_recovery_trial_mode(raw,recovery_trial)
    if recovery_trial and (not runtime_trial or meta.get('return_to_fastboot') is not False):
        raise ValueError('Recovery fault injection requires the runtime scope without a Fastboot flag')
    charge=meta.get('charge_trial_probe',False)
    require_charge_trial_mode(raw,charge)
    power=meta.get('power_read_probe',False)
    require_power_read_mode(raw,power)
    charger = meta.get('charger_read_probe',False)
    if charge and (not charger or power):raise ValueError('Charge control scope differs')
    if power and charger is not True:raise ValueError('Native power metrology requires its charger foundation')
    require_charger_read_mode(raw,charger)
    if charger:
        from installation_image import native_binding
        if (meta.get('charger_read_source_binding')!=native_binding() or not normal
                or meta.get('return_to_fastboot')is not True or not short_usb
                or meta.get('lab_usb_report')is not True or meta.get('input_mode')!='lab-disabled'
                or any(meta.get(k)for k in ('gpu_dependency_probe','native_scene_probe','storage_info_probe',
                    'storage_layout_probe','storage_write_probe','storage_volume_probe'))):
            raise ValueError('Charger reader cannot borrow GPU/storage/system authority')
    scene_campaign = meta.get("native_scene_probe", False)
    if type(scene_campaign) is not bool:
        raise ValueError("Typed native scene campaign required")
    scene = offline_scene or scene_campaign
    require_native_scene_mode(raw, scene)
    require_system_graphics_mode(raw, False)
    require_resident_charge_mode(raw, runtime_trial)
    require_recovery_guard_mode(raw, meta.get('recovery_guard_enabled',False))
    if meta.get('recovery_guard_enabled',False) is not runtime_trial:
        raise ValueError('Resident runtime qualification requires its recovery guard')
    if meta.get("resident_charge_enabled", False) is not runtime_trial:
        raise ValueError("Resident charging cannot borrow a diagnostic admission")
    if meta.get("native_graphics_enabled", False) is not False:
        raise ValueError("Native system compositor cannot enter a preview workflow")
    if meta.get("native_scene_preview", False) is not scene:
        raise ValueError("Native scene metadata differs from the executable scope")
    if scene:
        from installation_image import native_binding
        if (meta.get("native_scene_source_binding") != native_binding()
                or meta.get("accelerated_ready") is not False
                or not normal or meta.get("return_to_fastboot") is not True
                or meta.get("input_mode") != ("lab-disabled" if scene_campaign else "build-profile")
                or not meta.get("input_calibration_unit_sha256")
                or meta.get("lab_usb_report", False) is not scene_campaign
                or any(meta.get(k) for k in ("gpu_dependency_probe",
                        "storage_info_probe", "storage_layout_probe", "storage_write_probe",
                        "storage_volume_probe"))):
            raise ValueError("Native scene preview scope or source binding differs")
    if runtime_trial:
        from installation_image import native_binding
        if (meta.get('runtime_trial_source_binding') != native_binding()
                or meta.get('accelerated_ready') is not False or not normal
                or meta.get('return_to_fastboot') is not (not recovery_trial) or short_usb
                or meta.get('lab_usb_report') is not True or meta.get('input_mode') != 'build-profile'
                or not meta.get('input_calibration_unit_sha256')
                or any(meta.get(k) for k in ('gpu_dependency_probe','native_scene_probe',
                    'native_scene_preview','charger_read_probe','power_read_probe','charge_trial_probe',
                    'storage_info_probe','storage_layout_probe','storage_write_probe','storage_volume_probe'))):
            raise ValueError('Runtime qualification cannot borrow isolated probe or volume authority')
    if (meta.get("panel_power_enabled", False) is not (scene or runtime_trial)
            or any(meta.get(k,False)is not runtime_trial for k in ('system_power_enabled','system_status_enabled'))):
        raise ValueError('Diagnostic previews cannot own the system power controls')
    if any(marker in raw for marker in (b'OGEN_NATIVE_PERSISTENT_LIFETIME_V1',b'OGEN_NATIVE_PREFIX_ENROLLMENT_V1',b'OGEN_NATIVE_OWNED_VOLUME_V1')):
        raise ValueError('Installation capability cannot be consumed by a diagnostic preview workflow')
    for marker in (b'OGEN_NATIVE_SYSTEM_POWER_ENABLED_V1',b'OGEN_NATIVE_STATUS_ENABLED_V1',b'OGEN_NATIVE_BACKLIGHT_ENABLED_V1'):
        if raw.count(marker) != int(runtime_trial):
            raise ValueError('Runtime system capability differs from the declared scope')
    if "touch_firmware_sha256" in meta or meta.get('lab_usb_report'):
        import touch_check
        lab_usb=meta.get('lab_usb_report',False)
        if meta.get("touch_firmware_sha256") != (None if lab_usb and not runtime_trial else touch_check.FIRMWARE_SHA256):
            raise ValueError("Native controller firmware differs from the exact board artifact")
        blob = read(port.CACHE / "touch-firmware" / (touch_check.FIRMWARE_SHA256 + ".bin"), 65536)
        if hashlib.sha256(blob).hexdigest() != touch_check.FIRMWARE_SHA256:
            raise ValueError("Reference controller firmware changed")
        require_touch_payload(raw,blob,lab_usb and not runtime_trial)
        if lab_usb and not runtime_trial and (meta.get('input_mode')!='lab-disabled'
                or any(str(c).startswith(('touch-','storage-')) for c in meta.get('diagnostic_capabilities',[]))):
            raise ValueError('The isolated USB diagnostic cannot declare input or storage capabilities')
    require_write_mode(raw,meta.get('storage_write_probe',False))
    require_volume_mode(raw,meta.get('storage_volume_probe',False))
    require_return_mode(raw,meta.get('return_to_fastboot',False))
    require_normal_mode(raw,normal,meta.get('recovery_guard_enabled',False))
    require_gpu_mode(raw,meta.get('gpu_dependency_probe',False))
    require_gpu_identity_mode(raw,meta.get('gpu_identity_probe',False))
    require_gpu_reset_mode(raw,meta.get('gpu_reset_probe',False))
    require_gpu_irq_mode(raw,meta.get('gpu_irq_probe',False))
    require_gpu_memory_mode(raw,meta.get('gpu_memory_probe',False))
    require_gpu_dma_mode(raw,meta.get('gpu_dma_probe',False))
    require_gpu_clear_mode(raw,meta.get('gpu_clear_probe',False))
    require_gpu_job_irq_mode(raw,meta.get('gpu_job_irq_probe',False))
    require_gpu_fault_mode(raw,meta.get('gpu_fault_probe',False))
    require_gpu_shader_mode(raw,meta.get('gpu_shader_probe',False),meta.get('gpu_sampled_probe',False),meta.get('gpu_effects_probe',False),meta.get('gpu_materials_probe',False),meta.get('gpu_vertex_probe',False),meta.get('gpu_raster_probe',False))
    require_lab_usb_mode(raw,meta.get('lab_usb_report',False),short_usb,scene_campaign,charger,power,charge,runtime_trial)
    require_scanout_observation(raw,meta.get('scanout_observation',False),meta.get('gpu_raster_probe',False),meta.get('lab_usb_report',False),meta.get('display_irq_probe',False))
    require_display_irq_mode(raw,meta.get('display_irq_probe',False),meta.get('lab_usb_report',False),meta.get('gpu_clear_probe',False),meta.get('gpu_shader_probe',False),meta.get('gpu_job_irq_probe',False),meta.get('gpu_fault_probe',False))
    require_display_path_mode(raw,meta.get('display_path_probe',False),meta.get('display_irq_probe',False),meta.get('lab_usb_report',False))
    require_display_update_mode(raw,meta.get('display_update_probe',False),meta.get('display_path_probe',False),meta.get('display_irq_probe',False),meta.get('lab_usb_report',False))
    require_gpu_scanout_mode(raw,meta.get('gpu_scanout_probe',False),meta.get('display_update_probe',False),meta.get('gpu_scanout_tables_bytes',0))
    require_display_stream_mode(raw,meta.get('display_stream_probe',False),meta.get('gpu_scanout_probe',False),
                                meta.get('display_stream_version'),meta.get('display_stream_tables_bytes',0))
    require_lab_usb_scope(meta.get('lab_usb_report',False),meta.get('gpu_dependency_probe',False),scene_campaign,charger,runtime_trial)
    if meta.get('gpu_shader_probe') and (not meta.get('lab_usb_report') or not meta.get('gpu_dma_probe')
            or any(meta.get(k) for k in ('gpu_clear_probe','gpu_job_irq_probe','gpu_fault_probe'))):
        raise ValueError('GPU shader requires the isolated DMA/code scope')
    code_bytes=meta.get('gpu_shader_arena_bytes',0)
    if type(code_bytes)is not int or code_bytes!=(557056 if meta.get('gpu_raster_probe') else 16384 if meta.get('gpu_sampled_probe') or meta.get('gpu_effects_probe') or meta.get('gpu_materials_probe') or meta.get('gpu_vertex_probe') else 12288 if meta.get('gpu_shader_probe') else 0):
        raise ValueError('GPU code reservation differs from image mode')
    if meta.get('gpu_fault_probe') and (not meta.get('lab_usb_report') or not meta.get('gpu_dma_probe') or meta.get('gpu_clear_probe') or meta.get('gpu_job_irq_probe')):
        raise ValueError('GPU fault tests require the separate DMA-only scope')
    if meta.get('gpu_job_irq_probe') and not meta.get('gpu_clear_probe'):
        raise ValueError('GPU JOB IRQ requires both bounded DMA and pixel batches')
    if meta.get('gpu_clear_probe') and not meta.get('gpu_dma_probe'):
        raise ValueError('GPU pixels require the explicit DMA qualification')
    if meta.get('gpu_dma_probe') and not meta.get('gpu_memory_probe'):
        raise ValueError('GPU DMA cannot bypass the empty-AS qualification')
    dma_bytes=meta.get('gpu_dma_arena_bytes',0)
    if type(dma_bytes)is not int or dma_bytes!=(32768 if meta.get('gpu_dma_probe') else 0):
        raise ValueError('GPU DMA reservation differs from the image mode')
    if meta.get('gpu_memory_probe') and not meta.get('gpu_irq_probe'):
        raise ValueError('GPU memory requires IRQ qualification')
    arena_bytes=meta.get('gpu_private_arena_bytes',0)
    if type(arena_bytes)is not int or arena_bytes!=(16384 if meta.get('gpu_memory_probe') else 0):
        raise ValueError('GPU private reservation size differs from the image mode')
    if meta.get('gpu_irq_probe') and not meta.get('gpu_reset_probe'):
        raise ValueError('GPU IRQ cannot bypass reset qualification')
    if meta.get('gpu_reset_probe') and not meta.get('gpu_identity_probe'):
        raise ValueError('GPU reset cannot bypass the identity power lease')
    if meta.get('gpu_identity_probe') and not meta.get('gpu_dependency_probe'):
        raise ValueError('GPU identity cannot bypass the dependency checkpoint')
    if meta.get('gpu_dependency_probe'):
        from installation_image import native_binding
        if meta.get('gpu_native_source_binding')!=native_binding():raise ValueError('Native GPU checkpoint sources changed')
    if meta.get('gpu_dependency_probe') and (not normal or meta.get('return_to_fastboot') is not True
            or meta.get('input_mode')!=('lab-disabled' if meta.get('lab_usb_report') else 'build-profile')
            or not meta.get('input_calibration_unit_sha256')
            or any(meta.get(k) for k in ('storage_info_probe','storage_layout_probe','storage_write_probe','storage_volume_probe'))):
        raise ValueError('GPU dependency checkpoint must have no storage capability and an early return')
    if normal and meta.get('return_to_fastboot') is not True and not recovery_trial:
        raise ValueError('Normal boot requires its qualified native return route')
    if meta.get('return_to_fastboot') and (meta.get('storage_write_probe') or meta.get('storage_volume_probe')):
        raise ValueError('First fastboot-return qualification cannot include a writable file lease')
    if meta.get('storage_volume_probe'):
        from device_support import lab_volume
        digest=meta.get('storage_volume_sha256')
        if not isinstance(digest,str) or not re.fullmatch('[a-f0-9]{64}',digest):raise ValueError('Factory volume plan digest required')
        blob=read(port.CACHE/'storage-fixtures'/('volume-'+digest+'.bin'),132)
        if (hashlib.sha256(blob).hexdigest()!=digest or raw.count(blob)!=1
            or lab_volume.decode_plan(blob)!=meta.get('storage_volume_scope')
            or meta.get('storage_volume_unit_sha256')!=meta.get('input_calibration_unit_sha256')
            or meta.get('storage_write_probe') or not meta.get('storage_layout_probe') or not meta.get('storage_info_probe')):
            raise ValueError('Factory volume scope or selected-unit binding differs from its native image')
    if meta.get('storage_write_probe'):
        from device_support import lab_fixture
        digest=meta.get('storage_fixture_sha256')
        if not isinstance(digest,str) or not re.fullmatch('[a-f0-9]{64}',digest):raise ValueError('Fixture payload digest required')
        blob=read(port.CACHE/'storage-fixtures'/(digest+'.bin'),104)
        if (hashlib.sha256(blob).hexdigest()!=digest or raw.count(blob)!=1
            or raw.count(b'OGEN_NATIVE_WRITE_ENABLED_V1')!=1
            or lab_fixture.decode_plan(blob)!=meta.get('storage_write_scope')
            or meta.get('storage_fixture_unit_sha256')!=meta.get('input_calibration_unit_sha256')
            or not meta.get('storage_layout_probe') or not meta.get('storage_info_probe')):
            raise ValueError('Write scope or selected-unit binding differs from the exact native image')
    if (raw[64:72] != struct.pack("<2I",0xd2a80401,0xd61f0020)
            or struct.unpack_from("<Q",raw,16)[0] != HEAP_END-profile.load_address
            or any(raw[72:CORE-profile.load_address])):
        raise ValueError("Core entry trampoline or reserved gap changed")
    if extract(raw) != meta["diagnostic_session"]:
        raise ValueError("Preview session differs from its executable")
    return profile, image, meta


def summarize(before, after, session):
    fresh, stages, matched = session_stages(before, after, session)
    base, heap = stages.get(0x90, (0, 0))
    mmu, entry = stages.get(0x91, (0, 0))
    width, height = stages.get(0x95, (0, 0))
    irqs, elapsed = stages.get(0x94, (0, 0))
    finished, final_irqs = stages.get(0x97, (0, 0))
    failure = next((stage for stage in (0xe0, 0xe1, 0xe3) if stage in stages), None) if matched else None
    survey = None
    if matched and 0xa0 in stages:
        before_clock, active_clock = stages[0xa0]
        status, error = stages.get(0xa2, (None, None))
        chip, heartbeat = stages.get(0xa3, (0, None))
        contacts, frame_error = stages.get(0xa4, (None, None))
        survey = {"clock_before": before_clock, "clock_active": active_clock,
                  "clock_restored": bool(0xa6 in stages and stages[0xa6][0] & (1 << 11) == before_clock & (1 << 11)),
                  "status_register": status, "transport_error": error,
                  "firmware_ready": bool((status == 0x5a5a5a5a and error == 0) or stages.get(0xab,(0,0))[0] == 1),
                  "firmware_loaded": bool(stages.get(0xab,(0,0))[0] == 1),
                  "firmware_load_error": stages[0xab][1] if 0xab in stages and stages[0xab][0] == 0 else None,
                  "chip_id": chip or None, "heartbeat": heartbeat if chip else None,
                  "frame_read_ok": bool(contacts is not None and frame_error == 0),
                  "contact_count": contacts if frame_error == 0 else None,
                  "frame_error": frame_error, "native_ui_input_available": False}
        raw_status, raw_start = stages.get(0xac, (None, None))
        survey.update(controller_status_raw=raw_status, controller_start_raw=raw_start)
    dependencies = None
    if matched and 0xb1 in stages:
        mode, signals = stages[0xb1]
        prepared = stages.get(0xb2, (None, None))[0]
        restored = stages.get(0xb3, (None, None))[0]
        power = {}
        for name, stage in (("chip_id",0xb8),("enable",0xb9),("actual",0xba),("voltage",0xbb)):
            value, error = stages.get(stage, (None,None))
            power[name] = {"value": value if error == 0 else None, "error": error}
        enable = power["enable"]["value"]
        actual = power["actual"]["value"]
        voltage = power["voltage"]["value"]
        dependencies = {"sda_gpio":82,"scl_gpio":83,
                        "mode_before":{"sda":(mode>>8)&7,"scl":(mode>>12)&7},
                        "mode_prepared": {"sda":(prepared>>8)&7,"scl":(prepared>>12)&7} if prepared is not None else None,
                        "mode_restored": (restored&0x7700)==(mode&0x7700) if restored is not None else None,
                        "sda_input":bool(signals&(1<<18)),"scl_input":bool(signals&(1<<19)),
                        "pwrap_status_raw":stages.get(0xb0,(None,None))[0],"pmic_fields":power,
                        "rail_requested_enabled":bool(enable&1) if enable is not None else None,
                        "rail_actual_enabled":bool(actual&(1<<15)) if actual is not None else None,
                        "rail_voltage_uv":{9:2800000,11:3000000}.get((voltage>>8)&15) if voltage is not None else None,
                        "power_observation_phase":"before-initialization",
                        "pmic_register_writes":(None if stages.get(0xbc,(0,0))[0] and stages.get(0xbc,(0,0))[1]
                                                else bool(stages.get(0xbc,(0,0))[0])),
                        "pmic_write_attempted":bool(stages.get(0xbc,(0,0))[0]),
                        "rail_activation_succeeded":stages[0xbc][1]==0 if 0xbc in stages else None,
                        "rail_original_state_restored":stages[0xbd]==(1,0) if 0xbd in stages else None}
    contact_bounds = None
    if matched and 0xbe in stages:
        low,high=stages[0xbe]
        contact_bounds={"min_x":low>>32,"min_y":low&0xffffffff,"max_x":high>>32,"max_y":high&0xffffffff}
    transfer_failure = None
    if matched and 0xc1 in stages:
        count,description=stages[0xc1]
        control,geometry=stages.get(0xc2,(None,None))
        transfer_failure={'write_index':count,'is_write':bool(description>>63),
                          'register':(description>>32)&0xff,'payload_bytes':description&0xffffffff,
                          'control':control&0xffff if control is not None else None,
                          'delay_len':(control>>16)&0xffff if control is not None else None,
                          'transfer_len':(control>>32)&0xffff if control is not None else None,
                          'transaction_count':control>>48 if control is not None else None,
                          'slave':geometry&0xffff if geometry is not None else None,
                          'timing':(geometry>>32)&0xffff if geometry is not None else None,
                          'low_timing':geometry>>48 if geometry is not None else None,
                          'rail_at_error':{name:{'value':stages[tag][0] if stages[tag][1]==0 else None,
                                                 'error':stages[tag][1]} for name,tag in
                              (('enable',0xc9),('actual',0xca),('voltage',0xcb)) if tag in stages}}
    cases=[]
    if matched:
        for index in range(4):
            if 0xd0+index not in stages:
                continue
            outcome,registers=stages[0xd0+index]
            phase,error=outcome&255,(outcome>>8)&255
            cases.append({'id':index,'timing_profile':'original-400k' if index&1 else 'conservative',
                          'order':'write-read' if index&2 else 'read-write-read',
                          'phase':phase,'error':error,
                          'readback':(outcome>>16)&255 if outcome&(1<<24) else None,
                          'write_readback_verified':phase==5 or (phase==0 and error==0),
                          'reset_acknowledged':phase==0 and error==0,
                          'status':registers&0xffff,'start':(registers>>16)&0xffff,
                          'fifo_status':(registers>>32)&0xffff,'control':registers>>48})
    selection=stages.get(0xd4,(255,0)) if matched else (255,0)
    selected_case=next((c['id'] for c in cases if c['id']==selection[0]
                        and selection[1]&(1<<c['id']) and c['reset_acknowledged']),None)
    calibration=None
    ui_input=False
    if matched and any(tag in stages for tag in (0x100,0x101,0x103)):
        anchors=[]
        for index in range(5):
            if 0x110+index in stages:
                raw,target=stages[0x110+index]
                anchors.append({'index':index,'raw':[raw>>32,raw&0xffffffff],
                                'target':[target>>32,target&0xffffffff]})
        geometry,residual=stages.get(0x101,(0,None))
        complete=(geometry==((800<<32)|1280) and residual is not None and residual<=1024
                  and len(anchors)==5 and stages.get(0x100,(0,0))[0]==5)
        complete=bool(complete and all(0<=v<=4095 for a in anchors for v in a['raw']))
        if complete:
            from device_support.lab_calibration import fit
            try:complete=fit(anchors,800,1280)['maximum_residual_sq']==residual
            except ValueError:complete=False
        down_up,move_cancel=stages.get(0x103,(0,0))
        delivered={'down':down_up>>32,'up':down_up&0xffffffff,
                   'move':move_cancel>>32,'cancel':move_cancel&0xffffffff}
        ui_input=bool(complete and delivered['down']>0 and delivered['up']>0)
        calibration={'kind':'five-point-affine','width':800,'height':1280,'complete':complete,
                     'source':'build-profile' if stages.get(0x105,(0,0))[0]==1 else 'guided-native',
                     'completed_targets':stages.get(0x100,(0,0))[0],
                     'retries':stages.get(0x100,(0,0))[1],'anchors':anchors,
                     'validation_residual_sq':residual,'hal_delivered':delivered,
                     'rejected_raw_records':stages.get(0x104,(0,0))[0]}
        if survey is not None:survey['native_ui_input_available']=ui_input
    proven = bool(matched and base == entry == CORE and heap == HEAP_END and mmu & 0x81005 == 0x81005
                  and (width, height) == (800, 1280) and 0x94 in stages and max(irqs,final_irqs) > 0)
    card_info=None
    configuration=None
    if matched and 0x130 in stages:
        phase,error=stages[0x130]
        response,interrupts=stages.get(0x131,(None,None))
        transferred,flags=stages.get(0x132,(0,0))
        sectors,fields=stages.get(0x133,(0,0))
        observed=0x133 in stages
        revision,width,timing,partition,sector_size=(((fields>>shift)&255 if observed else None) for shift in (0,8,16,24,32))
        restored=bool(flags&(1<<32))
        valid_geometry=(observed and 3<=revision<=8 and 4096<=sectors<0xffffffff
                        and width&0x7f in (0,1,2,5,6) and timing&15<=3 and timing>>4<=4
                        and partition<=7 and sector_size<=1 and fields>>40==0)
        valid_response=(response is not None and response&0xfff9a080==0
                        and bool(response&0x100) and (response>>9)&15 in (4,5))
        transport_complete=bool(phase==5 and error in (0,11) and transferred==512 and restored
                      and valid_response and interrupts==0x1100 and flags&0xffffffff==0)
        capture_requested=(0x134 in stages or any(0x150+i in stages for i in range(32)))
        payload_complete=(stages.get(0x134)==(1,512) and all(0x150+i in stages for i in range(32)))
        if payload_complete and transport_complete:
            configuration=b''.join(struct.pack('<QQ',*stages[0x150+i]) for i in range(32))
        payload_fields_match=bool(configuration is not None and observed
            and sectors==int.from_bytes(configuration[212:216],'little')
            and (revision,width,timing,partition,sector_size)==tuple(configuration[i] & (7 if i==179 else 255)
                                                                  for i in (192,183,185,179,61)))
        complete=bool(transport_complete and error==0 and valid_geometry
                      and (not capture_requested or payload_fields_match))
        card_info={'source':'fresh-native-session','method':'one-block-ext-csd-pio',
                   'phase':phase,'error':error,'complete':complete,'transferred_bytes':transferred,
                   'transfer_complete':transport_complete,'payload_captured':configuration is not None,
                   'payload_fields_match':payload_fields_match,
                   'payload_sha256':hashlib.sha256(configuration).hexdigest() if configuration is not None else None,
                   'response':response,'interrupts':interrupts,'configuration_restored':restored,
                   'sectors_512':sectors if valid_geometry else None,
                   'capacity_bytes':sectors*512 if valid_geometry else None,
                   'revision':revision,'bus_width_code':width,'timing_code':timing,
                   'partition_access':partition,'sector_size_code':sector_size,
                   'flash_writes':False,'block_reads':False,'native_block_available':False}
        if configuration is not None:
            card_info['configuration']={
                'cache_control':configuration[33],'power_off_notification':configuration[34],
                'native_sector_size_code':configuration[63],'use_native_sector':configuration[62],
                'partition_config':configuration[179],'card_type':configuration[196],
                'driver_strength':configuration[197],'write_reliability_parameter':configuration[166],
                'erase_group_size':configuration[224],'write_protect_group_size':configuration[221],
                'boot_size_multiplier':configuration[226],'rpmb_size_multiplier':configuration[168],
                'command6_timeout':configuration[248],
                'cache_size_register':int.from_bytes(configuration[249:253],'little'),
                'firmware_version_hex':configuration[254:262].hex(),
                'pre_eol_info':configuration[267],'device_life_time_a':configuration[268],
                'device_life_time_b':configuration[269]}
    layout=None
    if matched and 0x140 in stages:
        phase,error=stages[0x140]
        def sector(tag):
            lba,value=stages.get(tag,(None,0))
            return {'lba':lba,'crc32':value&0xffffffff,'valid':value>>32==1}
        mbr,primary,backup=(sector(tag) for tag in (0x141,0x142,0x143))
        expected,guid=stages.get(0x144,(0,0));first,last=stages.get(0x145,(0,0))
        primary_lba,backup_lba=stages.get(0x146,(0,0));counts,observed=stages.get(0x147,(0,0))
        used,blocks=stages.get(0x148,(0,0));reads,restored=stages.get(0x149,(0,0))
        driver,reply=stages.get(0x14a,(0,0));last_lba,fifo=stages.get(0x14b,(0,0))
        count,size=counts&0xffffffff,counts>>32
        p_used,b_used=used&0xffffffff,used>>32
        p_blocks,b_blocks=blocks&0xffffffff,blocks>>32
        p_expected,b_expected=expected&0xffffffff,expected>>32
        p_crc,b_crc=observed&0xffffffff,observed>>32
        capacity=card_info.get('sectors_512') if card_info else None
        bounded=bool(capacity and 1<=count<=128 and size in (128,256,512)
                     and 34<=first<=last<capacity-1
                     and 2<=primary_lba and primary_lba+p_blocks<=first
                     and last<backup_lba and backup_lba+b_blocks<=capacity-1
                     and p_blocks==b_blocks==(count*size+511)//512)
        r1=reply&0xffffffff
        last_response_valid=(r1&0xfff9a080==0 and bool(r1&0x100) and (r1>>9)&15 in (4,5))
        complete=bool(card_info and card_info['complete'] and card_info['payload_captured']
             and card_info['payload_fields_match'] and phase==6 and error==0 and bounded
             and all(s['valid'] for s in (mbr,primary,backup))
             and (mbr['lba'],primary['lba'],backup['lba'])==(0,1,capacity-1)
             and p_expected==b_expected==p_crc==b_crc and p_used==b_used<=count and guid>>33==0
             and reads==restored==3+p_blocks+b_blocks
             and driver==(5|(512<<16)|(1<<32)) and last_response_valid and reply>>32==0x1100 and fifo==0
             and last_lba==backup_lba+b_blocks-1)
        layout={'source':'fresh-native-session','method':'bounded-cmd17-dual-gpt','phase':phase,'error':error,
                'complete':complete,'mbr':mbr,'primary_header':primary,'backup_header':backup,
                'usable_first':first,'usable_last':last,'primary_entries_lba':primary_lba,'backup_entries_lba':backup_lba,
                'entry_count':count,'entry_size':size,'used_partitions':p_used,'backup_used_partitions':b_used,
                'expected_primary_crc32':p_expected,'expected_backup_crc32':b_expected,
                'primary_table_crc32':p_crc,'backup_table_crc32':b_crc,'disk_guid_crc32':guid&0xffffffff,
                'disk_guid_present':bool(guid&(1<<32)),'disk_identity_policy':'t40-observe-missing-guid',
                'primary_table_sectors':p_blocks,'backup_table_sectors':b_blocks,
                'successful_reads':reads,'configuration_restored_reads':restored,
                'last_lba':last_lba,'driver_phase':driver&255,'received_bytes':(driver>>16)&0xffff,
                'last_response':reply&0xffffffff,'last_interrupts':reply>>32,'last_fifo':fifo,
                'block_reads':reads>0,'flash_writes':False,'native_block_available':False}
    write=None
    if matched and 0x170 in stages:
        phase,error=stages[0x170];first,second=stages.get(0x171,(0,0))
        original_crc,pattern_crc=stages.get(0x172,(0,0));flags,writes=stages.get(0x173,(0,0))
        ready,restored=stages.get(0x174,(0,0));driver,response=stages.get(0x175,(0,0))
        interrupts,queries=stages.get(0x176,(0,0));reads,attempts=stages.get(0x177,(0,0))
        capacity=card_info.get('sectors_512',0) if card_info else 0
        complete=bool(all(tag in stages for tag in range(0x170,0x178)) and layout and layout['complete']
            and card_info.get('configuration',{}).get('cache_control')==0 and phase==5 and error==0
            and 34<=first and first%8==0 and second==first+1<capacity and flags==63
            and writes==ready==restored==attempts==3 and reads==6
            and driver==(6|(512<<16)|(1<<32)|(1<<33)|(1<<34))
            and response>>32==0x900 and response&0xffffa080==0 and (response>>9)&15 in (4,6)
            and interrupts==0x1100 and 2<=queries<=4096)
        write={'source':'fresh-native-session','method':'two-file-sectors-cmd24-pio','phase':phase,'error':error,
               'complete':complete,'first_lba':first,'second_lba':second,'flags':flags,
               'initial_crc32':[original_crc&0xffffffff,original_crc>>32],
               'pattern_crc32':[pattern_crc&0xffffffff,pattern_crc>>32],
               'successful_writes':writes,'card_ready_writes':ready,'configuration_restored_writes':restored,
               'successful_reads':reads,'write_attempts':attempts,'driver_phase':driver&255,
               'transferred_bytes':(driver>>16)&0xffff,'last_response':response&0xffffffff,
               'last_status_response':response>>32,'last_interrupts':interrupts,'status_queries':queries,
               'flash_write_attempted':bool(attempts or driver&(1<<32)),
               'native_block_available':False,'system_volume_owned':False,'power_loss_tested':False}
    volume=None
    if matched and 0x180 in stages:
        capacity=card_info.get('sectors_512',0) if card_info else 0
        phase,error=stages[0x180];first,count=stages.get(0x181,(0,0))
        reads,writes=stages.get(0x182,(0,0));flushes,elapsed=stages.get(0x183,(0,0))
        suite,file_bytes=stages.get(0x184,(0,0))
        complete=bool(all(tag in stages for tag in range(0x180,0x185)) and layout and layout['complete']
            and card_info.get('configuration',{}).get('cache_control')==0 and phase==4 and error==0
            and first>=34 and first%8==0 and count==2048 and first+count<capacity-33
            and reads>=513 and 0<writes<=512 and flushes>=5 and elapsed>0 and suite==0x0309 and file_bytes==1048576+8192)
        volume={'source':'fresh-native-session','method':'guarded-file-native-block-gen-cypher-v7',
                'phase':phase,'error':error,'complete':complete,'first_lba':first,'sectors':count,
                'successful_reads':reads,'successful_writes':writes,'durability_barriers':flushes,
                'elapsed_ticks':elapsed,'crypto_suite':suite,'crypto_release':'7.0.0' if suite==0x0309 else None,
                'factory_block_available':complete,'native_block_available':False,
                'system_volume_owned':False,'power_loss_tested':False}
    storage=None
    if matched and (0x123 in stages or all(tag in stages for tag in (0x120,0x121,0x122))):
        words=[]
        for tag in (0x120,0x121,0x122):
            if tag not in stages:break
            a,b=stages[tag];words.extend((a&0xffffffff,a>>32,b&0xffffffff,b>>32))
        present=len(words)==12
        readable=present and any(word!=0xffffffff for word in words[:11])
        cfg,sta,dma=(words[0],words[7],words[8]) if present else (0,0,0)
        gates=stages.get(0x123,(None,0))[0]
        storage={'source':'fresh-native-session','registers_readable':readable,
                 'snapshot_collected':present,'clock_gate_status':gates,
                 'host_clock_gated':bool(gates&4) if gates is not None and gates!=0xffffffff else None,
                 'card_clock_gated':bool(gates&64) if gates is not None and gates!=0xffffffff else None,
                 'skipped_unclocked_host':stages.get(0x124,(0,0))[0]==1,
                 'all_zero':all(word==0 for word in words[:11]) if present else None,
                 'registers':dict(zip(('cfg','iocon','pins','interrupt_status','interrupt_enable','fifo_status',
                     'sdc_cfg','sdc_status','dma_cfg','revision_110','revision_114'),words[:11])),
                 'clock_stable':bool(cfg&0x80) if readable else None,
                 'sdmmc_mode':bool(cfg&1) if readable else None,
                 'idle':bool(sta&3==0 and dma&1==0) if readable else None,
                 'snapshot_register_writes':False,
                 'register_writes':bool(card_info and card_info['phase']>=1),
                 'card_commands':bool(card_info and card_info['phase']>=2),
                 'block_reads':bool(layout and layout['block_reads']),
                 'flash_write_attempted':bool((write and write['flash_write_attempted']) or (volume and volume['phase']>=3)),
                 'native_block_available':False}
    peripheral = None
    if matched and dependencies is not None:
        prepared=dependencies['mode_prepared']
        ready=dependencies['rail_activation_succeeded']
        power_ready=ready if ready is not None else dependencies['rail_actual_enabled']
        if transfer_failure and 'actual' in transfer_failure['rail_at_error']:
            actual=transfer_failure['rail_at_error']['actual']['value']
            power_ready=bool(actual&(1<<15)) if actual is not None else None
        errors=([survey['frame_error'],survey['firmware_load_error'],survey['transport_error']]
                if survey else [])
        if cases and selected_case is None:
            errors.extend(c['error'] for c in cases)
        bus_error=next((value for value in errors if value not in (None,0)),
                       0 if any(value==0 for value in errors) else None)
        peak=stages.get(0xbf,(None,0))[0]
        peripheral={'id':'touch','source':'fresh-native-session','power_ready':power_ready,
                    'pinmux_ready':prepared=={'sda':1,'scl':1} if prepared is not None else None,
                    'bus_error':bus_error,
                    'firmware_ready':survey['firmware_ready'] if survey else None,
                    'frames_observed':bool(stages[0xbf][1]) if 0xbf in stages else None,
                    'contacts_observed':bool(peak) if peak is not None else None,
                    'calibration_ready':calibration['complete'] if calibration else False,'ui_integrated':ui_input}
    findings=peripheral_findings(peripheral) if peripheral else []
    if storage is not None:
        if storage['skipped_unclocked_host']:
            findings.append({'code':'storage-host-clock-gated','peripheral':'emmc','automatic_action':False,
                             'next':'Establish clock ownership and inherited DMA quiescence before enabling the host'})
        elif storage['snapshot_collected'] and layout is None:
            findings.append({'code':'storage-block-driver-required','peripheral':'emmc','automatic_action':False,
                             'next':'Use the native state to implement bounded read-only card transactions before claiming an OS volume'})
    if card_info is not None and not card_info['complete']:
        findings.append({'code':'storage-card-info-incomplete','peripheral':'emmc','automatic_action':False,
                         'next':'Inspect the bounded CMD8 phase/error, response and FIFO progress before another card command'})
    if layout is not None:
        qualified=bool(volume and volume['complete'])
        findings.append({'code':('storage-volume-ownership-required' if qualified else 'storage-volume-driver-required') if layout['complete'] else 'storage-layout-incomplete',
                         'peripheral':'emmc','automatic_action':False,
                         'next':('Establish a dedicated persistent OS volume and autonomous boot; the qualified disposable file grants no partition ownership' if qualified
                                 else 'Select an explicitly bounded OS volume after partition verification') if layout['complete']
                                else 'Inspect the last read, driver error and GPT phase; do not retry or write automatically'})
    if volume is not None and not volume['complete']:
        findings.append({'code':'storage-encrypted-volume-incomplete','peripheral':'emmc','automatic_action':False,
                         'next':'Inspect the bounded volume preimage, heap, crypto and commit phase; finalize its exact inode after restoring originals'})
    if write is not None and not write['complete']:
        findings.append({'code':'storage-disposable-write-incomplete','peripheral':'emmc','automatic_action':False,
                         'next':'Inspect the bounded file scope and write/programming status; retain rollback and remove only the disposable inode'})
    from status_result import summarize as status_summary
    from gpu_result import summarize as gpu_summary
    return {"fresh_records": fresh, "diagnostic_session_matched": matched,
            "system_status_and_rendering":status_summary(stages,matched),
            "gpu_identity":gpu_summary(stages,matched),
            "firmware_handoff_parsed": bool(matched and 0x8a in stages),
            "retained_memory_contract_accepted": bool(matched and 0x8c in stages),
            "core_preparation_reached": bool(matched and stages.get(0x90) == (CORE, HEAP_END)),
            "fault_stage": failure,
            "touch_transport_survey": survey,
            "touch_dependency_survey": dependencies,
            "peripheral_observations":[peripheral] if peripheral else [],
            "device_lab_findings":findings,
            "raw_contact_bounds":contact_bounds,
            "first_touch_transfer_failure":transfer_failure,
            "touch_register_self_tests":cases,
            "selected_touch_transport_case":selected_case,
            "touch_calibration":calibration,
            "storage_controller_survey":storage,
            "storage_card_info":card_info,
            "storage_configuration_hex":configuration.hex() if configuration is not None else None,
            "storage_layout":layout,
            "storage_write":write,
            "storage_volume":volume,
            "fastboot_return_prepared":bool(matched and stages.get(0x190)==(1,0)),
            "fastboot_return_error":stages.get(0x190,(None,None))[1] if matched else None,
            "raw_frames_observed":bool(stages[0xbf][1]) if matched and 0xbf in stages else None,
            "peak_raw_contacts":stages.get(0xbf,(0,None))[0] if matched and 0xbf in stages else None,
            "exception": ({"syndrome": stages[0xe1][0], "pc": stages[0xe1][1],
                           "address": stages.get(0xe2, (None, 0))[0]} if matched and 0xe1 in stages else None),
            "entropy_adapter_ready": bool(matched and stages.get(0x92) == (1, 64)),
            "native_execution_observed": proven, "shared_core_first_frame": bool(matched and width == 800 and height == 1280),
            "shared_core_main_loop": proven, "timer_irqs_at_ready": irqs, "ready_elapsed_ticks": elapsed,
            "preview_duration_completed": bool(proven and failure is None and finished >= 13_000_000 * SECONDS and final_irqs >= irqs),
            "production_installed": False, "input_available":ui_input, "system_volume_owned": False}
