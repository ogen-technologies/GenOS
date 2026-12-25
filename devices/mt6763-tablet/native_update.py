"""BOOT-only updates of an already owned OGEN volume, never enrollment."""
import hashlib
import json
from datetime import datetime, timezone
from pathlib import Path
import native_install as install
from device_support.discovery.bundle import read
from device_support.fastboot import checked_reply
from device_support.operation import exclusive_usb


def prepare(serial,journal,calibration,output=None,*,graphics='cpu'):
    """Offline BOOT update of the existing ownership; never reenroll or flash."""
    if graphics not in ('cpu','native'):
        raise ValueError('Explicit CPU or native graphics backend required')
    import owned_probe
    from device_support import lab_repository as repository
    j,previous=owned_probe.current(serial,journal,preparation=True)
    previous_image=Path(previous['image'])
    prefix=previous_image.parent/'owned-prefix.img'
    factory=install.installation_image.validate_prefix(prefix)
    previous_meta=json.loads(read(previous_image.with_suffix('.json'),16384))
    if (previous_meta.get('ownership')!=factory['geometry']
            or previous_meta.get('ownership_descriptor_sha256')!=factory['descriptor_sha256']):
        raise ValueError('The current owned-volume descriptor differs from its factory artifact')
    base=install.port.ROOT/'state/devices/mt6763-tablet/updates'
    stamp=datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ')
    directory=Path(output).resolve() if output else base/stamp
    if not directory.is_relative_to(base.resolve()):
        raise ValueError('Prepared update artifacts belong in this device update directory')
    directory.mkdir(mode=0o700,parents=True,exist_ok=False)
    for source,name,maximum in ((prefix,'owned-prefix.img',install.installation_image.PREFIX_BYTES),
                                (factory['descriptor_path'],'ownership.bin',128)):
        data=read(Path(source),maximum)
        with (directory/name).open('xb') as stream:stream.write(data)
        (directory/name).chmod(0o400)
    image=directory/'ogen.img'
    snapshot,bootloader=Path(j.data['plan']['snapshot']),Path(j.data['plan']['bootloader'])
    install.installation_image.prepare(snapshot,image,directory/'owned-prefix.img',calibration,
                                      enrollment=False,native_graphics=graphics=='native',
                                      release_qualification=graphics=='native')
    checks=directory/'checks.json'
    install.installation_check.run(image,snapshot,bootloader,checks)
    return checked_plan(serial,journal,directory,graphics=graphics)


def checked_plan(serial,journal,directory,*,graphics='native'):
    """Finish offline preparation after rechecking a frozen, unlaunched image.

    A source change during checks invalidates their receipt, not the compiled
    bytes. Replaying all checks can preserve the image's nonce and USB lease.
    This creates no admission and performs no device operation.
    """
    import owned_probe
    from device_support import lab_repository as repository
    j,previous=owned_probe.current(serial,journal,preparation=True)
    directory=Path(directory).resolve()
    if graphics not in ('cpu','native') or not directory.is_relative_to((install.port.ROOT/'state/devices/mt6763-tablet/updates').resolve()):
        raise ValueError('Explicit board update directory and graphics required')
    image=directory/'ogen.img';checks=directory/'checks.json'
    install.installation_check.require_receipt(checks,image,Path(j.data['plan']['snapshot']),Path(j.data['plan']['bootloader']))
    previous_meta=json.loads(read(Path(previous['image']).with_suffix('.json'),16384))
    meta=install.installation_image.validate(install.load('mt6763-tablet'),image)[2]
    if (meta.get('input_calibration_unit_sha256')!=j.data['unit_selector_sha256']
            or meta.get('ownership')!=previous_meta.get('ownership')
            or meta.get('native_graphics_enabled') is not (graphics=='native')):
        raise ValueError('Prepared update changed the selected unit or volume ownership')
    plan={'schema':1,'kind':'ogen-native-boot-update-plan','device':'mt6763-tablet',
          'unit_selector_sha256':j.data['unit_selector_sha256'],
          'installation_journal':str(j.path),'previous':previous,
          'image':str(image),'checks':str(checks),'sha256':meta['sha256'],
          'graphics_backend':'mali-g71' if graphics=='native' else 'cpu',
          'system_volume_owned':True,'data_reset_allowed':False,
          'device_mutations':False,'required_admission':'permanent',
          'installation_admitted':False}
    path=directory/'plan.json';repository.save(install.port.ROOT,path,plan)
    return path


def candidate(serial,journal,image,checks,*,observed_running=False):
    import owned_probe
    j=install.InstallJournal.open(journal,serial);install.require_reservation(serial,j)
    held=j.data.get('phase')==owned_probe.HELD
    if j.data.get('phase') not in ('installation_observed','awaiting_permanent_ui_observation','awaiting_update_ui_observation',owned_probe.HELD):
        raise ValueError('An existing permanent OGEN installation is required; never reenroll for an update')
    if held:
        # Exact, acknowledged restoration already identifies the known image.
        # Do not boot it merely to return to Fastboot for the real update.
        owned_probe.current(serial,journal)
    if not held and j.data.get('phase')!='installation_observed' and observed_running is not True:
        raise ValueError('Observe the currently running OGEN UI before replacing its boot')
    if (j.data.get('data_conversion_may_have_started')is not True or j.data.get('boot_write_pending')is True
            or j.data.get('usb_boot_policy',{}).get('pending')is True):
        raise ValueError('The installation ownership or previous write is unresolved')
    plan=j.data['plan'];meta=install.installation_check.require(Path(checks),Path(image),Path(plan['snapshot']),Path(plan['bootloader']))
    if (meta.get('installation_mode')!='standalone' or meta.get('system_volume_owned')is not True
            or meta.get('input_calibration_unit_sha256')!=hashlib.sha256(serial.encode()).hexdigest()):
        raise ValueError('An exact selected-unit permanent image is required')
    previous=j.data.get('current_ogen_boot',plan['standalone'])
    old=Path(previous['image']);old_meta=json.loads(read(old.with_suffix('.json'),16384))
    profile=install.core_preview.contract()
    if (hashlib.sha256(read(old,profile.boot_partition_bytes)).hexdigest()!=previous['sha256']
            or old_meta.get('sha256')!=previous['sha256']
            or meta.get('ownership')!=old_meta.get('ownership')
            or meta.get('ownership_descriptor_sha256')!=old_meta.get('ownership_descriptor_sha256')):
        raise ValueError('The previous OGEN boot or owned-volume identity changed')
    if meta['sha256']==previous['sha256']:raise ValueError('This image is already installed')
    entry={'image':str(Path(image).resolve()),'checks':str(Path(checks).resolve()),'sha256':meta['sha256']}
    return j,entry,dict(previous)


@exclusive_usb(root=lambda:install.port.ROOT,purpose='installation')
def update(serial,journal,image,checks,*,observed_running=False):
    j,entry,previous=candidate(serial,journal,image,checks,observed_running=observed_running)
    install.lab_safety.require('mt6763-tablet',serial,'permanent',Path(entry['image']),
                               rollback=Path(previous['image']),root=install.port.ROOT)
    t=install.transport(serial);profile=install.core_preview.contract()
    if not t.present():raise RuntimeError('Reconnect this tablet in Fastboot before applying its prepared OGEN update')
    geometry=install.require_geometry(t,profile)
    j.event('update_boot_write_pending',boot_write_pending=True,pending_ogen_update=entry,
            previous_ogen_boot=previous,permanent_ui_observed=True,geometry_observation=geometry)
    try:
        reply=install.write_boot(t,profile,Path(entry['image']),entry['sha256'])
        history=list(j.data.get('ogen_updates',[]))
        history.append({'previous':previous,'candidate':entry,'ui_observed':False})
        j.event('update_boot_written',boot_write_pending=False,boot_reply=reply,current_ogen_boot=entry,
                ogen_updates=history[-16:])
        checked_reply(t.run(['reboot'],timeout=15))
        print('UNPLUG_USB_NOW — updated OGEN boot; existing encrypted volume retained',flush=True)
        install.await_native_departure(t,0)
        j.event('awaiting_update_ui_observation',bootloader_acknowledged=True,installation_complete=False)
        return j.path
    except BaseException:
        j.event('update_needs_resume',do_not_boot_legacy=True)
        raise


@exclusive_usb(root=lambda:install.port.ROOT,purpose='installation')
def restore_previous(serial,journal):
    j=install.InstallJournal.open(journal,serial);install.require_reservation(serial,j)
    if j.data.get('phase')not in ('update_needs_resume','awaiting_update_ui_observation','installation_observed','ogen_rollback_write_pending','ogen_rollback_written') or not j.data.get('previous_ogen_boot'):
        raise ValueError('No previous OGEN update boot is recorded')
    previous=j.data['previous_ogen_boot'];image=Path(previous['image']);profile=install.core_preview.contract()
    meta=json.loads(read(image.with_suffix('.json'),16384))
    if (hashlib.sha256(read(image,profile.boot_partition_bytes)).hexdigest()!=previous['sha256']
            or meta.get('sha256')!=previous['sha256'] or meta.get('installation_mode')!='standalone'
            or meta.get('system_volume_owned')is not True
            or meta.get('input_calibration_unit_sha256')!=hashlib.sha256(serial.encode()).hexdigest()):
        raise ValueError('Exact previous OGEN boot required; legacy boot is forbidden for update rollback')
    t=install.transport(serial)
    if not t.present():raise RuntimeError('Physical Fastboot is required for OGEN update rollback')
    install.require_geometry(t,profile)
    j.event('ogen_rollback_write_pending',boot_write_pending=True)
    reply=install.write_boot(t,profile,image,previous['sha256'])
    j.event('ogen_rollback_written',boot_write_pending=False,boot_reply=reply,current_ogen_boot=previous)
    checked_reply(t.run(['reboot'],timeout=15))
    print('UNPLUG_USB_NOW — previous OGEN boot restored; encrypted volume retained',flush=True)
    install.await_native_departure(t,0)
    j.event('awaiting_update_ui_observation',bootloader_acknowledged=True,installation_complete=False)
    return j.path
