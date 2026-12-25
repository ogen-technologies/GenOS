"""Registered native measurements, distinct from calibration and installation.

Untrusted hardware descriptions cannot register an executable or add options.
Each board owns its build, native read bounds, trace decoder and rollback.
"""
from pathlib import Path
from argparse import Namespace
from datetime import datetime,timezone
import hashlib
import json
import re
import subprocess
import sys

from .lab_adapters import ADAPTERS
from .lab_calibration import defaults
from .catalog import ROOT
from .discovery.bundle import read

PROBES = (
    {'id': 'storage-info', 'title': 'Lire les informations eMMC', 'domain': 'storage',
     'description': 'Géométrie et mode hérités, sans lecture de fichiers ni écriture flash'},
    {'id':'storage-layout','title':'Vérifier les partitions','domain':'storage',
     'description':'Lecture bornée et contrôle des deux tables GPT, sans modification'},
    {'id':'storage-write','title':'Tester deux secteurs jetables','domain':'storage',
     'description':'Fichier privé de 16 Kio, trois écritures bornées, contrôle après redémarrage et nettoyage'},
    {'id':'storage-volume','title':'Valider la persistance chiffrée','domain':'storage',
     'description':'Volume jetable protégé par deux gardes, vrai stockage OGEN et gen-cypher v7, vérification après redémarrage'},
    {'id':'boot-return','title':'Vérifier le retour en Fastboot','domain':'boot',
     'description':'OGEN pendant 45 secondes puis retour natif au chargeur ; reconnecter quand FASTBOOT apparaît'},
    {'id':'normal-boot','title':'Vérifier le démarrage normal','domain':'boot',
     'description':'Essai boot de 45 secondes avec retour Fastboot et restauration intégrale ; aucune écriture userdata'},
)

def catalog(device, *, has_profile=False, has_layout=False):
    adapter=ADAPTERS.get(device)
    return [dict(item,implemented=bool(adapter and adapter.probe_entry and item['id'] in adapter.probe_kinds),
                 requires_profile=bool(adapter and item['id'] in adapter.probe_requires_profile),
                 ready=bool(adapter and adapter.probe_entry and item['id'] in adapter.probe_kinds
                            and (has_profile or item['id'] not in adapter.probe_requires_profile)
                            and (has_layout or item['id'] not in ('storage-write','storage-volume')))) for item in PROBES]

def verified_card_info(native):
    observation=native.get('observation',{});info=observation.get('storage_card_info') or {}
    return bool(native.get('fresh_native_session') is True
                and native.get('diagnostic_image_readback_verified') is True
                and native.get('restoration_verified') is True
                and observation.get('shared_core_main_loop') is True
                and observation.get('preview_duration_completed') is True
                and observation.get('fault_stage') is None
                and info.get('complete') is True and info.get('configuration_restored') is True
                and info.get('payload_captured') is True and info.get('payload_fields_match') is True
                and info.get('flash_writes') is False and info.get('block_reads') is False
                and info.get('native_block_available') is False)

def verified_layout(native):
    layout=native.get('observation',{}).get('storage_layout') or {}
    return bool(verified_card_info(native) and layout.get('complete') is True
                and layout.get('reference_verified') is True
                and layout.get('block_reads') is True and layout.get('flash_writes') is False
                and layout.get('native_block_available') is False)

def verified_write(native):
    write=native.get('observation',{}).get('storage_write') or {}
    return bool(verified_layout(native) and write.get('complete') is True
                and write.get('scope_matches_fixture') is True and write.get('post_reset_verified') is True
                and write.get('fixture_removed') is True and write.get('native_block_available') is False
                and write.get('system_volume_owned') is False and write.get('power_loss_tested') is False)

def verified_volume(native):
    volume=native.get('observation',{}).get('storage_volume') or {}
    return bool(verified_layout(native) and volume.get('complete') is True
                and volume.get('scope_matches_fixture') is True and volume.get('post_reset_verified') is True
                and volume.get('fixture_removed') is True and volume.get('factory_block_available') is True
                and volume.get('native_block_available') is False and volume.get('system_volume_owned') is False
                and volume.get('power_loss_tested') is False and volume.get('crypto_suite')==0x0309)

def verified_boot_return(native):
    o=native.get('observation',{})
    return bool(native.get('fresh_native_session') is True and native.get('restoration_verified') is True
                and o.get('shared_core_main_loop') is True and o.get('preview_duration_completed') is True
                and o.get('fault_stage') is None and o.get('fastboot_return_prepared') is True
                and o.get('fastboot_return_observed') is True)

def verified_normal_boot(native):
    return bool(verified_boot_return(native) and native.get('observation',{}).get('normal_boot_path') is True)


VERIFIERS={'storage-info':verified_card_info,'storage-layout':verified_layout,'storage-write':verified_write,
           'storage-volume':verified_volume,'boot-return':verified_boot_return,'normal-boot':verified_normal_boot}
EVIDENCE_FIELDS={'storage-info':('storage_card_info',),'storage-layout':('storage_layout',),
                 'storage-write':('storage_write',),'storage-volume':('storage_volume',),
                 'boot-return':('fastboot_return_prepared','fastboot_return_observed','fastboot_return_error'),
                 'normal-boot':('normal_boot_path','fastboot_return_prepared','fastboot_return_observed')}


def collect_verified(reports,device,unit):
    """Keep successful, selected-unit measurements across distinct sessions.

    Reports must be newest first. This is an evidence ledger, never a merged
    native session or a source of executable commands/hardware permissions.
    """
    adapter=ADAPTERS.get(device);result={}
    if not adapter or not isinstance(unit,str) or not re.fullmatch('[a-f0-9]{64}',unit):return result
    for report in reports:
        if (not isinstance(report,dict) or report.get('schema')!=1 or report.get('kind')!='ogen-native-session-results'
            or report.get('device')!=device or report.get('unit_selector_sha256')!=unit
            or not isinstance(report.get('observation'),dict)
            or not isinstance(report.get('diagnostic_sha256'),str)
            or not re.fullmatch('[a-f0-9]{64}',report.get('diagnostic_sha256',''))):continue
        for kind,verify in VERIFIERS.items():
            if kind in result or kind not in adapter.probe_kinds:continue
            try:valid=verify(report)
            except (TypeError,ValueError,KeyError,AttributeError):valid=False
            if valid:result[kind]={'source':'verified-native-session','image_sha256':report['diagnostic_sha256'],
                'observation':{field:report['observation'].get(field) for field in EVIDENCE_FIELDS[kind]}}
        if len(result)==len(adapter.probe_kinds):break
    return result

def export_result(directory,native,probe):
    """Idempotent local finalization; never overwrite image metadata or use USB."""
    adapter=ADAPTERS.get(native.get('device'))
    if not adapter or probe not in adapter.probe_kinds or probe not in {p['id'] for p in PROBES}:
        raise ValueError('Native measurement export adapter unavailable')
    directory=Path(directory)
    def persist(path,data):
        if path.is_symlink():raise ValueError('Measurement output cannot be a symbolic link')
        if path.exists():
            if read(path,len(data)+1)!=data:raise ValueError('Existing measurement output differs from the captured result')
            return
        with path.open('xb') as output:
            path.chmod(0o600);output.write(data)
    observation=native.get('observation',{});info=observation.get('storage_card_info') or {}
    encoded=observation.get('storage_configuration_hex')
    passed=VERIFIERS[probe](native)
    if passed and encoded is None and probe not in ('boot-return','normal-boot'):raise ValueError('Complete native configuration capture required for export')
    if encoded is not None:
        if not isinstance(encoded,str) or len(encoded)!=1024:raise ValueError('Fixed-size card configuration required')
        data=bytes.fromhex(encoded)
        if len(data)!=512 or hashlib.sha256(data).hexdigest()!=info.get('payload_sha256'):
            raise ValueError('Native card configuration differs from its verified digest')
        persist(directory/'storage-ext-csd.bin',data)
    report={'schema':1,'kind':'ogen-native-probe','probe':probe,'device':native['device'],'passed':passed,
            'diagnostic_sha256':native['diagnostic_sha256'],'fresh_native_session':native['fresh_native_session'],
            'diagnostic_image_readback_verified':native['diagnostic_image_readback_verified'],
            'restoration_verified':native['restoration_verified'],'storage_card_info':info,
            'production_installation_authorized':False}
    if probe in ('storage-layout','storage-write','storage-volume'):report['storage_layout']=observation.get('storage_layout')
    if probe=='storage-write':report['storage_write']=observation.get('storage_write')
    if probe=='storage-volume':report['storage_volume']=observation.get('storage_volume')
    if probe in ('boot-return','normal-boot'):report['boot_return']={key:observation.get(key) for key in ('fastboot_return_prepared','fastboot_return_observed','fastboot_return_error')}
    if probe=='normal-boot':report['normal_boot_path']=observation.get('normal_boot_path')
    path=directory/(probe+'-result.json')
    persist(path,(json.dumps(report,indent=2)+'\n').encode())
    print(('PROBE_VERIFIED ' if passed else 'PROBE_INCOMPLETE ')+str(path),flush=True)
    return passed

def replay_arguments(parser):
    from .lab_results import arguments
    arguments(parser)
    parser.add_argument('--kind',required=True,choices=[p['id'] for p in PROBES])

def replay(args):
    """Rebuild probe artifacts from the journal, without re-running hardware."""
    from .lab_results import run as normalize
    adapter=ADAPTERS.get(args.device)
    if not adapter or args.kind not in adapter.probe_kinds:raise ValueError('Native measurement replay unavailable')
    directory=args.output or ROOT/'state/device-lab'/datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ')
    native=normalize(Namespace(device=args.device,journal=args.journal,output=directory))
    return export_result(directory,native,args.kind)

def arguments(parser):
    parser.add_argument('--device',required=True)
    parser.add_argument('--serial',required=True)
    parser.add_argument('--kind',required=True,choices=[p['id'] for p in PROBES])
    parser.add_argument('--snapshot',type=Path)
    parser.add_argument('--bootloader-image',type=Path)
    parser.add_argument('--calibration-profile',type=Path)
    from .lab_trial import return_timeout
    parser.add_argument('--return-timeout',type=return_timeout,default=900)

def run(args):
    adapter=ADAPTERS.get(args.device)
    if adapter is None or not adapter.probe_entry or args.kind not in adapter.probe_kinds:
        raise ValueError('Native measurement adapter unavailable; no device operation performed')
    if args.kind in adapter.probe_requires_profile and not args.calibration_profile:
        raise ValueError('Measured hardware-bound touch profile required by this board measurement')
    snapshot,bootloader=defaults(args)
    command=[sys.executable,str(adapter.probe_entry),'--serial',args.serial,'--snapshot',str(snapshot),
             '--bootloader-image',str(bootloader),'--return-timeout',str(args.return_timeout),'--probe',args.kind]
    if args.calibration_profile:command+=['--calibration-profile',str(args.calibration_profile.resolve())]
    subprocess.run(command,check=True)
