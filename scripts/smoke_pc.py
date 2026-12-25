#!/usr/bin/env python3
"""Real native x86 UEFI boot/EL0 proof, exclusively on fresh disposable QEMU files."""
import argparse,hashlib,json,os,selectors,socket,subprocess,tempfile,time
from pathlib import Path
from device_support.catalog import ROOT
from device_support.recipe import resolve_recipe
from device_support.build import build
from device_support.pc import prepare,command
from device_support import pc_qualification

class Guest:
 def __init__(self,recipe,prepared,disk,directory,network=True,acceleration='tcg',dual_display=False,headless=True,frontend='gtk'):
  self.recipe=recipe;self.output=bytearray();self.directory=Path(directory);self.path=self.directory/'qmp.sock';self.sock=None;self.qfile=None;self.sequence=0
  self.args=command(recipe,prepared,disk,headless=headless,network=network,qmp=f'unix:{self.path},server=on,wait=off',acceleration=acceleration,frontend=frontend)
  if dual_display:
   self.args += ['-device','secondary-vga,romfile=']
  self.process=subprocess.Popen(self.args,cwd=ROOT,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,bufsize=0)
  self.selector=selectors.DefaultSelector();self.selector.register(self.process.stdout,selectors.EVENT_READ)
 def drain(self,seconds=.1):
  for key,_ in self.selector.select(seconds):
   chunk=os.read(key.fileobj.fileno(),65536)
   self.output.extend(chunk)
   if len(self.output)>4*1024*1024:raise AssertionError('Guest output budget exceeded')
 def wait(self,marker,timeout=90):
  marker=marker.encode()if isinstance(marker,str)else marker;end=time.monotonic()+timeout
  while marker not in self.output:
   self.drain()
   if b'KERNEL PANIC' in self.output or b'FAULT esr=' in self.output:
    # UART writes may arrive in several small reads. Keep the complete bounded
    # diagnosis before retiring the VM, rather than only its first few bytes.
    diagnosis=time.monotonic()+3
    while self.process.poll()is None and time.monotonic()<diagnosis:self.drain(.1)
    raise AssertionError(self.output.decode(errors='replace'))
   if self.process.poll()is not None or time.monotonic()>=end:raise AssertionError('Native QEMU deadline/exit:\n'+self.output.decode(errors='replace'))
 def qmp(self,name,arguments=None):
  if self.sock is None:
   self.sock=socket.socket(socket.AF_UNIX);self.sock.settimeout(5);self.sock.connect(str(self.path));self.qfile=self.sock.makefile('rwb',buffering=0);json.loads(self.qfile.readline());self.qmp('qmp_capabilities')
  self.sequence+=1;identifier=self.sequence;request={'execute':name,'id':identifier}
  if arguments is not None:request['arguments']=arguments
  self.qfile.write(json.dumps(request).encode()+b'\n')
  for _ in range(64):
   response=json.loads(self.qfile.readline())
   if response.get('id')==identifier:
    if 'error'in response:raise AssertionError(response['error'])
    return response.get('return')
  raise AssertionError('QMP event budget exceeded')
 def close(self):
  self.process.terminate()
  try:self.process.wait(5)
  except subprocess.TimeoutExpired:self.process.kill();self.process.wait()
  self.selector.close()
  if self.qfile:self.qfile.close()
  if self.sock:self.sock.close()


def run(recipe,*,no_build=False,el0=False,dual_display=False):
 if not no_build:build(recipe)
 provenance=json.loads(recipe.image.with_suffix('.provenance.json').read_text())
 current_hash=hashlib.sha256(recipe.image.read_bytes()).hexdigest()
 if (provenance.get('kind')!='ogen-release-build' or provenance.get('image',{}).get('sha256')!=current_hash
     or provenance.get('bsp_sha256')!=recipe.bsp_sha256
     or provenance.get('native_sources_sha256')!=pc_qualification.source_identity()):raise ValueError('Current native proof requires an exact source-bound build; a diagnostic is not a qualification')
 prepared=prepare(recipe);logs=ROOT/'artifacts/ecosystem-next';logs.mkdir(parents=True,exist_ok=True)
 label='pc-'+('-'.join(recipe.features)or'normal')
 if (recipe.display.width,recipe.display.height)!=(1280,800):label+='-'+recipe.display.key
 if dual_display:label+='-dual-display'
 cases=[]
 with tempfile.TemporaryDirectory(prefix='ogen-pc-',dir='/tmp')as tmp:
  temporary=Path(tmp);disk=temporary/'disposable.img'
  with disk.open('xb')as stream:
   os.fchmod(stream.fileno(),0o600)
   if el0:stream.write(b'OGEN DISPOSABLE EL0 TELEPHONY FIXTURE v1\n'.ljust(512,b'\0'))
   stream.truncate((4 if el0 else 64)*1024*1024)
  original=hashlib.sha256(disk.read_bytes()).hexdigest();guest=Guest(recipe,prepared,disk,temporary,dual_display=dual_display)
  try:
   if 'pc-nvme-selftest'in recipe.features:
    guest.wait('PC_NVME: identify / first and last LBA / queue wrap / DMA retired / PASS')
    cases.append('qemu-nvme-read')
   if 'pc-input-selftest'in recipe.features:
    guest.wait('PC_INPUT: waiting keyboard and pointer')
    guest.qmp('input-send-event',{'events':[{'type':'abs','data':{'axis':'x','value':16384}},{'type':'abs','data':{'axis':'y','value':16384}},{'type':'btn','data':{'down':True,'button':'left'}},{'type':'key','data':{'down':True,'key':{'type':'qcode','data':'a'}}}]})
    time.sleep(.05)
    guest.qmp('input-send-event',{'events':[{'type':'btn','data':{'down':False,'button':'left'}},{'type':'key','data':{'down':False,'key':{'type':'qcode','data':'a'}}}]})
    guest.wait('PC_INPUT: native keyboard / pointer / PASS',10);cases+=['qemu-input']
   if el0:
    guest.wait('EL0_TELEPHONY complete: PASS',300)
    assert b'SVC21-24 performed device I/O'not in guest.output
    assert guest.output.count(b'EL0_TEST ')>=20
    assert guest.output.count(b'EL0_TELEPHONY ')>=38
    assert b'EL0_BUILTIN Notes desktop / 16KiB stack / PASS'in guest.output
    cases+=['qemu-boot','qemu-isolation','qemu-storage']
   else:
    guest.wait(f'DISPLAY: {recipe.display.width}x{recipe.display.height} / XRGB8888')
    guest.wait('BOOT_READY')
    guest.wait('SYSTEM_BOOT: FirstRun')
    assert b'ENTROPY: unavailable'not in guest.output,guest.output.decode(errors='replace')
    guest.qmp('input-send-event',{'events':[{'type':'abs','data':{'axis':'x','value':16384}},{'type':'abs','data':{'axis':'y','value':16384}},{'type':'btn','data':{'down':True,'button':'left'}},{'type':'btn','data':{'down':False,'button':'left'}}]})
    guest.process.stdin.write(b'help\n');guest.process.stdin.flush();guest.wait('run (EL0 application)',10)
    for _ in range(10):guest.drain(.1)
    assert b'KERNEL PANIC'not in guest.output and b'FAULT esr='not in guest.output
    assert hashlib.sha256(disk.read_bytes()).hexdigest()==original,'First-run probe changed a blank, unprovisioned volume'
    cases+=['qemu-boot']
   if dual_display:
    devices = [d for bus in guest.qmp('query-pci') for d in bus['devices']]
    display_count = sum(d['class_info']['class'] >> 8 == 3 for d in devices)
    assert display_count == 2, 'expected two independent GPU functions'
    cases.append('qemu-gop-dual')
   if 'device-deadline-selftest'in recipe.features:
    guest.wait('PIXEL_BANK: x86 APIC preemption / restored and retired / PASS')
    guest.wait('DEVICE_DEADLINE: x86 independent owners / APIC expiry / PASS');cases+=['qemu-timer','x86-pixel-bank-real-interrupt']
   if 'pc-network-selftest'in recipe.features:
    guest.wait('PC_NETWORK: native local ARP / MSI ACK / retired DMA / PASS');cases+=['qemu-e1000e' if 'pc-e1000e'in recipe.features else 'qemu-network']
   if 'pc-rdseed'in recipe.features:cases+=['qemu-rdseed']
   else:cases+=['qemu-virtio-entropy']
  finally:
   guest.close();(logs/(label+'.log')).write_bytes(guest.output)
 frozen=prepared/'kernel.elf';proof={'schema':1,'kind':'ogen-pc-qemu-proof','scope':'virtual-reference','passed':True,'bsp_sha256':recipe.bsp_sha256,'native_sources_sha256':provenance['native_sources_sha256'],'image':{'path':str(frozen.relative_to(ROOT)),'sha256':hashlib.sha256(frozen.read_bytes()).hexdigest()},'features':list(recipe.features),'display':recipe.display.key,'cases':cases,'physical_installation_admitted':False,'firmware_signature_qualified':False}
 proofs=logs/'pc-proofs';proofs.mkdir(exist_ok=True);(proofs/(label+'.json')).write_text(json.dumps(proof,indent=2)+'\n')
 print('PASS native x86:',', '.join(cases),'(QEMU only)')
 return proof

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--screen', choices=('1280x800', '1920x1080', '3440x1440'), default='1280x800')
    parser.add_argument('--dual-display', action='store_true', help='attach a second emulated PCI GPU')
    parser.add_argument('--no-build', action='store_true')
    parser.add_argument('--el0', action='store_true')
    parser.add_argument('--features', nargs='*', default=[])
    args = parser.parse_args()
    features = set(args.features)
    if args.el0:
        features.add('el0-selftest')
    recipe = resolve_recipe('qemu-x86-64-uefi', 'default', args.screen, 'desktop', features)
    run(recipe, no_build=args.no_build, el0=args.el0, dual_display=args.dual_display)


if __name__ == '__main__':
    main()
