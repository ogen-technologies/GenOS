"""Exact offline acceptance for owned-volume images, separate from previews."""
from argparse import Namespace
import json
from pathlib import Path
import installation_image
import core_preview
import lab_check
import port
from device_support import lab_checks
from device_support.catalog import load
from device_support.discovery.bundle import read
from device_support.lab_adapters import ADAPTERS
from normal_boot_trial import original_boot
from storage_fixture import save

def arguments(image,snapshot,bootloader):
    return Namespace(device='mt6763-tablet',image=Path(image),snapshot=Path(snapshot),bootloader_image=Path(bootloader))

def expected(meta):
    adapter=ADAPTERS['mt6763-tablet']
    return (adapter.offline_checks|adapter.write_offline_checks
            |(adapter.return_offline_checks if meta['installation_mode']=='enrollment' else frozenset({'original-pmic-power-protocol'}))
            |frozenset({'owned-volume-installation-policy','original-status-overlay-protocol'})
            |(frozenset({'host-owned-update-recovery','owned-store-power-loss-model'})
              if meta['installation_mode']=='standalone' else frozenset())
            |(adapter.native_scene_offline_checks-frozenset({'public-ogen-scene-campaign'})
              if meta.get('native_graphics_enabled') is True else frozenset())
            |(adapter.charger_read_offline_checks | adapter.charge_trial_offline_checks
              | frozenset({'original-rtc-fastboot-flag','original-rtc-recovery-guard',
                           'original-watchdog-recovery-contract','bounded-charge-only-lifecycle'})
              if meta.get('resident_charge_enabled') is True else frozenset())
            |(frozenset({'immutable-release-supervision','bounded-release-episode'})
              |adapter.usb_report_offline_checks
              if meta.get('release_qualification_capable') is True else frozenset()))

def run(image,snapshot,bootloader,output,*,launch_mode='permanent'):
    args=arguments(image,snapshot,bootloader)
    before=lab_checks.bindings(args)
    owned_before=owned_inputs(args.image)
    validator=lambda device,path:installation_image.validate(device,path,launch_mode=launch_mode)
    profile,_,meta=validator(load(args.device),args.image)
    result=lab_check.run(args.image,args.snapshot,args.bootloader_image,validator=validator)
    original_boot(profile,args.snapshot)
    result['checks'].append({'id':'owned-volume-installation-policy','passed':True,'status':'passed',
        'detail':{'boot_write_target':'boot','native_factory_prefix_sectors':264 if meta['installation_mode']=='enrollment' else 0,
                  'fastboot_userdata_write_allowed':False,'gpt_write_allowed':False,
                  'recovery_write_allowed':False,'native_source_binding':meta['native_source_binding']}})
    if meta['installation_mode']=='standalone':
        import host_update_check
        from device_support import storage_model_check
        result['checks'].append({'id':'host-owned-update-recovery','passed':True,
                                'status':'passed','detail':host_update_check.run()})
        result['checks'].append({'id':'owned-store-power-loss-model','passed':True,
                                'status':'passed','detail':storage_model_check.run(port.ROOT)})
    if meta.get('release_qualification_capable') is True:
        import release_trial
        import runtime_trial_check
        import usb_check
        import usb_wire_check
        additions=(('immutable-release-supervision',lambda:release_trial.checked_policy(args.image,launch_mode)),
                   ('bounded-release-episode',runtime_trial_check.run),
                   ('original-usb-phy-and-boot-policy',lambda:usb_check.run(read(args.bootloader_image,2*1024**2),args.snapshot)),
                   ('native-usb-wire-roundtrip',lambda:usb_wire_check.run(meta['trace_record_capacity'])))
        for name,check in additions:
            result['checks'].append({'id':name,'passed':True,'status':'passed','detail':check()})
    result.update(kind='ogen-installation-image-check-batch',checked_binding=before,
                  owned_inputs=owned_before,
                  native_source_binding=meta['native_source_binding'],
                  input_stability_verified=(before==lab_checks.bindings(args)
                                            and owned_before==owned_inputs(args.image)))
    result['all_checks_passed']=(result['all_checks_passed'] is True and result['input_stability_verified']
        and {v['id'] for v in result['checks']}==expected(meta) and len(result['checks'])==len(expected(meta)))
    save(Path(output),result)
    if not result['all_checks_passed']:raise ValueError('Owned-volume image acceptance failed: '+str(output))
    return result

def owned_inputs(image):
    """Factory artifacts are checked too, even when the image embeds them."""
    result={name:lab_checks.digest_file(Path(image).parent/name,maximum)
            for name,maximum in (('owned-prefix.img',installation_image.PREFIX_BYTES),
                                 ('ownership.bin',128))}
    meta=json.loads(read(Path(image).with_suffix('.json'),16384))
    if meta.get('release_qualification_capable')is True:
        result['release.elf']=lab_checks.digest_file(Path(image).with_suffix('.elf'),32*1024**2)
        if meta.get('release_policy_mode')!='permanent':
            result['permanent.img']=lab_checks.digest_file(Path(image).parent/'ogen.img',32*1024**2)
            result['permanent.meta']=lab_checks.digest_file(Path(image).parent/'ogen.json',16384)
    return result


def require_receipt(path,image,snapshot,bootloader):
    """Read-only replay for admission; never starts a compiler or helper.

    The full image/ownership decoder runs when the check batch is produced.
    Exact bytes, native source, check code, environment and the factory inputs
    must still match that batch. This function is not an admission itself.
    """
    args=arguments(image,snapshot,bootloader);r=json.loads(read(path,1024**2))
    meta=json.loads(read(args.image.with_suffix('.json'),16384))
    if not isinstance(r,dict) or not isinstance(meta,dict):
        raise ValueError('Installation check and metadata objects required')
    checks=r.get('checks',[])
    if (r.get('schema')!=1 or r.get('kind')!='ogen-installation-image-check-batch'
            or r.get('device')!=args.device or r.get('all_checks_passed') is not True
            or r.get('input_stability_verified') is not True or r.get('device_mutations') is not False
            or r.get('checked_binding')!=lab_checks.bindings(args)
            or r.get('owned_inputs')!=owned_inputs(args.image)
            or r.get('native_source_binding')!=installation_image.native_binding()
            or r.get('native_source_binding')!=meta['native_source_binding']
            or not isinstance(checks,list) or any(not isinstance(v,dict) for v in checks)
            or len(checks)!=len(expected(meta)) or {v.get('id')for v in checks}!=expected(meta)
            or any(v.get('passed')is not True for v in checks)):
        raise ValueError('Fresh exact installation checks required')
    return meta


def require(path,image,snapshot,bootloader):
    args=arguments(image,snapshot,bootloader)
    _,_,meta=installation_image.validate(load(args.device),args.image)
    if require_receipt(path,image,snapshot,bootloader)!=meta:
        raise ValueError('Installation metadata changed during validation')
    core_preview.require_handoff_check(meta,snapshot)
    return meta
