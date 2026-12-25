"""Public, read-only PC implementation/admission status.

An inventory, matching PCI ID or executable virtual BSP never grants physical
installation. Proofs must bind the current BSP and exact artifact, not a label.
"""
import hashlib,json
from pathlib import Path
from .catalog import ROOT,load

DRIVERS={
 'uefi-kernel':('devices/uefi-loader/src/main.rs','qemu-boot'),
 'cpu-mmugates':('kernel/src/arch/x86_64/memory.rs','qemu-isolation'),
 'apic-deadlines':('kernel/src/arch/x86_64/timer.rs','qemu-timer'),
 'gop-cpu':('devices/qemu-x86-64-uefi/bsp.rs','qemu-boot'),
 'virtio-pci-block':('kernel/src/drivers/pc/services.rs','qemu-storage'),
 'virtio-pci-input':('kernel/src/drivers/pc/services.rs','qemu-input'),
 'virtio-pci-network':('kernel/src/drivers/pc/services.rs','qemu-network'),
 'virtio-pci-entropy':('kernel/src/drivers/pc/services.rs','qemu-virtio-entropy'),
 'usb-xhci-hid-bot':('kernel/src/drivers/pc/usb/mod.rs','qemu-usb'),
 'ethernet-82574l':('kernel/src/drivers/pc/e1000e.rs','qemu-e1000e'),
 'nvme-read':('kernel/src/drivers/pc/nvme.rs','qemu-nvme-read'),
 'rdseed':('kernel/src/arch/x86_64/entropy.rs','qemu-rdseed'),
}

def source_identity(*,root=ROOT):
 """Closed native dependency identity, independent of compiler availability."""
 root=Path(root).resolve()
 paths={root/source for source,_case in DRIVERS.values()}
 for directory in ('kernel/src/arch/x86_64','kernel/src/drivers/pc','crates/boot/src/uefi','devices/uefi-loader/src'):
  paths.update(p for p in (root/directory).rglob('*') if p.suffix in ('.rs','.S','.ld'))
 paths.update(root/path for path in ('crates/hal/src/lib.rs','crates/hal/src/services.rs',
  'devices/uefi-platform/src/lib.rs','crates/boot/src/acpi.rs','crates/boot/src/uefi.rs','crates/abi/src/lib.rs','crates/app-sdk/src/lib.rs',
  'kernel/src/main.rs','kernel/src/task.rs','kernel/src/scheduler.rs'))
 material={}
 for path in sorted(paths):
  if path.is_symlink() or not path.resolve().is_relative_to(root):raise ValueError('Native source escaped repository')
  if path.is_file():
   if path.stat().st_size>4*1024*1024:raise ValueError('Native source budget exceeded')
   material[str(path.relative_to(root))]=hashlib.sha256(path.read_bytes()).hexdigest()
 return hashlib.sha256(json.dumps(material,sort_keys=True,separators=(',',':')).encode()).hexdigest()

def status(*,root=ROOT):
 root=Path(root).resolve();device=load('qemu-x86-64-uefi',root=root)
 native=source_identity(root=root)
 proofs={};directory=root/'artifacts/ecosystem-next/pc-proofs'
 if directory.exists():
  paths=sorted(directory.glob('*.json'))
  if len(paths)>32:raise ValueError('PC proof budget exceeded')
  for path in paths:
   if path.is_symlink() or not path.resolve().is_relative_to(root) or path.stat().st_size>65536:raise ValueError('Untrusted PC proof path')
   value=json.loads(path.read_text())
   if value.get('kind')!='ogen-pc-qemu-proof' or value.get('scope')!='virtual-reference' or value.get('passed')is not True:continue
   if value.get('bsp_sha256')!=device.fingerprint():continue
   if value.get('native_sources_sha256')!=native:continue
   image=value.get('image',{});relative=Path(image.get('path',''))
   if relative.is_absolute() or '..'in relative.parts:raise ValueError('Invalid PC proof image path')
   artifact=root/relative
   if artifact.is_symlink() or not artifact.resolve().is_relative_to(root) or not artifact.is_file() or artifact.stat().st_size>64*1024*1024:continue
   if hashlib.sha256(artifact.read_bytes()).hexdigest()!=image.get('sha256'):continue
   for case in value.get('cases',[]):
    if isinstance(case,str)and case in {v[1]for v in DRIVERS.values()}:proofs[case]={'path':str(path.relative_to(root)),'sha256':hashlib.sha256(path.read_bytes()).hexdigest()}
 rows=[]
 for name,(source,case)in DRIVERS.items():
  path=root/source;implemented=path.is_file()and not path.is_symlink()
  rows.append({'id':name,'source':source,'source_sha256':hashlib.sha256(path.read_bytes()).hexdigest()if implemented else None,'implemented':implemented,'qualified_virtual':case in proofs,'proof':proofs.get(case),'qualified_physical':False,'installable_physical':False})
 return {'schema':1,'kind':'ogen-pc-capability-status','device':device.id,'architecture':device.architecture,'bsp_sha256':device.fingerprint(),'scope':'virtual-reference','capabilities':rows,'physical_installation_admitted':False,'automatic_firmware_writes':False,'automatic_internal_disk_writes':False,'physical_blockers':['Select and inventory an exact UEFI reference model and revision','Admit a signed EFI chain without disabling SecureBoot or resetting PK/KEK/db','Qualify actual xHCI/hubs/HID/BOT external volume and Ethernet82574L revision','Implement and qualify ACPI resource/reset/power contracts and watchdog/recovery','Implement and qualify DMA isolation; PCI bus-master control is not an IOMMU','Bind power, independent recovery, exact owned external volume and rollback A/B admissions'],'unimplemented':['native-hardware-GPU-acceleration','IOMMU-isolation','ACPI-model-specific-power-reset','hardware-watchdog','NVMe','AHCI','VMD','USB-UAS','WiFi','Bluetooth','audio','SMP']}
