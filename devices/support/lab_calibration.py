"""Typed calibration catalog and independently checked, hardware-bound profiles.

No executable commands, MMIO addresses, capabilities or voltages in a profile.
Unsupported hardware remains unavailable; an inventory cannot calibrate it.
"""
import hashlib
import json
import re
import struct
from pathlib import Path

from .catalog import ROOT,identifier
from .discovery.bundle import read
from .lab_adapters import ADAPTERS

TOOLS=(
    ('boot','Démarrage et récupération','Chargement, retour au chargeur et restauration','boot','bounded-boot-preview',('boot.native-entry','boot.reset')),
    ('touch','Tactile','Cinq cibles, précision et gestes','input','guided-five-point',('display.first-frame','input.contact-data')),
    ('display','Écran','Bords, couleurs, niveaux de gris et orientation','display','visual-patterns',('display.first-frame',)),
    ('buttons','Boutons','Association des boutons et répétitions','power','event-sequence',('power.power-buttons',)),
    ('motion','Orientation et mouvement','Six positions, biais et axes','sensors','six-poses',('sensors.sensor-contract',)),
    ('audio','Haut-parleurs','Canaux, niveau et routage','media','audio-channels',('media.controller-contract',)),
    ('microphone','Microphones','Bruit et niveau avec capture explicite','media','consented-audio',('media.controller-contract','media.permission-gates')),
    ('camera','Caméras','Orientation, image et mise au point','media','camera-chart',('media.controller-contract',)),
    ('battery','Batterie et charge','Cohérence des mesures et transitions','power','read-only-telemetry',('power.charge-state',)),
    ('thermal','Température','Capteurs, limites et repos','sensors','read-only-telemetry',('sensors.thermal-read',)),
    ('radios','Connectivité','Disponibilité et qualité des liaisons','radios','link-observation',('radios.firmware-contract','radios.permission-gates')),
    ('storage','Stockage','Géométrie, lecture et bornes du volume','storage','read-only-integrity',('storage.bounded-read',)),
    ('clock','Horloge','Cohérence et dérive mesurée','power','clock-reference',('interrupts.timer-frequency',)),
)

def catalog(device=None):
    adapter=ADAPTERS.get(device)
    supported=adapter.calibration_kinds if adapter and adapter.calibration_entry else frozenset()
    return [{'id':key,'title':title,'description':description,'domain':domain,'method':method,
             'requires':list(requires),'status':'ready' if key in supported else 'adapter-required',
             'implemented':key in supported}
            for key,title,description,domain,method,requires in TOOLS]

def targets(width,height):
    if type(width)is not int or type(height)is not int or not 160<=width<=8192 or not 160<=height<=8192:
        raise ValueError('Invalid calibration geometry')
    x,y=width//8,height//8
    return [[x,y],[width-1-x,y],[x,height-1-y],[width-1-x,height-1-y],[width//2,height//2]]

def fit(anchors,width,height):
    if not isinstance(anchors,list) or len(anchors)!=5:
        raise ValueError('Five independent calibration targets required')
    expected=targets(width,height)
    for index,anchor in enumerate(anchors):
        if (not isinstance(anchor,dict) or type(anchor.get('index'))is not int or anchor.get('index')!=index or anchor.get('target')!=expected[index]
            or not isinstance(anchor.get('raw'),list) or len(anchor['raw'])!=2
            or any(type(v)is not int or not 0<=v<=4095 for v in anchor['raw'])):
            raise ValueError('Invalid or reordered native calibration sample')
    (ax,ay),(bx,by),(cx,cy)=[a['raw'] for a in anchors[:3]]
    d=ax*(by-cy)+bx*(cy-ay)+cx*(ay-by)
    if abs(d)<1024:raise ValueError('Degenerate calibration')
    def coeff(axis):
        u,v,w=[a['target'][axis] for a in anchors[:3]]
        return [u*(by-cy)+v*(cy-ay)+w*(ay-by),u*(cx-bx)+v*(ax-cx)+w*(bx-ax),
                u*(bx*cy-cx*by)+v*(cx*ay-ax*cy)+w*(ax*by-bx*ay)]
    x,y=coeff(0),coeff(1)
    if d<0:d=-d;x=[-v for v in x];y=[-v for v in y]
    maximum=0
    for anchor in anchors[3:]:
        px,py=anchor['raw'];tx,ty=anchor['target']
        value=lambda c:(c[0]*px+c[1]*py+c[2]+d//2)//d
        residual=(value(x)-tx)**2+(value(y)-ty)**2
        if residual>1024:raise ValueError('Independent calibration validation failed')
        maximum=max(maximum,residual)
    return {'x':x,'y':y,'denominator':d,'maximum_residual_sq':maximum}

def profile(native,*,device,binding):
    identifier(device)
    sample=native.get('observation',{}).get('touch_calibration')
    if (native.get('device')!=device or native.get('fresh_native_session') is not True
        or native.get('diagnostic_image_readback_verified') is not True
        or native.get('restoration_verified') is not True or not sample or sample.get('complete') is not True
        or sample.get('source')!='guided-native'):
        raise ValueError('Fresh complete calibration and verified restoration required')
    transform=fit(sample['anchors'],sample['width'],sample['height'])
    if transform['maximum_residual_sq']!=sample['validation_residual_sq']:
        raise ValueError('Native and independent host validation disagree')
    binding=json.loads(json.dumps(binding,sort_keys=True))
    keys={'original_fdt_sha256','controller_firmware_sha256','unit_selector_sha256','display'}
    if (not isinstance(binding,dict) or set(binding)!=keys
        or binding['display']!=[sample['width'],sample['height']]
        or any(not isinstance(binding[k],str) or not re.fullmatch('[a-f0-9]{64}',binding[k]) for k in keys-{'display'})):
        raise ValueError('Typed hardware binding required')
    if native.get('unit_selector_sha256')!=binding.get('unit_selector_sha256'):
        raise ValueError('Calibration measurements belong to another selected device')
    return {'schema':1,'kind':'ogen-touch-calibration','device':device,'hardware_authenticated':False,
            'hardware_binding':binding,
            'binding_sha256':hashlib.sha256(json.dumps(binding,sort_keys=True,separators=(',',':')).encode()).hexdigest(),
            'width':sample['width'],'height':sample['height'],'anchors':sample['anchors'],'transform':transform,
            'evidence':{'diagnostic_sha256':native['diagnostic_sha256'],'restoration_verified':True,
                        'source':'guided-native',
                        'hal_delivered':sample['hal_delivered']},
            'scope':'coordinate-transform-only','production_installation_authorized':False}

def encode(path,*,device,fdt_sha256,firmware_sha256):
    value=json.loads(read(Path(path),128*1024))
    if not isinstance(value,dict) or not isinstance(value.get('hardware_binding'),dict):
        raise ValueError('Typed calibration profile required')
    binding=value['hardware_binding']
    digest=hashlib.sha256(json.dumps(binding,sort_keys=True,separators=(',',':')).encode()).hexdigest()
    if (value.get('schema')!=1 or value.get('kind')!='ogen-touch-calibration' or value.get('device')!=device
        or value.get('scope')!='coordinate-transform-only' or value.get('hardware_authenticated') is not False
        or value.get('production_installation_authorized') is not False or value.get('binding_sha256')!=digest
        or binding.get('original_fdt_sha256')!=fdt_sha256 or binding.get('controller_firmware_sha256')!=firmware_sha256
        or binding.get('display')!=[value.get('width'),value.get('height')]
        or not re.fullmatch('[a-f0-9]{64}',binding.get('unit_selector_sha256',''))
        or value.get('evidence',{}).get('restoration_verified') is not True
        or not re.fullmatch('[a-f0-9]{64}',value.get('evidence',{}).get('diagnostic_sha256',''))):
        raise ValueError('Calibration profile belongs to another hardware contract or lacks validated evidence')
    transform=fit(value['anchors'],value['width'],value['height'])
    if transform!=value.get('transform'):raise ValueError('Calibration transform differs from its verified anchors')
    data=b'OGCAL01\0'+struct.pack('<HH',value['width'],value['height'])
    data+=b''.join(struct.pack('<HH',*anchor['raw']) for anchor in value['anchors'])
    return data,value

def verified_reuse(native):
    observation=native.get('observation',{});sample=observation.get('touch_calibration') or {}
    return bool(native.get('fresh_native_session') is True and native.get('diagnostic_image_readback_verified') is True
                and native.get('restoration_verified') is True and observation.get('shared_core_main_loop') is True
                and observation.get('preview_duration_completed') is True and observation.get('fault_stage') is None
                and observation.get('input_available') is True and sample.get('complete') is True
                and sample.get('source')=='build-profile')

def arguments(parser):
    parser.add_argument('--device',required=True)
    parser.add_argument('--serial',required=True)
    parser.add_argument('--kind',choices=[t[0] for t in TOOLS],default='touch')
    parser.add_argument('--snapshot',type=Path)
    parser.add_argument('--bootloader-image',type=Path)
    parser.add_argument('--calibration-profile',type=Path,help='verify a previously measured profile directly in OGEN')
    from .lab_trial import return_timeout
    parser.add_argument('--return-timeout',type=return_timeout,default=900)

def defaults(args):
    identifier(args.device)
    snapshot=args.snapshot
    if snapshot is None:
        root=ROOT/'state/devices'/args.device/'recovery'
        candidates=sorted((p for p in root.iterdir() if p.is_dir() and (p/'recovery.img').is_file()),reverse=True) if root.is_dir() else []
        if not candidates:raise ValueError('Original snapshot required before a native calibration')
        snapshot=candidates[0]
    bootloader=args.bootloader_image or ROOT/'state/devices'/args.device/'diagnostics/lk.img'
    return Path(snapshot).resolve(),Path(bootloader).resolve()

def run(args):
    import subprocess,sys
    from .lab_adapters import ADAPTERS
    adapter=ADAPTERS.get(args.device)
    if adapter is None or not adapter.calibration_entry or args.kind not in adapter.calibration_kinds:
        raise ValueError('Calibration adapter not implemented; no device operation performed')
    snapshot,bootloader=defaults(args)
    command=[sys.executable,str(adapter.calibration_entry),'--serial',args.serial,'--snapshot',str(snapshot),
             '--bootloader-image',str(bootloader),'--return-timeout',str(args.return_timeout),'--kind',args.kind]
    if getattr(args,'calibration_profile',None):command+=['--calibration-profile',str(args.calibration_profile.resolve())]
    subprocess.run(command,check=True)
