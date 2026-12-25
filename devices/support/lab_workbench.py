"""Loopback-only Device Lab workbench. Typed actions, one job, durable logs.

Closing the browser/server cannot terminate a native restoration subprocess.
No shell, arbitrary command, MMIO/partition edit or caller-selected file API.
"""
from dataclasses import dataclass
from datetime import datetime,timezone
from functools import lru_cache
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
import hashlib
import json
from pathlib import Path
import secrets
import subprocess
import sys
import threading

from .catalog import ROOT,identifier
from .discovery.bundle import read
from .lab import host_tools,select
from .lab_adapters import ADAPTERS
from .lab_calibration import catalog,fit
from . import lab_probe, lab_safety
from . import lab_campaign, lab_images, lab_repository, lab_jobs, lab_workflow

ASSETS=ROOT/'tools/device-lab/ui'
RESULT_LIMITS={'report.json':8*1024**2,'native-results.json':1024**2,'touch-profile.json':65536}

def usb_visible(serial,root=Path('/sys/bus/usb/devices')):
    """Passive selected-unit presence only; never start ADB or expose a serial."""
    if not serial or not root.is_dir():return None
    try:paths=sorted(root.iterdir())[:256]
    except OSError:return None
    for path in paths:
        try:
            with (path/'serial').open() as source:value=source.read(257).strip()
            if len(value)<=256 and value==serial:return True
        except OSError:continue
    return False

@dataclass
class Settings:
    device: str | None = None
    serial: str | None = None
    snapshot: Path | None = None
    bootloader_image: Path | None = None

def latest(name,device=None,*,unit=None,with_path=False):
    if name not in RESULT_LIMITS:raise ValueError('Unknown laboratory result type')
    root=ROOT/'state/device-lab'
    if not root.is_dir():return None
    for folder in sorted(root.iterdir(),reverse=True)[:80]:
        if folder.is_symlink() or not folder.is_dir():continue
        for path in (folder/name,folder/'results'/name):
            if not path.is_file() or path.is_symlink() or not path.resolve().is_relative_to(root.resolve()):continue
            try:
                value=json.loads(read(path,RESULT_LIMITS[name]))
                kinds={'report.json':'ogen-device-lab','native-results.json':'ogen-native-session-results',
                       'touch-profile.json':'ogen-touch-calibration'}
                if not isinstance(value,dict) or value.get('kind')!=kinds.get(name):continue
                found=value.get('device')
                if isinstance(found,dict):found=found.get('id')
                if device and found!=device:continue
                if unit:
                    binding=value.get('hardware_binding',{})
                    selected=binding.get('unit_selector_sha256') if name=='touch-profile.json' and isinstance(binding,dict) else value.get('unit_selector_sha256')
                    if selected!=unit:continue
                return (path,value) if with_path else value
            except (ValueError,OSError):continue
    return None


@lru_cache(maxsize=128)
def _native_report(path,mtime,size):
    # The cache key follows atomic report replacement; no raw inventory or
    # device I/O is repeated by the polling UI.
    return json.loads(read(Path(path),RESULT_LIMITS['native-results.json']))


def verified_evidence(device,unit):
    root=ROOT/'state/device-lab'
    if not root.is_dir():return {}
    def reports():
        for folder in sorted(root.iterdir(),reverse=True)[:80]:
            if folder.is_symlink() or not folder.is_dir():continue
            for path in (folder/'native-results.json',folder/'results/native-results.json'):
                try:
                    if path.is_symlink() or not path.is_file() or not path.resolve().is_relative_to(root.resolve()):continue
                    info=path.stat()
                    if info.st_size>RESULT_LIMITS['native-results.json']:continue
                    yield _native_report(str(path),info.st_mtime_ns,info.st_size)
                except (OSError,ValueError):continue
    return lab_probe.collect_verified(reports(),device,unit)

class Workbench:
    def __init__(self,settings):
        if settings.device:identifier(settings.device)
        self.settings=settings;self.token=secrets.token_hex(32)
        self.lock=threading.Lock();self.process=None;self.job=None
        self.durable_job=(lab_jobs.latest(ROOT,lab_repository.unit_selector(settings.serial))
                          if settings.serial else None)

    def command(self,action):
        device=self.settings.device
        if action in ('campaign-create','campaign-refresh','campaign-prepare',
                      'campaign-collect','campaign-reconcile'):
            if not device or not self.settings.serial:
                raise ValueError('Une carte et une unité explicites sont requises pour un dossier.')
            unit=lab_repository.unit_selector(self.settings.serial)
            report=lab_campaign.latest_report(device,unit,root=ROOT)
            command=[sys.executable,str(ROOT/'tools/device-lab/main.py'),'campaign']
            if action=='campaign-create':
                if report:raise ValueError('Un dossier existe déjà pour cette unité.')
                command+=['create','--device',device,'--unit',unit]
            else:
                if not report:raise ValueError('Créer le dossier de cette unité en premier.')
                if action in ('campaign-refresh','campaign-reconcile'):
                    command += [action.removeprefix('campaign-')]
                else:
                    command += ['run','--step',action.removeprefix('campaign-')]
                    if action=='campaign-collect':command+=['--serial',self.settings.serial]
                command+=['--campaign',str(ROOT/report['campaign_path']),'--summary']
            return command,self.settings.serial
        verify=isinstance(action,str) and action.startswith('verify-')
        probe=isinstance(action,str) and action.startswith('probe-')
        prefix='probe-' if probe else 'verify-' if verify else 'calibrate-'
        kind=action.removeprefix(prefix) if isinstance(action,str) and action.startswith(prefix) else None
        adapter=ADAPTERS.get(device)
        if probe:
            if not adapter or not adapter.probe_entry or kind not in adapter.probe_kinds:
                raise ValueError('Native measurement adapter unavailable for the selected profile')
        elif action!='inventory' and kind not in {t['id'] for t in catalog(device)}:
            raise ValueError('Unknown laboratory action')
        elif kind is not None and (device not in ADAPTERS or not ADAPTERS[device].calibration_entry
                                 or kind not in ADAPTERS[device].calibration_kinds):
            raise ValueError('Native calibration adapter unavailable for the selected profile')
        flow = 'probe' if probe else 'calibration'
        if action != 'inventory' and (not adapter or adapter.safety_evaluator is None
                                      or flow not in adapter.qualification_flows):
            raise lab_safety.AdmissionError('Qualification de sécurité manquante : aucun nouvel essai physique autorisé. Inventaire et préparation hors ligne restent disponibles.')
        host_tools()
        _adapter,serial=select(self.settings.serial)
        profile=None
        if verify or (probe and kind in adapter.probe_requires_profile):
            item=latest('touch-profile.json',device,unit=hashlib.sha256(serial.encode()).hexdigest(),with_path=True)
            if not item or (verify and kind!='touch'):raise ValueError('Profil tactile mesuré requis pour cet essai sans mire')
            profile,value=item
            if fit(value['anchors'],value['width'],value['height'])!=value.get('transform'):
                raise ValueError('Profil tactile incohérent')
        command=[sys.executable,str(ROOT/'tools/device-lab/main.py')]
        if action=='inventory':
            command+=['inspect','--serial',serial]
            if device:command+=['--device',device]
        else:
            command+=['probe' if probe else 'calibrate','--device',device,'--serial',serial,'--kind',kind]
            if profile:command+=['--calibration-profile',str(profile)]
            for flag,path in (('--snapshot',self.settings.snapshot),('--bootloader-image',self.settings.bootloader_image)):
                if path:command += [flag,str(path)]
        return command,serial

    def start(self,action):
        with self.lock:
            if self.process is not None and self.process.poll() is None:
                raise RuntimeError('Un essai est déjà actif ; sa collecte et sa restauration doivent se terminer.')
            command,serial=self.command(action)
            self.settings.serial=serial
            self.durable_job=lab_jobs.latest(ROOT,lab_repository.unit_selector(serial))
            if self.durable_job:
                previous=lab_jobs.projection(ROOT,self.durable_job)
                if previous['running'] or (previous['phase']=='needs-reconciliation'
                        and action not in ('campaign-refresh','campaign-reconcile','inventory')):
                    raise RuntimeError('Le journal précédent doit être réconcilié avant une nouvelle opération.')
            folder=ROOT/'state/device-lab/workbench'/datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%S.%fZ')
            folder.mkdir(mode=0o700,parents=True,exist_ok=False)
            log=folder/'job.log'
            manifest=lab_jobs.prepare(ROOT,folder,action,command,serial)
            with log.open('xb') as output:
                log.chmod(0o600)
                process=subprocess.Popen([sys.executable,str(ROOT/'tools/device-lab/job.py'),str(manifest)],
                                         cwd=ROOT,stdout=output,stderr=subprocess.STDOUT,
                                         start_new_session=True)
            self.durable_job=manifest
            self.process=process
            self.job={'action':action,'started_at':datetime.now(timezone.utc).isoformat(),
                      'log':log,'serial':serial,'process':process}

    def state(self):
        with self.lock:
            job=None
            if self.settings.serial:
                self.durable_job=lab_jobs.latest(ROOT,lab_repository.unit_selector(self.settings.serial))
            if self.durable_job:
                job=lab_jobs.projection(ROOT,self.durable_job)
            if self.job and self.durable_job==self.job['log'].parent/'job.json':
                item=self.job;process=item['process'];code=process.poll()
                # Never include raw captures or a selected device identifier.
                with item['log'].open('rb') as source:
                    source.seek(0,2);size=source.tell();source.seek(max(0,size-65536))
                    lines=source.read(65536).decode('utf-8','replace').replace(item['serial'],'[appareil]')
                job={**(job or {}),'action':item['action'],'started_at':item['started_at'],'running':code is None,
                     'returncode':code,'lines':lines.splitlines()[-120:]}
            settings=self.settings
        inventory=latest('report.json',settings.device)
        unit=hashlib.sha256(settings.serial.encode()).hexdigest() if settings.serial else None
        native=latest('native-results.json',settings.device,unit=unit) if unit else None
        evidence=verified_evidence(settings.device,unit)
        profile=latest('touch-profile.json',settings.device,unit=unit) if unit else None
        if profile:
            try:
                if (profile.get('kind')!='ogen-touch-calibration'
                    or fit(profile['anchors'],profile['width'],profile['height'])!=profile['transform']):profile=None
                elif settings.serial and profile['hardware_binding'].get('unit_selector_sha256')!=hashlib.sha256(settings.serial.encode()).hexdigest():profile=None
            except (ValueError,KeyError,TypeError):profile=None
        pending=[]
        if settings.device:
            root=ROOT/'state/devices'/settings.device/'trials'
            for path in sorted(root.glob('*/session.json'),reverse=True)[:100]:
                try:
                    data=json.loads(read(path,512*1024))
                    if data.get('restore_pending') is True:
                        events=data.get('events',[])
                        requested=next((e.get('at') for e in reversed(events[-256:])
                            if isinstance(e,dict) and e.get('phase') in ('recovery_requested','normal_boot_requested')),None) if isinstance(events,list) else None
                        pending.append({'phase':data.get('phase'),'at':path.parent.name,'requested_at':requested})
                except (OSError,ValueError):continue
        observation=native.get('observation',{}) if native else {}
        findings=native.get('findings',[]) if native else []
        if 'storage-volume' in evidence:
            findings=[{'code':'storage-volume-ownership-required','peripheral':'emmc','automatic_action':False,
                       'next':'Provision a dedicated persistent OS volume; the native driver/encrypted store were qualified in a prior selected-unit session'}
                      if f.get('code') in ('storage-block-driver-required','storage-volume-driver-required') else f for f in findings]
        safety=lab_safety.report(settings.device,settings.serial,root=ROOT) if settings.device else None
        adapter=ADAPTERS.get(settings.device)
        campaign=None;images=[];workflows=[];dossier_error=None
        if settings.device and unit:
            try:
                campaign=lab_campaign.projection(lab_campaign.latest_report(settings.device,unit,root=ROOT))
                images=lab_images.listing(ROOT,settings.device,unit)
                workflows=lab_workflow.listing(root=ROOT,unit=unit)
            except (ValueError,OSError,KeyError,TypeError) as error:
                dossier_error=str(error)[:256].replace(settings.serial,'[appareil]')
        return {'device':settings.device,'tools':catalog(settings.device),'job':job,
                'workflows':workflows,
                'campaign':campaign,'image_library':{'count':len(images),'entries':images[:24]},
                'dossier_error':dossier_error,'dossier_available':bool(settings.device and unit),
                'safety':safety,
                'safety_adapter_available':bool(adapter and adapter.safety_evaluator is not None),
                'native_actions_available':bool(adapter and adapter.safety_evaluator is not None
                    and {'probe','calibration'} <= adapter.qualification_flows),
                'probes':lab_probe.catalog(settings.device,has_profile=profile is not None,
                    has_layout='storage-layout' in evidence),
                'evidence':evidence,
                'pending_restorations':pending,
                'usb_visible':usb_visible(settings.serial),
                'inventory':{'domains':inventory.get('coverage',[]),'name':inventory['device']['name'],
                             'fingerprint':inventory.get('hardware_description_sha256'),
                             'storage_usage':inventory.get('observations',{}).get('storage_usage'),
                             'graphics':inventory.get('observations',{}).get('graphics'),
                             'milestones':inventory.get('milestones',[])} if inventory else None,
                'native':{'fresh':native.get('fresh_native_session'),'restored':native.get('restoration_verified'),
                          'findings':findings,'calibration':observation.get('touch_calibration'),
                          'storage_card_info':observation.get('storage_card_info'),
                          'storage_layout':observation.get('storage_layout'),
                          'storage_write':observation.get('storage_write'),
                          'storage_volume':observation.get('storage_volume'),
                          'fastboot_return_prepared':observation.get('fastboot_return_prepared'),
                          'fastboot_return_observed':observation.get('fastboot_return_observed'),
                          'normal_boot_path':observation.get('normal_boot_path'),
                          'input_available':observation.get('input_available',False)} if native else None,
                'profile':profile}

def handler(workbench):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self,*_args):pass
        def reply(self,status,data,kind='application/json; charset=utf-8'):
            if not isinstance(data,bytes):data=json.dumps(data,ensure_ascii=False).encode()
            self.send_response(status);self.send_header('Content-Type',kind)
            self.send_header('Content-Length',str(len(data)));self.send_header('Cache-Control','no-store')
            self.send_header('X-Content-Type-Options','nosniff');self.send_header('Referrer-Policy','no-referrer')
            self.send_header('Content-Security-Policy',"default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; frame-ancestors 'none'; form-action 'self'")
            self.end_headers();self.wfile.write(data)
        def origin_ok(self):
            port=self.server.server_address[1]
            hosts={f'127.0.0.1:{port}',f'localhost:{port}'}
            navigation=(self.command=='GET' and self.path=='/'
                        and self.headers.get('Sec-Fetch-Mode')=='navigate'
                        and self.headers.get('Sec-Fetch-Dest')=='document')
            return (self.headers.get('Host') in hosts
                    and (self.headers.get('Sec-Fetch-Site')!='cross-site' or navigation)
                    and self.headers.get('Origin') in (None,*('http://'+h for h in hosts)))
        def authenticated(self):
            token=self.headers.get('X-OGEN-Lab','')
            return self.origin_ok() and len(token)==64 and token.isascii() and secrets.compare_digest(token,workbench.token)
        def do_GET(self):
            if not self.origin_ok():self.reply(403,{'error':'Local origin required'});return
            if self.path=='/workflow.mjs':
                self.reply(200,(ASSETS/'workflow.mjs').read_bytes(),'text/javascript; charset=utf-8');return
            if self.path in ('/','/app.js','/session.mjs','/dossier.mjs','/style.css'):
                name={'/':'index.html','/app.js':'app.js','/session.mjs':'session.mjs','/dossier.mjs':'dossier.mjs','/style.css':'style.css'}[self.path]
                kind={'index.html':'text/html','app.js':'text/javascript','session.mjs':'text/javascript','dossier.mjs':'text/javascript','style.css':'text/css'}[name]
                self.reply(200,(ASSETS/name).read_bytes(),kind+'; charset=utf-8');return
            if self.path=='/api/session':self.reply(200,{'token':workbench.token});return
            if not self.authenticated():self.reply(403,{'error':'Session token required'});return
            if self.path=='/api/state':self.reply(200,workbench.state())
            else:self.reply(404,{'error':'Unknown resource'})
        def do_POST(self):
            if not self.authenticated():self.reply(403,{'error':'Local session required'});return
            if self.path!='/api/jobs':self.reply(404,{'error':'Unknown action'});return
            try:
                size=int(self.headers.get('Content-Length','0'))
                if not 1<=size<=2048 or self.headers.get('Content-Type')!='application/json':raise ValueError('Invalid request')
                value=json.loads(self.rfile.read(size))
                if not isinstance(value,dict) or set(value)!={'action'}:raise ValueError('Typed action required')
                workbench.start(value['action']);self.reply(202,{'started':True})
            except RuntimeError as error:self.reply(409,{'error':str(error)})
            except (ValueError,OSError,KeyError,TypeError) as error:
                message=str(error)
                if workbench.settings.serial:message=message.replace(workbench.settings.serial,'[appareil]')
                self.reply(400,{'error':message})
    return Handler

def arguments(parser):
    parser.add_argument('--device');parser.add_argument('--serial')
    parser.add_argument('--snapshot',type=Path);parser.add_argument('--bootloader-image',type=Path)
    parser.add_argument('--port',type=int,default=8766)

def run(args):
    if not 1024<=args.port<=65535:raise ValueError('Port must be 1024..65535')
    workbench=Workbench(Settings(args.device,args.serial,args.snapshot,args.bootloader_image))
    server=ThreadingHTTPServer(('127.0.0.1',args.port),handler(workbench))
    server.daemon_threads=True
    print(f'OGEN Device Lab · http://127.0.0.1:{args.port}',flush=True)
    try:server.serve_forever(poll_interval=0.3)
    except KeyboardInterrupt:pass
    finally:server.server_close()
