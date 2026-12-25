"""Offline, explicit owned-volume images. Never accepted as ordinary previews.

The permanent variant has no provisioning code. Enrollment alone can initialize
the exact userdata control prefix. No physical device access exists here.
"""
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import core_preview
import port
from device_support.boot_image import parse_header
from device_support.discovery.bundle import read
from device_support.probe_image import decode_kernel,verify_probe_bytes
from device_support.probe_session import extract

KIND='native-core-installation'
PREFIX_BYTES=135168

def native_binding():
    """Bind the prepared build to reviewed source, without caches or secrets."""
    paths=[]
    for folder in ('crates','kernel','user','vendor/gen-cypher/rust/src','devices/mt6763-tablet/core-preview','devices/mt6763-tablet/port/src','devices/volume-contract','devices/lab-agent/src','devices/lab-protocol/src'):
        base=port.ROOT/folder
        paths.extend(base.rglob('*.rs'))
        paths.extend(base.rglob('Cargo.toml'))
        paths.extend(base.rglob('*.ld'))
        paths.extend(base.rglob('*.S'))
    paths.extend(port.ROOT/name for name in ('Cargo.toml','Cargo.lock','devices/mt6763-tablet/installation.json','devices/mt6763-tablet/firmware_rng.rs','devices/lab-protocol/Cargo.toml','devices/mt6763-tablet/port/Cargo.toml'))
    # All embedded shader programs, fixtures and provenance participate. A new
    # vertex/fragment cannot evade source binding through an outdated name list.
    paths.extend(p for p in (port.BOARD/'port/src/gpu/shaders').iterdir()
                 if p.suffix in ('.bin','.json','.bindings','.inputs','.outputs','.rgba','.mask'))
    paths.extend((port.ROOT/'kernel/src/drivers/shaders').glob('*.tgsi'))
    checksum=hashlib.sha256()
    for path in sorted(set(paths)):
        checksum.update(str(path.relative_to(port.ROOT)).encode()+b'\0'+hashlib.sha256(read(path,2*1024**2)).digest())
    return checksum.hexdigest()

def validate_prefix(path):
    path=Path(path).resolve();data=read(path,PREFIX_BYTES)
    if len(data)!=PREFIX_BYTES:raise ValueError('Exact factory prefix length required')
    d=data[:128]
    if (d[:16]!=b'OGENVOL1'+struct.pack('<4H',1,4096,512,1)
            or d[60:64]!=bytes(4) or hashlib.sha3_256(d[:96]).digest()!=d[96:128]
            or data[128:4096]!=bytes(4096-128)):
        raise ValueError('Ownership descriptor or anchor integrity failed')
    capacity,first,count,data_first,data_count=struct.unpack_from('<5Q',d,16)
    index=struct.unpack_from('<I',d,56)[0]
    if (capacity!=61071360 or first!=16515072 or count!=44523487 or index!=34
            or d[64:80].hex()!='1b8fdaa407fe3b4395cb84a5f23e477b'
            or not any(d[80:96]) or data_first!=first+8 or data_count!=((count-8)&~7)):
        raise ValueError('Ownership prefix differs from qualified T40 geometry')
    descriptor=path.parent/'ownership.bin'
    if descriptor.is_symlink() or read(descriptor,128)!=d:raise ValueError('Compiled ownership descriptor differs')
    reply=subprocess.run([str(port.CACHE/'release/ogen-volume-tool'),'verify-owned-prefix',str(path)],
                         check=True,capture_output=True,text=True)
    if json.loads(reply.stdout).get('owned_volume_prefix_verified')is not True:raise ValueError('Real Rust store decoder did not verify factory prefix')
    return {'path':path,'descriptor_path':descriptor,'sha256':hashlib.sha256(data).hexdigest(),
            'descriptor_sha256':hashlib.sha256(d).hexdigest(),
            'geometry':{'capacity':capacity,'partition_first':first,'partition_sectors':count,
                        'partition_index':index,'partition_guid':d[64:80].hex(),
                        'data_first':data_first,'data_sectors':data_count,'installation_id':d[80:96].hex()}}

def prepare(snapshot,output,prefix,calibration,*,enrollment,native_graphics=False,release_qualification=False):
    if Path(output).resolve().parent!=Path(prefix).resolve().parent:
        raise ValueError('Installation images and their immutable factory prefix must share an artifact directory')
    return core_preview.prepare(Path(snapshot),output,calibration_profile=calibration,
                                installation_prefix=prefix,enrollment=enrollment,native_graphics=native_graphics,
                                release_qualification=release_qualification)

def validate(device,image,*,launch_mode='permanent'):
    if launch_mode not in ('permanent','qualification','boot-fault','closure'):raise ValueError('Unknown launch policy')
    profile=core_preview.contract();image=Path(image).resolve()
    meta=json.loads(read(image.with_suffix('.json'),16384));enrollment=meta.get('installation_mode')=='enrollment'
    expected={'schema':1,'device':device.id,'kind':KIND,'persistent_installation':launch_mode=='permanent',
        'uses_shared_kernel':True,'system_volume_owned':True,'production_bsp':False,
        'input_available':True,'normal_boot_probe':False,'boot_path':'boot',
        'kernel_entry':core_preview.CORE,'load_address':profile.load_address,
        'auto_reset_seconds':660 if launch_mode=='qualification' else 90 if launch_mode in ('boot-fault','closure') else 45 if enrollment else None,'return_to_fastboot':enrollment,
        'installation_mode':'enrollment' if enrollment else 'standalone',
        'system_power_enabled':not enrollment,
        'system_status_enabled':not enrollment,'scanout_regions_enabled':True,
        'panel_power_enabled':not enrollment,
        'stock_template_sha256':profile.stock_boot_sha256,'board_dtb_sha256':profile.board_dtb_sha256,
        'firmware_command_line':profile.firmware_command_line}
    if any(meta.get(k)!=v for k,v in expected.items()):raise ValueError('Explicit installation contract differs')
    owned=validate_prefix(image.parent/'owned-prefix.img')
    if (meta.get('ownership_descriptor_sha256')!=owned['descriptor_sha256']
            or meta.get('enrollment_prefix_sha256')!=owned['sha256']
            or meta.get('ownership')!=owned['geometry']
            or meta.get('native_source_binding')!=native_binding()):
        raise ValueError('Ownership scope or compiled native sources changed')
    data=read(image,profile.boot_partition_bytes)
    if len(data)!=meta['bytes'] or hashlib.sha256(data).hexdigest()!=meta['sha256']:raise ValueError('Installation image changed')
    if verify_probe_bytes(data,profile,recovery=False)!=meta['native_payload_sha256']:raise ValueError('Installation executable changed')
    part=parse_header(data[:1660],len(data))['components']['kernel']
    raw,_=decode_kernel(data[part['offset']:part['offset']+part['bytes']],profile)
    from device_support import supervised_image
    if meta.get('release_qualification_capable',False) is True:
        elf=image.with_suffix('.elf')
        if hashlib.sha256(read(elf,32*1024**2)).hexdigest()!=meta.get('release_elf_sha256'):
            raise ValueError('Frozen release ELF differs')
        offset=supervised_image.elf_policy(elf,raw,profile.load_address)
        if (meta.get('release_policy_offset')!=offset or meta.get('release_policy_mode')!=launch_mode
                or raw[offset:offset+64]!=supervised_image.policy(launch_mode)
                or enrollment or meta.get('native_graphics_enabled')is not True):
            raise ValueError('Supervised release scope differs from its launch data')
    elif launch_mode!='permanent':
        raise ValueError('Qualification requires an immutable supervised release')
    core_preview.require_native_scene_mode(raw, False)
    core_preview.require_charger_read_mode(raw,False)
    core_preview.require_power_read_mode(raw,False)
    core_preview.require_runtime_trial_mode(raw,False)
    core_preview.require_recovery_trial_mode(raw,False)
    if meta.get('recovery_trial_probe',False) is not False:
        raise ValueError('Watchdog fault injection cannot enter an installed system')
    if meta.get("runtime_trial_probe",False) is not False:
        raise ValueError("A bounded runtime trial is not an installed system")
    core_preview.require_charge_trial_mode(raw,False)
    core_preview.require_system_graphics_mode(raw,meta.get("native_graphics_enabled",False))
    core_preview.require_resident_charge_mode(raw,meta.get("resident_charge_enabled",False))
    core_preview.require_recovery_guard_mode(raw,meta.get("recovery_guard_enabled",False))
    if meta.get("recovery_guard_enabled",False) != meta.get("native_graphics_enabled",False):
        raise ValueError("Native system compositor requires its independent recovery guard")
    if meta.get("resident_charge_enabled",False) != meta.get("native_graphics_enabled",False):
        raise ValueError("Native system compositor requires its resident charge service")
    if meta.get("native_graphics_enabled",False) and enrollment:
        raise ValueError("Enrollment cannot enable the system compositor")
    if meta.get('native_scene_preview', False) is not False:
        raise ValueError("Native scene preview cannot enter the installation workflow")
    core_preview.require_gpu_mode(raw,False)
    core_preview.require_gpu_identity_mode(raw,False)
    core_preview.require_gpu_reset_mode(raw,False)
    core_preview.require_gpu_irq_mode(raw,False)
    core_preview.require_gpu_memory_mode(raw,False)
    core_preview.require_gpu_dma_mode(raw,False)
    if meta.get('gpu_dma_probe',False)is not False:raise ValueError('GPU DMA trial cannot enter the permanent image')
    core_preview.require_gpu_clear_mode(raw,False)
    core_preview.require_gpu_job_irq_mode(raw,False)
    core_preview.require_gpu_fault_mode(raw,False)
    core_preview.require_gpu_shader_mode(raw,False)
    core_preview.require_scanout_observation(raw,False)
    core_preview.require_display_irq_mode(raw,False)
    core_preview.require_display_path_mode(raw,False)
    core_preview.require_display_update_mode(raw,False)
    core_preview.require_gpu_scanout_mode(raw,False)
    core_preview.require_display_stream_mode(raw,False)
    if (meta.get("display_stream_probe",False)is not False
            or meta.get('display_stream_version',0) != 0 or meta.get('display_stream_tables_bytes',0) != 0):
        raise ValueError("Public display stream trial cannot enter permanent image")
    if meta.get("gpu_scanout_probe",False)is not False or meta.get("gpu_scanout_tables_bytes",0)!=0:
        raise ValueError("GPU public scanout trial cannot enter permanent image")
    if meta.get("display_update_probe",False)is not False:raise ValueError("Display update trial cannot enter permanent image")
    if meta.get("display_path_probe",False)is not False:raise ValueError("Display path survey cannot enter permanent image")
    if meta.get('display_irq_probe',False)is not False:raise ValueError('Display IRQ trial cannot enter permanent image')
    if meta.get('gpu_raster_probe',False)is not False:raise ValueError('GPU raster trial cannot enter permanent image')
    if meta.get('gpu_vertex_probe',False)is not False:raise ValueError('GPU vertex trial cannot enter permanent image')
    if meta.get('gpu_materials_probe',False)is not False:raise ValueError('GPU materials trial cannot enter permanent image')
    if meta.get('gpu_effects_probe',False)is not False:raise ValueError('GPU effects trial cannot enter permanent image')
    if meta.get('gpu_sampled_probe',False)is not False:raise ValueError('GPU sampled trial cannot enter permanent image')
    if meta.get('gpu_shader_probe',False)is not False:raise ValueError('GPU shader trial cannot enter permanent image')
    core_preview.require_lab_usb_mode(raw,False)
    if meta.get('lab_usb_report',False)is not False:raise ValueError('Laboratory USB cannot enter the permanent image')
    if meta.get('gpu_fault_probe',False)is not False:raise ValueError('GPU MMU fault trial cannot enter the permanent image')
    if meta.get('gpu_job_irq_probe',False)is not False:raise ValueError('GPU JOB IRQ trial cannot enter the permanent image')
    if meta.get('gpu_clear_probe',False)is not False:raise ValueError('GPU pixel trial cannot enter the permanent image')
    if meta.get('gpu_memory_probe',False)is not False:raise ValueError('GPU memory trial cannot enter the permanent image')
    if meta.get('gpu_irq_probe',False)is not False:raise ValueError('GPU IRQ trial cannot enter the permanent image')
    if meta.get('gpu_reset_probe',False)is not False:raise ValueError('GPU reset trial cannot enter the permanent image')
    if meta.get('gpu_identity_probe',False)is not False:raise ValueError('GPU trial cannot enter the permanent image')
    if meta.get('gpu_dependency_probe',False) is not False:raise ValueError('Diagnostic GPU mode cannot enter a permanent installation')
    descriptor=read(owned['descriptor_path'],128)
    if raw.count(descriptor)!=(2 if enrollment else 1) or raw.count(read(owned['path'],PREFIX_BYTES))!=int(enrollment):
        raise ValueError('Compiled ownership descriptor or initializer payload differs')
    if enrollment:
        legacy=read(image.parent/'legacy-head.bin',512)
        digest=hashlib.sha3_256(legacy).digest()
        if (len(legacy)!=512 or meta.get('legacy_preimage_sha256')!=hashlib.sha256(legacy).hexdigest()
                or read(image.parent/'legacy-head.digest',32)!=digest or raw.count(digest)!=1):
            raise ValueError('Exact native legacy-preimage binding required')
    elif meta.get('legacy_preimage_sha256')is not None:raise ValueError('Permanent image cannot carry enrollment authority')
    import touch_check
    firmware=read(port.CACHE/'touch-firmware'/(touch_check.FIRMWARE_SHA256+'.bin'),65536)
    if meta.get('touch_firmware_sha256')!=touch_check.FIRMWARE_SHA256 or raw.count(firmware)!=1:
        raise ValueError('Exact board controller firmware required')
    if extract(raw)!=meta['diagnostic_session']:raise ValueError('Installation session differs')
    if raw.count(b'OGEN_NATIVE_PREFIX_ENROLLMENT_V1')!=int(enrollment) or raw.count(b'OGEN_NATIVE_OWNED_VOLUME_V1')!=int(not enrollment):
        raise ValueError('Native provisioning authority differs from declared variant')
    for enabled,disabled in ((b'OGEN_NATIVE_BOUNDED_LIFETIME_V1',b'OGEN_NATIVE_PERSISTENT_LIFETIME_V1'),):
        if raw.count(enabled)!=int(enrollment) or raw.count(disabled)!=int(not enrollment):raise ValueError('Native image lifetime differs')
    if (type(meta.get('system_power_enabled')) is not bool
            or raw.count(b'OGEN_NATIVE_SYSTEM_POWER_ENABLED_V1')!=int(not enrollment)
            or raw.count(b'OGEN_NATIVE_SYSTEM_POWER_DISABLED_V1')!=int(enrollment)):
        raise ValueError('Native power authority differs from the declared installation variant')
    core_preview.require_return_mode(raw,enrollment);core_preview.require_normal_mode(raw,enrollment)
    if (type(meta.get('system_status_enabled'))is not bool
            or raw.count(b'OGEN_NATIVE_STATUS_ENABLED_V1')!=int(not enrollment)
            or raw.count(b'OGEN_NATIVE_STATUS_DISABLED_V1')!=int(enrollment)):
        raise ValueError('Native status authority differs from the installation variant')
    if (type(meta.get('panel_power_enabled'))is not bool
            or raw.count(b'OGEN_NATIVE_BACKLIGHT_ENABLED_V1')!=int(not enrollment)
            or raw.count(b'OGEN_NATIVE_BACKLIGHT_DISABLED_V1')!=int(enrollment)):
        raise ValueError('Native panel power authority differs from the installation variant')
    core_preview.require_write_mode(raw,False);core_preview.require_volume_mode(raw,False)
    return profile,image,meta
