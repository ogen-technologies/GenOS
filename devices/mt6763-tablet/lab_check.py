#!/usr/bin/env python3
"""One offline acceptance batch for the exact T40 native image; no USB API."""
import argparse
from functools import partial
import json
from pathlib import Path

import core_check
import core_preview
import touch_check
from device_support.catalog import load
from device_support.discovery.bundle import read


def run(image, snapshot, bootloader, *, validator=None):
    validator=validator or core_preview.validate
    results=[]
    def check(name, action, *, requires=()):
        if any(not next((x['passed'] for x in results if x['id']==key),False) for key in requires):
            results.append({'id':name,'passed':False,'status':'blocked-by-dependency'});return
        try:
            detail=action()
            results.append({'id':name,'passed':True,'status':'passed','detail':detail})
        except (ValueError,OSError,RuntimeError,ImportError,KeyError) as error:
            results.append({'id':name,'passed':False,'status':'failed-or-unavailable','reason':str(error)})
    def image_check():
        _,_,metadata=validator(load('mt6763-tablet'),image)
        return {'sha256':metadata['sha256'],'native_payload_sha256':metadata['native_payload_sha256'],
                'storage_write_probe':metadata.get('storage_write_probe',False),
                'storage_volume_probe':metadata.get('storage_volume_probe',False)}
    # The optional return path has a separate PMIC write contract; it can never
    # borrow acceptance from the eMMC writer or the ordinary read-only batch.
    check('image-and-controller-integrity',image_check)
    first_meta=None
    try:first_meta=validator(load('mt6763-tablet'),image)[2]
    except (ValueError,OSError,KeyError):pass
    scene_preview = bool(first_meta and (first_meta.get('native_scene_preview') or first_meta.get('native_graphics_enabled') or first_meta.get('runtime_trial_probe')))
    resident = bool(first_meta and first_meta.get('resident_charge_enabled'))
    if resident:
        import charge_mode_check
        check('bounded-charge-only-lifecycle',charge_mode_check.run,requires=('image-and-controller-integrity',))
    if first_meta and (first_meta.get('charger_read_probe') or resident):
        import charger_bus_check
        import charger_read_check
        check('original-charger-bus-topology',lambda:charger_bus_check.run(snapshot),requires=('image-and-controller-integrity',))
        check('bounded-charger-read-protocol',charger_read_check.run,requires=('original-charger-bus-topology',))
    if first_meta and (first_meta.get('power_read_probe') or first_meta.get('charge_trial_probe') or resident):
        import gauge_current_check
        import thermal_check
        check('original-gauge-current-abi',lambda:gauge_current_check.run(snapshot),requires=('image-and-controller-integrity',))
        check('native-power-read-models',gauge_current_check.models,requires=('original-gauge-current-abi',))
        check('original-thermistor-abi',lambda:thermal_check.run(snapshot),requires=('original-gauge-current-abi',))
        check('native-thermistor-models',thermal_check.models,requires=('original-thermistor-abi',))
    if first_meta and (first_meta.get('charge_trial_probe') or resident):
        import charge_trial_check
        check('bounded-charge-control-models',lambda:charge_trial_check.run(snapshot),requires=('original-thermistor-abi','bounded-charger-read-protocol'))
    if first_meta and first_meta.get('runtime_trial_probe'):
        import runtime_trial_check
        check('bounded-full-runtime-lifecycle',runtime_trial_check.run,requires=('image-and-controller-integrity',))
    if first_meta and first_meta.get('native_scene_probe'):
        import native_scene_check
        check('public-ogen-scene-campaign',native_scene_check.run,
              requires=('image-and-controller-integrity',))
    if first_meta and first_meta.get('scanout_regions_enabled'):
        def status_protocol():
            import status_check
            return status_check.run(snapshot)
        check('original-status-overlay-protocol',status_protocol,requires=('image-and-controller-integrity',))
    if first_meta and (first_meta.get('scanout_observation') or scene_preview):
        def display_protocol():
            import gpu_check
            return gpu_check.run(snapshot)['scanout_control_contract']
        check('original-display-control-abi',display_protocol,requires=('image-and-controller-integrity',))
    if first_meta and (first_meta.get('display_irq_probe') or scene_preview):
        def display_irq_protocol():
            import scanout_irq_check
            import gpu_polarity_check
            import gpu_check
            from rng_check import original_kernel
            raw = original_kernel(snapshot)[1]
            irq = scanout_irq_check.inspect(raw, touch_check.symbols(raw))
            polarity = gpu_polarity_check.run(snapshot)
            cases = [c for c in polarity['cases'] if c['intid'] == 246 and c['flags'] == 8]
            if len(cases) != 3 or any(c['address'] != 0x0c530638 or not c['value'] & (1 << 22) for c in cases):
                raise ValueError('Exact OVL0 polarity cases required')
            return {'interrupt_contract':irq,'polarity_cases':cases,'native_hardware_tested':False}
        check('original-display-frame-irq-abi',display_irq_protocol,requires=('original-display-control-abi',))
    if first_meta and (first_meta.get('display_path_probe') or scene_preview):
        def display_path_protocol():
            import scanout_path_check
            from rng_check import original_kernel
            raw = original_kernel(snapshot)[1]
            return scanout_path_check.inspect(raw, touch_check.symbols(raw))
        check('original-display-path-read-abi',display_path_protocol,requires=('original-display-frame-irq-abi',))
    if first_meta and (first_meta.get('display_update_probe') or scene_preview):
        def display_update_protocol():
            import scanout_update_check
            return scanout_update_check.run()
        check('display-update-state-machine',display_update_protocol,requires=('original-display-path-read-abi',))
    if first_meta and first_meta.get('system_power_enabled'):
        def power_protocol():
            import power_check
            return power_check.run(snapshot)
        check('original-pmic-power-protocol',power_protocol,requires=('image-and-controller-integrity',))
    if first_meta and (first_meta.get('return_to_fastboot') or resident):
        def return_protocol():
            import boot_mode_check
            return boot_mode_check.run(snapshot)
        check('original-rtc-fastboot-flag',return_protocol,requires=('image-and-controller-integrity',))
    if first_meta and first_meta.get('recovery_guard_enabled'):
        def recovery_guard_protocol():
            import recovery_guard_check
            return recovery_guard_check.run(snapshot,bootloader)
        check('original-rtc-recovery-guard',recovery_guard_protocol,requires=('image-and-controller-integrity',))
    if first_meta and (first_meta.get('recovery_trial_probe')
                       or first_meta.get('native_graphics_enabled')):
        import recovery_watchdog_check
        check('original-watchdog-recovery-contract',lambda:recovery_watchdog_check.run(snapshot),
              requires=('original-rtc-recovery-guard',))
    if first_meta and (first_meta.get('gpu_dependency_probe') or scene_preview):
        def gpu_dependencies():
            import gpu_check
            return gpu_check.run(snapshot)['dependency_read_contract']
        check('original-gpu-dependency-read-contract',gpu_dependencies,requires=('image-and-controller-integrity',))
    if first_meta and (first_meta.get('gpu_dependency_probe') or scene_preview or first_meta.get('charger_read_probe')):
        def host_recovery():
            import host_recovery_check
            return host_recovery_check.run()
        check('owned-host-recovery-replay',host_recovery,requires=('image-and-controller-integrity',))
    if first_meta and (first_meta.get('gpu_identity_probe') or scene_preview):
        def gpu_power():
            import gpu_power_check
            return gpu_power_check.run(snapshot)
        check('original-gpu-power-sequence',gpu_power,requires=('original-gpu-dependency-read-contract',))
        def gpu_clock():
            import gpu_clock_check
            return gpu_clock_check.run(snapshot)
        check('original-gpu-clock-shutdown',gpu_clock,requires=('original-gpu-dependency-read-contract',))
    if first_meta and (first_meta.get('gpu_reset_probe') or scene_preview):
        def gpu_reset():
            import gpu_control_check
            return gpu_control_check.run(snapshot)
        check('original-gpu-reset-properties',gpu_reset,requires=('original-gpu-power-sequence','original-gpu-clock-shutdown'))
    if first_meta and (first_meta.get('gpu_irq_probe') or scene_preview):
        def gpu_polarity():
            import gpu_polarity_check
            return gpu_polarity_check.run(snapshot)
        check('original-gic-polarity',gpu_polarity,requires=('image-and-controller-integrity',))
        def gpu_irq():
            import gpu_irq_check
            return gpu_irq_check.run()
        check('qemu-gpu-spi-lease',gpu_irq,requires=('original-gpu-reset-properties','original-gic-polarity'))
    if first_meta and (first_meta.get('gpu_memory_probe') or scene_preview):
        def gpu_memory():
            import gpu_memory_check
            return gpu_memory_check.run(snapshot)
        check('original-gpu-memory-abi',gpu_memory,requires=('qemu-gpu-spi-lease',))
    if first_meta and (first_meta.get('gpu_dma_probe') or scene_preview):
        def gpu_dma():
            import gpu_dma_check
            return gpu_dma_check.run(snapshot)
        check('original-gpu-dma-abi',gpu_dma,requires=('original-gpu-memory-abi',))
        def gpu_submission():
            import gpu_submission_check
            return gpu_submission_check.run()
        check('gpu-submission-lifecycle',gpu_submission,requires=('original-gpu-dma-abi',))
    if first_meta and first_meta.get('gpu_clear_probe'):
        def gpu_clear():
            import gpu_clear_check
            return gpu_clear_check.run()
        check('pinned-gpu-clear-descriptors',gpu_clear,requires=('original-gpu-dma-abi',))
    if first_meta and first_meta.get('gpu_scanout_probe'):
        def gpu_scanout_protocol():
            import gpu_scanout_check
            return gpu_scanout_check.run()
        check('gpu-scanout-mapping-and-pixels',gpu_scanout_protocol,requires=('display-update-state-machine','pinned-gpu-clear-descriptors'))
    if first_meta and (first_meta.get('display_stream_probe') or scene_preview):
        def display_stream_protocol():
            import scanout_stream_check
            return scanout_stream_check.run()
        requires = ('gpu-submission-lifecycle', 'display-update-state-machine') if scene_preview else (
            'gpu-scanout-mapping-and-pixels',)
        check('display-stream-lifecycle',display_stream_protocol,requires=requires)
    if first_meta and first_meta.get('gpu_fault_probe'):
        def gpu_fault():
            import gpu_fault_check
            return gpu_fault_check.run(snapshot)
        check('original-gpu-fault-abi',gpu_fault,requires=('qemu-gpu-spi-lease','original-gpu-dma-abi'))
    if first_meta and first_meta.get('gpu_shader_probe'):
        def gpu_shader():
            import gpu_shader_check
            return gpu_shader_check.run()
        check('pinned-gpu-flat-fragment-abi',gpu_shader,requires=('original-gpu-dma-abi',))
    if first_meta and first_meta.get('gpu_effects_probe'):
        def gpu_effects():
            import gpu_effects_check
            return gpu_effects_check.run()
        check('pinned-gpu-compositor-effects-abi',gpu_effects,requires=('pinned-gpu-flat-fragment-abi',))
    if first_meta and first_meta.get('gpu_vertex_probe'):
        def gpu_vertex():
            import gpu_vertex_check
            return gpu_vertex_check.run()
        check('pinned-gpu-compositor-vertex-abi',gpu_vertex,requires=('pinned-gpu-flat-fragment-abi',))
    if first_meta and first_meta.get('gpu_raster_probe'):
        import gpu_raster_check
        import gpu_raster_probe_check
        check('pinned-gpu-quad-raster-abi',gpu_raster_check.run,requires=('pinned-gpu-flat-fragment-abi',))
        check('pinned-gpu-compositor-raster-probe-abi',gpu_raster_probe_check.run,requires=('pinned-gpu-quad-raster-abi',))
    if first_meta and first_meta.get('gpu_materials_probe'):
        def gpu_materials():
            import gpu_materials_check
            return gpu_materials_check.run()
        check('pinned-gpu-compositor-materials-abi',gpu_materials,requires=('pinned-gpu-flat-fragment-abi',))
    if first_meta and first_meta.get('gpu_sampled_probe'):
        def gpu_sampled():
            import gpu_sampled_check
            return gpu_sampled_check.run()
        check('pinned-gpu-sampled-fragment-abi',gpu_sampled,requires=('pinned-gpu-flat-fragment-abi',))
    if first_meta and (first_meta.get('gpu_job_irq_probe') or first_meta.get('gpu_shader_probe')):
        def gpu_job_irq():
            import gpu_job_irq_check
            return gpu_job_irq_check.run(snapshot)
        check('original-gpu-job-irq-abi',gpu_job_irq,requires=('qemu-gpu-spi-lease',
            'pinned-gpu-flat-fragment-abi' if first_meta.get('gpu_shader_probe') else 'pinned-gpu-clear-descriptors'))
    if first_meta and first_meta.get('normal_boot_probe'):
        def normal_scope():
            from normal_boot_trial import original_boot
            profile=core_preview.contract();original_boot(profile,snapshot)
            watchdog_return=(first_meta.get('recovery_trial_probe') is True
                and first_meta.get('runtime_trial_probe') is True
                and first_meta.get('recovery_guard_enabled') is True
                and first_meta.get('return_to_fastboot') is False)
            if first_meta.get('boot_path')!='boot' or not (first_meta.get('return_to_fastboot') is True or watchdog_return):
                raise ValueError('Normal boot must use its own container and qualified return path')
            return {'boot_partition_bytes':profile.boot_partition_bytes,'exact_original_boot_sha256':profile.stock_boot_sha256,
                    'write_target':'boot','userdata_write_allowed':False,'recovery_write_allowed':False,
                    'return_route':'watchdog-recovery' if watchdog_return else 'fastboot'}
        check('normal-boot-container-and-rollback',normal_scope,
              requires=('image-and-controller-integrity',)+
                  (('original-watchdog-recovery-contract',) if first_meta.get('recovery_trial_probe') else ()))
    if first_meta and first_meta.get('lab_usb_report'):
        def usb_wire():
            import usb_wire_check
            return usb_wire_check.run(first_meta.get('trace_record_capacity'))
        check('native-usb-wire-roundtrip',usb_wire,requires=('image-and-controller-integrity',))
        def usb_contract():
            import usb_check
            return usb_check.run(read(bootloader,2*1024**2),snapshot)
        check('original-usb-phy-and-boot-policy',usb_contract,requires=('image-and-controller-integrity',))
    check('original-resource-contracts',lambda:touch_check.inspect_snapshot(snapshot))
    def pwrap_protocol():
        import pwrap_check
        return pwrap_check.run(snapshot)
    check('original-pwrap-touch-protocol',pwrap_protocol,requires=('original-resource-contracts',))
    def i2c_protocol():
        import i2c_check
        return i2c_check.run(snapshot)
    check('original-i2c-short-transfers',i2c_protocol,requires=('original-resource-contracts',))
    def reset_protocol():
        import touch_reset_check
        return touch_reset_check.run(snapshot)
    check('original-touch-reset-protocol',reset_protocol,requires=('original-resource-contracts',))
    def msdc_protocol():
        import msdc_check
        return msdc_check.run(snapshot)
    check('original-msdc-read-only-registers',msdc_protocol,requires=('original-resource-contracts',))
    def msdc_command_protocol():
        import msdc_command_check
        return msdc_command_check.run(snapshot)
    check('original-msdc-read-only-commands',msdc_command_protocol,requires=('original-msdc-read-only-registers',))
    first=next((x for x in results if x['id']=='image-and-controller-integrity' and x['passed']),{})
    if first.get('detail',{}).get('storage_write_probe') or first.get('detail',{}).get('storage_volume_probe') or (first_meta and first_meta.get('kind')=='native-core-installation'):
        def msdc_write_protocol():
            import msdc_command_check
            return msdc_command_check.run(snapshot,include_writes=True)
        check('original-msdc-bounded-write-commands',msdc_write_protocol,requires=('original-msdc-read-only-commands',))
    check('cpu-handoff-el1-el2',lambda:core_check.run(image,snapshot/'runtime.dtb',validator=validator),requires=('image-and-controller-integrity','original-resource-contracts'))
    def firmware_check(inflate):
        import lk_dtb_check
        lk=read(bootloader,2*1024**2);data=read(image,32*1024**2)
        partition='boot' if first_meta and first_meta.get('boot_path')=='boot' else 'recovery'
        detail=(lk_dtb_check.decompress(lk,data,native_contract=core_preview.contract()) if inflate else lk_dtb_check.execute(lk,data,partition=partition))
        if (inflate and detail.get('passed') is not True) or (not inflate and detail.get('stopped_at')!='exact_tree_copy_reached'):
            raise ValueError('Original bootloader did not accept the exact image')
        return detail
    check('bootloader-dtb-window',lambda:firmware_check(False),requires=('image-and-controller-integrity',))
    check('bootloader-inflate',lambda:firmware_check(True),requires=('image-and-controller-integrity',))
    return {'schema':1,'kind':'ogen-native-image-check-batch','device':'mt6763-tablet',
            'device_mutations':False,'native_hardware_tested':False,'installation_ready':False,
            'all_checks_passed':all(item['passed'] for item in results),'checks':results}


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--image',type=Path,required=True);p.add_argument('--snapshot',type=Path,required=True)
    p.add_argument('--bootloader-image',type=Path,required=True)
    p.add_argument('--native-scene', action='store_true',
                   help='verify an OGEN compositor preview without device access')
    args=p.parse_args()
    validator = partial(core_preview.validate, offline_scene=True) if args.native_scene else None
    result=run(args.image,args.snapshot,args.bootloader_image,validator=validator)
    print(json.dumps(result,indent=2));raise SystemExit(0 if result['all_checks_passed'] else 2)
