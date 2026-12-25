import hashlib,json,shutil,tempfile,unittest
from pathlib import Path
from device_support import pc_qualification as q
from device_support.catalog import ROOT,load
class Status(unittest.TestCase):
 def setUp(self):
  self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup);self.root=Path(self.tmp.name)
  d=load('qemu-x86-64-uefi')
  sources={d.manifest,d.kernel.source,d.kernel.linker,d.kernel.entry,*d.kernel.extra_sources,*[ROOT/s for s,_ in q.DRIVERS.values()]}
  for source in sources:
   dest=self.root/source.relative_to(ROOT);dest.parent.mkdir(parents=True,exist_ok=True);shutil.copyfile(source,dest)
  self.image=self.root/'target/frozen.elf';self.image.parent.mkdir();self.image.write_bytes(b'explicit virtual fixture')
  self.proof=self.root/'artifacts/ecosystem-next/pc-proofs/native.json';self.proof.parent.mkdir(parents=True)
 def proof_for(self,**kw):
  value={'schema':1,'kind':'ogen-pc-qemu-proof','scope':'virtual-reference','passed':True,'native_sources_sha256':q.source_identity(root=self.root),'bsp_sha256':load('qemu-x86-64-uefi',root=self.root).fingerprint(),'image':{'path':'target/frozen.elf','sha256':hashlib.sha256(self.image.read_bytes()).hexdigest()},'cases':['qemu-boot'],'physical_installation_admitted':True,**kw};self.proof.write_text(json.dumps(value));return value
 def test_observation_code_and_virtual_proof_are_distinct_from_physical_admission(self):
  state=q.status(root=self.root);self.assertFalse(any(c['qualified_virtual']for c in state['capabilities']));self.assertTrue(all(c['implemented']for c in state['capabilities']))
  self.proof_for();state=q.status(root=self.root);self.assertTrue(next(c for c in state['capabilities']if c['id']=='uefi-kernel')['qualified_virtual']);self.assertFalse(state['physical_installation_admitted']);self.assertFalse(any(c['qualified_physical']or c['installable_physical']for c in state['capabilities']))
 def test_stale_binary_or_bsp_invalidates_every_prior_virtual_result(self):
  self.proof_for();self.image.write_bytes(b'replacement');self.assertFalse(any(c['qualified_virtual']for c in q.status(root=self.root)['capabilities']))
  self.proof_for();(self.root/'devices/qemu-x86-64-uefi/bsp.rs').write_bytes(b'changed BSP');self.assertFalse(any(c['qualified_virtual']for c in q.status(root=self.root)['capabilities']))
  self.proof_for();(self.root/'kernel/src/drivers/pc/e1000e.rs').write_bytes(b'changed native implementation');self.assertFalse(any(c['qualified_virtual']for c in q.status(root=self.root)['capabilities']))
 def test_failed_foreign_or_symlinked_proof_cannot_grant_status(self):
  for field,value in [('passed',False),('scope','physical-hardware'),('kind','unknown')]:
   self.proof_for(**{field:value});self.assertFalse(any(c['qualified_virtual']for c in q.status(root=self.root)['capabilities']))
  value=self.proof_for();self.image.unlink();self.image.symlink_to('/etc/passwd');self.proof.write_text(json.dumps(value));self.assertFalse(any(c['qualified_virtual']for c in q.status(root=self.root)['capabilities']))
if __name__=='__main__':unittest.main()
