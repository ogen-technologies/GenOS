"""Replay a public, manually transcribed Recovery report. No USB or admission.

A transport ACK or a reported 'match' bit is insufficient: compare the complete
digest and exact byte count. Keep unknown sensors and negative currents intact.
"""
import argparse
from datetime import datetime, timezone
import hashlib
from pathlib import Path
import re

import port
import qualification
import reference_probe
from device_support.discovery.bundle import read
from storage_fixture import save

HEADERS = frozenset((
    'OGEN LAB REF v1 - lecture seule', 'Brut: V / I / T / Etat / USB / Sante',
    'Etat: 1=charge 2=plein 3=decharge 4=non',
    'Sante: 1=bon 2=chaud 3=defaut 4=surtension', 'Absent = -. Fin, aucune mise a jour.',
))


def parse(raw, plan):
    profile=plan.get('profile','baseline')
    if profile not in ('baseline','charger-readback','charger-log'):raise ValueError('Unknown reference profile')
    if profile=='charger-log' and (type(plan.get('charger_log_schema')) is not int
                                   or plan['charger_log_schema'] not in (1,2,3)):
        raise ValueError('Unknown charger log schema')
    charger_schema=plan.get('charger_report_schema',1)
    if type(charger_schema) is not int or charger_schema not in (1,2):raise ValueError('Unknown charger report schema')
    if not isinstance(raw,bytes) or not 1<=len(raw)<=4096:
        raise ValueError('Bounded public observation text required')
    try: lines=raw.decode('ascii').splitlines()
    except UnicodeDecodeError as error: raise ValueError('Only public ASCII report fields are accepted') from error
    if len(lines)>24:raise ValueError('Too many public report lines')
    fields={};final=False
    for line in lines:
        line=line.removeprefix('ui_print ').strip()
        if not line or line in HEADERS:continue
        if line.startswith(('Session ','OGEN REF FINAL ')):
            name='final' if line.startswith('OGEN REF FINAL ') else 'session'
            value=line.rsplit(' ',1)[-1]
            if not re.fullmatch('[0-9a-f]{32}',value) or value!=plan['session']:
                raise ValueError('Display belongs to another reference session')
            if name=='final':final=True
        else:
            match=re.fullmatch(r'Sandbox: ([01])\s+BOOT bytes: ([0-9]{1,8})',line)
            digest=re.fullmatch(r'SHA ([AB]): ([0-9a-f]{32})',line)
            sample=re.fullmatch(r'S([012]): ((?:-?[0-9]{1,16}|-)(?: (?:-?[0-9]{1,16}|-)){5})'
                +(r' \| C: ((?:[0-9]{1,3}|-)(?: (?:[0-9]{1,3}|-)){6})'
                  +(r' \| E: ([1-9]) (-?[0-9]{1,16})' if charger_schema==2 else '')
                  if profile=='charger-readback' else ''),line)
            if profile=='charger-log':
                sample=re.fullmatch(r'S([012]): ((?:-?[0-9]{1,16}|-)(?: (?:-?[0-9]{1,16}|-)){5})'
                    +(r' \| H: ((?:[0-9a-f]{2}|--){12}) ([0-9]{1,5}|-)' if plan['charger_log_schema']==3
                      else r' \| L: ((?:[0-9]{1,3}|-)(?: (?:[0-9]{1,3}|-)){4}) ([0-9]{1,5}|-)')
                    +(r' \| E: ([12349]) (-?[0-9]{1,16})' if plan['charger_log_schema']in (2,3)
                      else r' \| E: ([1239]) (-?[0-9]{1,16})'),line)
            result=re.fullmatch(r'BOOT match: ([01])(?: - lecture indisponible)?',line)
            if match:name,value='sandbox',(int(match[1]),int(match[2]))
            elif digest:name,value='sha'+digest[1],digest[2]
            elif sample:
                name,value='S'+sample[1],[None if s=='-' else int(s) for s in sample[2].split()]
                if profile=='charger-readback':
                    charger=[None if s=='-' else int(s) for s in sample[3].split()]
                    if any(v is not None and v>255 for v in charger):raise ValueError('Charger register is not a byte')
                    fields['C'+sample[1]]=charger
                    if charger_schema==2:fields['E'+sample[1]]=[int(sample[4]),int(sample[5])]
                if profile=='charger-log':
                    if plan['charger_log_schema']==3:
                        registers=[None if sample[3][i:i+2]=='--' else int(sample[3][i:i+2],16)
                                   for i in range(0,24,2)]
                        fields['H'+sample[1]]=registers
                        values=[registers[i]for i in (11,4,8,1,5)]
                    else:values=[None if s=='-' else int(s) for s in sample[3].split()]
                    age=None if sample[4]=='-' else int(sample[4])
                    stage,error=int(sample[5]),int(sample[6])
                    if (any(v is not None and v>255 for v in values) or age is not None and age>30000
                            or stage==9 and (error!=0 or age is None or None in values)
                            or stage!=9 and (error>=0 or age is not None or any(v is not None for v in values))):
                        raise ValueError('Inconsistent bounded charger log result')
                    if plan['charger_log_schema']==3 and (
                            stage==9 and None in registers or stage!=9 and any(v is not None for v in registers)):
                        raise ValueError('Partial cached register dump is not a completed observation')
                    fields['L'+sample[1]]=values+[age,stage,error]
            elif result:name,value='match',int(result[1])
            else:raise ValueError('Unknown or malformed public report field')
        if name in fields:raise ValueError('Duplicate public report field')
        fields[name]=value
    if (not final or fields.get('sandbox')!=(1,plan['boot_bytes'])
            or not all(name in fields for name in ('match','S0','S1','S2'))):
        raise ValueError('Complete final report and protected read scope required')
    actual=(fields['shaA']+fields['shaB']) if 'shaA' in fields and 'shaB' in fields else None
    if (('shaA' in fields)!=('shaB' in fields)
            or fields['match']==1 and actual!=plan['boot_sha256']
            or fields['match']==0 and actual==plan['boot_sha256']):
        raise ValueError('Readback digest and reported comparison disagree')
    samples=[dict(zip(('voltage_uv','current_ua','temperature_deci_c','status','usb_online','health'),
                      fields[f'S{i}'],strict=True)) for i in range(3)]
    for sample in samples:
        for name,allowed in (('status',(1,2,3,4)),('usb_online',(0,1)),('health',(1,2,3,4))):
            if sample[name] is not None and sample[name] not in allowed:
                raise ValueError('Unrecognized enumerated sensor value')
    result = {'session':plan['session'],'boot_bytes':plan['boot_bytes'],'boot_sha256':actual,
        'boot_readback_matches':actual==plan['boot_sha256'],'samples':samples,
        'all_sensors_present':all(value is not None for sample in samples for value in sample.values()),
        'reference_charge_qualified':False,'native_charge_qualified':False,'gpu_qualified':False,
        'source':'operator-transcribed-display','hardware_authenticated':False}
    if profile=='charger-readback':
        result['charger_registers']=[dict(zip(('identity_before','voltage_before','status',
            'control','timer','voltage_after','identity_after'),fields[f'C{i}'],strict=True)) for i in range(3)]
        result['charger_configuration_changed']=False
        result['charger_configuration_qualified']=False
        if charger_schema==2:
            result['charger_access']=[dict(zip(('stage','result'),fields[f'E{i}'],strict=True)) for i in range(3)]
    if profile=='charger-log':
        result['charger_log']=[dict(zip(('identity','voltage','status','control','timer',
            'age_ms','stage','result'),fields[f'L{i}'],strict=True)) for i in range(3)]
        result['charger_log_source']='retained-kernel-cached-register-log'
        result['charger_configuration_changed']=False
        result['charger_configuration_qualified']=False
        if plan['charger_log_schema']==3:
            result['charger_register_dump']=[fields[f'H{i}']for i in range(3)]
            result['charger_register_dump_source']='retained-kernel-cached-register-log'
    return result


def record(serial,journal,plan,observation):
    j,p,_=reference_probe.validate(serial,journal,plan)
    directory=Path(plan).absolute().parent
    observation=qualification.local_path(port.ROOT,str(Path(observation).absolute()),directory)
    raw=read(observation,4096)
    execution=qualification.object_at(directory/'execution.json')
    if (execution.get('kind')!='ogen-reference-observation-execution'
            or execution.get('unit_sha256')!=j.data['unit_selector_sha256']
            or execution.get('session')!=p['session']
            or execution.get('package_sha256')!=p['package_sha256']
            or execution.get('firmware_partition_replacement_requested')is not False
            or execution.get('state') not in ('awaiting-public-observation','transport-uncertain')):
        raise ValueError('A bound reference execution is required before an observation')
    result=parse(raw,p)
    destination=observation.with_suffix('.result.json')
    if destination==observation or destination.exists() or destination.is_symlink():
        raise ValueError('Preserve the previous observation; use a new capture name')
    save(destination,{'schema':1,'kind':'ogen-t40-reference-observation','result':result,
        'recorded_at':datetime.now(timezone.utc).isoformat(),'unit_sha256':p['unit_sha256'],
        'plan_sha256':qualification.digest(Path(plan),65536),
        'execution_sha256':qualification.digest(directory/'execution.json',65536),
        'observation_sha256':hashlib.sha256(raw).hexdigest(),'observation':str(observation),
        'transport_state':execution['state'],'device_mutations':False})
    return destination


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--serial',required=True);parser.add_argument('--journal',required=True,type=Path)
    parser.add_argument('--plan',required=True,type=Path);parser.add_argument('--observation',required=True,type=Path)
    args=parser.parse_args()
    try:print(record(args.serial,args.journal,args.plan,args.observation))
    except (OSError,ValueError,RuntimeError,KeyError) as error:
        parser.exit(2,str(error).replace(args.serial,'[selected-device]')+'\n')
