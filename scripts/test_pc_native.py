"""Read-only PC image composition: no command can target physical storage."""
import hashlib,json,os,tempfile,unittest
from pathlib import Path
from unittest.mock import patch
from device_support.recipe import resolve_recipe
from device_support.pc import command,select_acceleration,existing_prepared
class NativePC(unittest.TestCase):
 def setUp(self):
  self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup);self.root=Path(self.tmp.name)
  self.ovmf=self.root/'ovmf';self.ovmf.mkdir();(self.ovmf/'OVMF_CODE_4M.secboot.fd').write_bytes(b'firmware');(self.ovmf/'OVMF_VARS_4M.fd').write_bytes(b'disposable vars')
  self.prepared=self.root/'prepared';self.loader=self.prepared/'esp/EFI/BOOT/BOOTX64.EFI';self.loader.parent.mkdir(parents=True);self.loader.write_bytes(b'efi fixture');(self.prepared/'kernel.elf').write_bytes(b'x86 fixture')
  self.disk=self.root/'system.img'
  with self.disk.open('xb')as f:f.truncate(64*1024*1024)
  self.environment=patch.dict(os.environ,{'QEMU_X86':'qemu-system-x86_64','OVMF_DIR':str(self.ovmf)},clear=True);self.environment.start();self.addCleanup(self.environment.stop)
  from device_support import pc_payload
  tool=self.root/'target/debug/gen-pc-bundle';tool.parent.mkdir(parents=True);tool.write_bytes(b'trusted verifier fixture; execution mocked')
  selected=patch.object(pc_payload,'ROOT',self.root);selected.start();self.addCleanup(selected.stop)
 def recipe(self,features=(),screen="1280x800"):
  r=resolve_recipe('qemu-x86-64-uefi','default',screen,'desktop',features)
  (self.prepared/'manifest.json').write_text(json.dumps({'schema':1,'kind':'ogen-qemu-uefi-fixture','device':r.device.id,'bsp_sha256':r.bsp_sha256,'display':r.display.key,'loader_sha256':hashlib.sha256(self.loader.read_bytes()).hexdigest(),'kernel_sha256':hashlib.sha256((self.prepared/'kernel.elf').read_bytes()).hexdigest()}))
  return r
 def test_reference_is_cpu_only_and_never_modifies_source_firmware(self):
  args=command(self.recipe(),self.prepared,self.disk,headless=True)
  self.assertIn('pc-q35-10.2,smm=on',args);self.assertIn('virtio-keyboard-pci,addr=0x7',args);self.assertNotIn('-kernel',args);self.assertNotIn('virtio-gpu-pci',args)
  self.assertIn('readonly=on,file='+str(self.ovmf/'OVMF_CODE_4M.secboot.fd'),next(v for v in args if 'unit=0' in v))
  self.assertEqual((self.ovmf/'OVMF_VARS_4M.fd').read_bytes(),b'disposable vars');self.assertTrue((self.prepared/'OVMF_VARS.secboot.fd').is_file())
 def test_ultrawide_requests_the_edid_mode_and_sufficient_vram(self):
  args=command(self.recipe(screen="pc-ultrawide"),self.prepared,self.disk,headless=True)
  self.assertIn("VGA,romfile=,vgamem_mb=32,xres=3440,yres=1440",args)
  args=command(self.recipe(),self.prepared,self.disk,headless=True)
  self.assertIn("VGA,romfile=,vgamem_mb=16,xres=1280,yres=800",args)
 def test_acceleration_is_explicit_for_proofs_and_preflighted_for_interactive_use(self):
  r=self.recipe()
  args=command(r,self.prepared,self.disk)
  self.assertEqual(args[args.index('-accel')+1],'tcg')
  args=command(r,self.prepared,self.disk,acceleration='kvm')
  self.assertEqual(args[args.index('-accel')+1],'kvm')
  with self.assertRaises(ValueError):command(r,self.prepared,self.disk,acceleration='auto')
  with patch('device_support.pc.kvm_available',return_value=False):
   self.assertEqual(select_acceleration('auto'),'tcg')
   self.assertEqual(select_acceleration('tcg'),'tcg')
   with self.assertRaises(ValueError):select_acceleration('kvm')
  with patch('device_support.pc.kvm_available',return_value=True):
   self.assertEqual(select_acceleration('auto'),'kvm');self.assertEqual(select_acceleration('kvm'),'kvm')
  with self.assertRaises(ValueError):select_acceleration('host')
 def test_graphical_launcher_assigns_only_the_system_disk_to_sleeping_io_thread(self):
  args=command(self.recipe(),self.prepared,self.disk,headless=False)
  self.assertIn('iothread,id=system-io,poll-max-ns=0',args)
  users=[arg for arg in args if 'iothread=system-io' in arg]
  self.assertEqual(len(users),1)
  self.assertIn('drive=system0,',users[0])
  for features,headless in [((),True),(('pc-external-selftest',),False)]:
   args=command(self.recipe(features),self.prepared,self.disk,headless=headless)
   self.assertFalse(any('system-io' in arg for arg in args))
 def test_host_graphics_selection_keeps_gop_and_the_headless_path(self):
  from device_support import pc_display
  for available,expected in [(False,'gtk'),(True,'gtk-gl')]:
   with patch.object(pc_display,'accelerated_gtk_available',return_value=available) as probe:
    self.assertEqual(pc_display.select('auto',False),expected)
    self.assertEqual(pc_display.select('auto',True),'none')
    self.assertEqual(pc_display.select('gtk',False),'gtk')
    self.assertEqual(pc_display.select('gtk-gl',False),'gtk-gl')
    probe.assert_called_once_with()
  args=command(self.recipe(),self.prepared,self.disk,frontend='gtk-gl')
  self.assertEqual(args[args.index('-display')+1],pc_display.GTK+',gl=on')
  self.assertFalse(any('virtio-gpu' in arg for arg in args))
 def test_external_variant_has_exact_bot_volume_hub_hid_and_real_nic(self):
  args=command(self.recipe(('pc-external-selftest',)),self.prepared,self.disk,headless=True)
  self.assertIn('qemu-xhci,id=xhci,addr=0xa,p2=4,p3=0',args);self.assertIn('usb-storage,id=external0,drive=system0,bus=xhci.0,port=1',args);self.assertIn('usb-kbd,id=keyboard0,bus=xhci.0,port=2.1',args);self.assertTrue(any(v.startswith('e1000e,')for v in args));self.assertFalse(any('virtio-keyboard' in v or 'drive=system0,disable-legacy' in v for v in args))
  self.assertTrue(all(args[i+1]!='-device'for i,v in enumerate(args[:-1])if v=='-device'))
 def test_symlink_and_unbounded_or_unowned_storage_are_rejected(self):
  r=self.recipe();link=self.root/'link';link.symlink_to(self.disk)
  for p in (link,self.root,self.root/'missing'):
   with self.assertRaises((ValueError,OSError)):command(r,self.prepared,p,headless=True)
  with self.disk.open('r+b')as f:f.truncate(128*1024*1024+1)
  with self.assertRaises(ValueError):command(r,self.prepared,self.disk,headless=True)
 def test_changed_loader_kernel_bsp_or_viewport_cannot_be_reused(self):
  for field,value in [('loader_sha256','0'*64),('kernel_sha256','0'*64),('bsp_sha256','0'*64),('display','800x600-desktop')]:
   r=self.recipe();path=self.prepared/'manifest.json';m=json.loads(path.read_text());m[field]=value;path.write_text(json.dumps(m))
   with self.assertRaises(ValueError):command(r,self.prepared,self.disk,headless=True)
 def test_transformed_payload_binds_original_and_never_requires_a_signer(self):
  from device_support import pc_payload
  from types import SimpleNamespace
  r=self.recipe();payload=self.prepared/'kernel.boot.elf';payload.write_bytes(b'reduced public boot ELF');contract=self.prepared/'kernel-payload.json';contract.write_bytes(b'{}\n')
  manifest=self.prepared/'manifest.json';record=json.loads(manifest.read_text());record['schema']=2;record['boot_payload']=pc_payload.descriptor((self.prepared/'kernel.elf').read_bytes(),payload.read_bytes(),contract.read_bytes());manifest.write_text(json.dumps(record))
  with patch.object(pc_payload.subprocess,'run',return_value=SimpleNamespace(returncode=0,stdout=b'',stderr=b''))as verifier:
   command(r,self.prepared,self.disk,headless=True)
   self.assertIn('compare',verifier.call_args.args[0]);self.assertNotIn('--disposable-fixture',verifier.call_args.args[0])
  payload.write_bytes(b'changed public bytes')
  with patch.object(pc_payload.subprocess,'run')as verifier,self.assertRaises(ValueError):command(r,self.prepared,self.disk,headless=True)
  verifier.assert_not_called()
 def test_payload_equivalence_failure_or_alias_is_refused_before_vm_composition(self):
  from device_support import pc_payload
  from types import SimpleNamespace
  r=self.recipe();payload=self.prepared/'kernel.boot.elf';payload.write_bytes(b'payload');contract=self.prepared/'kernel-payload.json';contract.write_bytes(b'{}\n')
  manifest=self.prepared/'manifest.json';record=json.loads(manifest.read_text());record['schema']=2;record['boot_payload']=pc_payload.descriptor((self.prepared/'kernel.elf').read_bytes(),payload.read_bytes(),contract.read_bytes());manifest.write_text(json.dumps(record))
  with patch.object(pc_payload.subprocess,'run',return_value=SimpleNamespace(returncode=2,stdout=b'',stderr=b'changed PT_LOAD')),self.assertRaises(ValueError):command(r,self.prepared,self.disk,headless=True)
  self.assertFalse((self.prepared/'OVMF_VARS.secboot.fd').exists())
  payload.unlink();payload.symlink_to(self.prepared/'kernel.elf')
  with self.assertRaises(OSError):command(r,self.prepared,self.disk,headless=True)
 def test_efi_limit_remains_32_mib_and_prebuilt_lookup_cannot_prepare(self):
  r=self.recipe()
  with patch('device_support.pc.verify_image',return_value={'sha256':hashlib.sha256((self.prepared/'kernel.elf').read_bytes()).hexdigest()}),patch('device_support.pc.prepared_path',return_value=self.prepared),patch('device_support.pc.prepare',side_effect=AssertionError('prebuilt lookup cannot sign/build')):
   self.assertEqual(existing_prepared(r,self.prepared/'kernel.elf'),self.prepared)
  with self.loader.open('r+b')as stream:stream.truncate(32*1024*1024+1)
  with self.assertRaises(ValueError):command(r,self.prepared,self.disk,headless=True)
 def test_usb_replay_preserves_v1_and_requires_v2_load_equivalence(self):
  from smoke_pc_usb import replay_bundle
  from device_support import pc_payload
  self.recipe();signature=self.prepared/'signature';signature.mkdir();(signature/'kernel.pub').write_bytes(bytes(1952));(signature/'kernel.sig').write_bytes(bytes(3309))
  path=self.prepared/'manifest.json';record=json.loads(path.read_bytes());record.update(physical_installation_admitted=False,kernel_signature_enforced_by_loader=True,signer_scope='disposable-qemu-fixture',public_key_sha256=hashlib.sha256(bytes(1952)).hexdigest(),kernel_signature_sha256=hashlib.sha256(bytes(3309)).hexdigest());path.write_text(json.dumps(record))
  self.assertEqual(replay_bundle(self.prepared),self.prepared)
  (self.prepared/'kernel.boot.elf').write_bytes(b'public payload');(self.prepared/'kernel-payload.json').write_bytes(b'{}\n')
  record.update(schema=2,boot_payload=pc_payload.descriptor((self.prepared/'kernel.elf').read_bytes(),b'public payload',b'{}\n'));path.write_text(json.dumps(record))
  with patch.object(pc_payload,'verify')as comparison:
   self.assertEqual(replay_bundle(self.prepared),self.prepared);comparison.assert_called_once_with(self.prepared,record['boot_payload'])
  with patch.object(pc_payload,'verify',side_effect=ValueError('changed load bytes')),self.assertRaises(ValueError):replay_bundle(self.prepared)
  record['physical_installation_admitted']=True;path.write_text(json.dumps(record))
  with self.assertRaises(ValueError):replay_bundle(self.prepared)
 def test_firmware_variable_store_cannot_alias_another_disk(self):
  r=self.recipe();(self.prepared/'OVMF_VARS.secboot.fd').symlink_to(self.disk)
  with self.assertRaises(ValueError):command(r,self.prepared,self.disk,headless=True)
 def test_firmware_variable_store_rejects_hardlinks_and_wrong_extents(self):
  r=self.recipe();variables=self.prepared/'OVMF_VARS.secboot.fd';variables.write_bytes((self.ovmf/'OVMF_VARS_4M.fd').read_bytes());os.link(variables,self.root/'alias')
  with self.assertRaises(ValueError):command(r,self.prepared,self.disk,headless=True)
  (self.root/'alias').unlink();variables.write_bytes(b'wrong size')
  with self.assertRaises(ValueError):command(r,self.prepared,self.disk,headless=True)
 def test_parent_alias_is_rejected_without_writing_the_external_directory(self):
  r=self.recipe();link=self.root/'prepared-alias';link.symlink_to(self.prepared,target_is_directory=True)
  with self.assertRaises(ValueError):command(r,link,self.disk,headless=True)
  self.assertFalse((self.prepared/'OVMF_VARS.secboot.fd').exists())
 def test_architecture_admission_never_turns_a_linux_inventory_into_a_bsp(self):
  from device_support.discovery.pc import port_plan
  d={'architecture':'x86_64','firmware':{'present':True},'memory':{'claimed_bytes':512*1024*1024},'dma':{'groups_observed':4},'pci':[],'description_sha256':'0'*64}
  p=port_plan(d);self.assertFalse(p['installation_ready']);self.assertFalse(p['automatic_flash_available']);self.assertFalse(p['native_kernel_available']);self.assertEqual(p['reference_targets'],['qemu-x86-64-uefi'])
 def test_fragmented_fault_diagnosis_is_collected_before_guest_retirement(self):
  from types import SimpleNamespace
  from smoke_pc import Guest
  clock=[0.0];fragments=[b'FAULT esr=0x',b'000e',b' complete diagnosis\n'];output=bytearray();calls=[]
  def drain(seconds=.1):
   calls.append(seconds);clock[0]+=.5
   if fragments:output.extend(fragments.pop(0))
  guest=SimpleNamespace(output=output,drain=drain,process=SimpleNamespace(poll=lambda:None))
  with patch('smoke_pc.time.monotonic',lambda:clock[0]):
   with self.assertRaisesRegex(AssertionError,'complete diagnosis'):Guest.wait(guest,'unreachable',90)
  self.assertLessEqual(clock[0],3.5);self.assertLessEqual(len(calls),7)
if __name__=='__main__':unittest.main()
