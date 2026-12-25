"""Disposable ML-DSA and TLS repository fixture; no production key material."""
import hashlib,json,subprocess
from pathlib import Path
from qemu_common import ROOT


def canonical(value):return json.dumps(value,sort_keys=True,separators=(',',':'),ensure_ascii=True).encode()


def prepare(folder,image):
    folder=Path(folder);tool=ROOT/'target/debug/gen-update-tool'
    def run(*args):return subprocess.check_output([str(tool),*map(str,args)],cwd=ROOT,text=True).strip()
    keys={};ids=[]
    for i in range(5):
        key=run('keygen',folder/f'key{i}.sealed',folder/f'key{i}.wrap',folder/f'key{i}.json')
        ids.append(key);keys[key]=json.loads((folder/f'key{i}.json').read_bytes())
    def sign(name,payload,signers):
        path=folder/f'{name}.unsigned';path.write_bytes(canonical({'signed':payload,'signatures':[]}))
        for i in signers:
            output=folder/f'{name}.{i}.signed';run('sign',path,folder/f'key{i}.sealed',folder/f'key{i}.wrap',output);path=output
        final=folder/f'{name}.json';final.write_bytes(path.read_bytes());return json.loads(final.read_bytes())
    base={'spec_version':'1.0.37','version':1,'expires':'2030-01-01T00:00:00Z'}
    sign('root',{**base,'_type':'root','consistent_snapshot':True,'keys':keys,'roles':{
        'root':{'threshold':2,'keyids':ids[:3]},'targets':{'threshold':1,'keyids':[ids[3]]},
        'snapshot':{'threshold':1,'keyids':[ids[4]]},'timestamp':{'threshold':1,'keyids':[ids[4]]}}},[0,1])
    provenance=json.loads(Path(image).with_suffix('.provenance.json').read_bytes())
    release={'schema':1,'os_version':'0.2.0','sequence':2,'device':'qemu-virt','variant':'gic2','architecture':'aarch64',
             'bsp_revision':provenance['bsp_sha256'],'source_sha256':provenance['source_sha256'],
             'configuration_sha256':provenance['configuration_sha256'],'toolchain_sha256':provenance['toolchain_sha256'],
             'firmware_sha256':[],'data_schema':1,'rollback_data_schema':1,'provisioning_abi':1,'scope':'target'}
    def described(path):
        data=Path(path).read_bytes();return {'length':len(data),'hashes':{'sha256':hashlib.sha256(data).hexdigest()}}
    target='experimental/qemu-virt/gic2'
    targets=sign('targets',{**base,'_type':'targets','targets':{target:{**described(image),'custom':{'ogen':release}}}},[3])
    snapshot=sign('snapshot',{**base,'_type':'snapshot','meta':{'targets.json':{'version':1,**described(folder/'targets.json')}}},[4])
    timestamp=sign('timestamp',{**base,'_type':'timestamp','meta':{'snapshot.json':{'version':1,**described(folder/'snapshot.json')}}},[4])
    (folder/'bundle.json').write_bytes(canonical({'target':target,'targets':targets,'snapshot':snapshot,'timestamp':timestamp}))
    (folder/'installed.json').write_bytes(canonical({**release,'os_version':'0.1.0','sequence':1}))
    return hashlib.sha256((folder/'root.json').read_bytes()).hexdigest()
