import hashlib,json,tempfile,unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from threading import Event
from unittest.mock import patch
from device_support import lab_releases as releases,lab_repository as repo,release_build
from device_support import lab_release_channels as channels


def elf(machine=183):
    image=bytearray(64);image[:7]=b'\x7fELF\x02\x01\x01'
    image[16:18]=(2).to_bytes(2,'little');image[18:20]=machine.to_bytes(2,'little')
    return bytes(image)


class Releases(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup);self.root=Path(self.tmp.name)
        self.image=self.root/'build/image.elf';self.image.parent.mkdir();self.image.write_bytes(elf())
        reference=repo.reference(self.root,self.image)
        self.metadata={'device':'qemu-virt','variant':'gic2','target':'aarch64-unknown-none','format':'elf64-aarch64','sha256':reference['sha256'],'bsp_sha256':'a'*64,'os_version':'0.1.0','features':[]}
        self.image.with_suffix('.json').write_text(json.dumps(self.metadata))
        self.build={ 'schema':1,'kind':'ogen-release-build','scope':'target','device':'qemu-virt','variant':'gic2','os_version':'0.1.0',
            'bsp_sha256':'a'*64,'source_sha256':'b'*64,'configuration_sha256':'c'*64,'toolchain_sha256':'d'*64,'provisioning_abi':1,'image':reference}
        self.provenance=repo.save(self.root,self.image.with_suffix('.provenance.json'),self.build)
        # Signature and manifest validation are separately exercised by the real
        # shared Rust tool. Here isolate archival ownership and immutability.
        mock=patch.object(releases,'native',side_effect=lambda _command,value,**_kw:value);mock.start();self.addCleanup(mock.stop)

    def version(self, sequence):
        self.build['os_version']=self.metadata['os_version']=f'0.{sequence}.0'
        self.image.with_suffix('.json').write_text(json.dumps(self.metadata))
        repo.save(self.root,self.provenance,self.build,replace=True)
        return releases.register(self.provenance,sequence,root=self.root)

    def publication(self, path, version, channel='experimental'):
        root_file=self.root/'public-root.json'
        if not root_file.exists():repo.save_bytes(self.root,root_file,b'{"signed":{},"signatures":[]}')
        pin=repo.reference(self.root,root_file)['sha256']
        bundle=self.root/'bundle.json'
        repo.save(self.root,bundle,{'target':f'{channel}/qemu-virt/gic2'},replace=bundle.exists())
        checkpoint={'root':1,'timestamp':version,'snapshot':version,'targets':version,'observed_time':100+version,
            **{key:hashlib.sha256(f'{key}-{version}'.encode()).hexdigest() for key in channels.HASHES}}
        checked={**releases.inspect(path,root=self.root)['descriptor'],'checkpoint':checkpoint}
        return (path,channel,bundle,root_file,pin),checked

    def test_registration_deduplicates_and_archives_mutable_build_provenance(self):
        record=releases.register(self.provenance,1,root=self.root)
        self.assertEqual(releases.register(self.provenance,1,root=self.root),record)
        self.provenance.write_text('{}');self.image.write_bytes(b'next-build')
        inspected=releases.inspect(record,root=self.root)
        self.assertEqual(inspected['descriptor']['bytes'],len(elf()))
        self.assertEqual(len(list((self.root/'state/image-library/blobs').iterdir())),1)

    def test_unit_images_probe_features_and_replaced_versions_are_rejected(self):
        self.build['scope']='unit';repo.save(self.root,self.provenance,self.build,replace=True)
        with self.assertRaises(ValueError):releases.register(self.provenance,1,root=self.root)
        self.build['scope']='target';repo.save(self.root,self.provenance,self.build,replace=True)
        self.metadata['features']=['update-selftest'];self.image.with_suffix('.json').write_text(json.dumps(self.metadata))
        with self.assertRaises(ValueError):releases.register(self.provenance,1,root=self.root)
        self.metadata['features']=[];self.image.with_suffix('.json').write_text(json.dumps(self.metadata))
        releases.register(self.provenance,1,root=self.root)
        with self.assertRaises(ValueError):releases.register(self.provenance,2,root=self.root)

    def test_interrupted_registration_reuses_exact_archived_records(self):
        save=repo.save
        def interrupted(root,path,value,**kwargs):
            if Path(path).name=='release.json':raise OSError('simulated power loss')
            return save(root,path,value,**kwargs)
        with patch.object(repo,'save',side_effect=interrupted):
            with self.assertRaises(OSError):releases.register(self.provenance,1,root=self.root)
        record=releases.register(self.provenance,1,root=self.root)
        self.assertEqual(releases.inspect(record,root=self.root)['descriptor']['release']['sequence'],1)

    def test_pc_isa_is_versioned_but_fixture_cannot_self_admit_production_promotion(self):
        self.build.update(device='qemu-x86-64-uefi',variant='default',production_efi=True,secure_boot_qualified=True)
        self.image.write_bytes(elf(62));self.build['image']=repo.reference(self.root,self.image)
        self.metadata.update(device='qemu-x86-64-uefi',variant='default',target='x86_64-unknown-none',format='elf64-x86_64',sha256=self.build['image']['sha256'])
        self.image.with_suffix('.json').write_text(json.dumps(self.metadata))
        repo.save(self.root,self.provenance,self.build,replace=True)
        path=releases.register(self.provenance,1,root=self.root)
        record=releases.inspect(path,root=self.root)
        self.assertEqual(record['descriptor']['release']['architecture'],'x86_64')
        self.assertEqual(record['initial_channel'],'experimental')
        for channel in ('candidate','stable'):
            with self.assertRaisesRegex(ValueError,'production EFI bundle'):
                releases.promote(path,channel,self.root/'absent-bundle',self.root/'absent-root','0'*64,root=self.root)
        self.assertFalse((path.parent/'promotions').exists())

    def test_release_rejects_isa_and_format_mixups_even_when_hashes_match(self):
        for field,value in [('target','x86_64-unknown-none'),('format','elf64-x86_64')]:
            previous=self.metadata[field];self.metadata[field]=value
            self.image.with_suffix('.json').write_text(json.dumps(self.metadata))
            with self.assertRaisesRegex(ValueError,'ISA/format'):
                releases.register(self.provenance,1,root=self.root)
            self.metadata[field]=previous
        self.image.write_bytes(elf(62));self.build['image']=repo.reference(self.root,self.image)
        self.metadata['sha256']=self.build['image']['sha256']
        self.image.with_suffix('.json').write_text(json.dumps(self.metadata))
        repo.save(self.root,self.provenance,self.build,replace=True)
        with self.assertRaisesRegex(ValueError,'ISA/format'):
            releases.register(self.provenance,1,root=self.root)

    def test_signed_root_archive_preserves_bytes_and_rejects_replacement(self):
        root=self.root/'root.json';original=b'{"signed":{},"signatures":[]}\n'
        releases.archive(self.root,root,original,128*1024)
        releases.archive(self.root,root,original,128*1024)
        self.assertEqual(root.read_bytes(),original)
        with self.assertRaises(ValueError):releases.archive(self.root,root,b'{}',128*1024)

    def test_public_build_inputs_bind_key_bytes_and_environment_without_paths(self):
        key=self.root/'root';key.write_bytes(b'public-root')
        class Recipe:
            def describe(self):return {'device':'qemu-virt'}
        with patch.dict('os.environ',{'GEN_OS_UPDATE_ROOT':str(key)},clear=True):
            first=release_build.configuration(Recipe())
            self.assertNotIn(str(key),json.dumps(first))
            key.write_bytes(b'replaced-root')
            self.assertNotEqual(first,release_build.configuration(Recipe()))

    def test_vendored_network_code_is_part_of_exact_build_provenance(self):
        from types import SimpleNamespace
        class Recipe:
            device=SimpleNamespace(id='qemu-virt')
            bsp_sha256='a'*64
            def describe(self):return {'device':'qemu-virt'}
        for relative in ('vendor/smoltcp/src/socket/tcp.rs',
                         'vendor/mqtt-protocol-core/src/lib.rs',
                         'vendor/mqtt-protocol-core/Cargo.toml'):
            with self.subTest(source=relative):
                source=self.root/relative
                source.parent.mkdir(parents=True,exist_ok=True)
                source.write_bytes(b'original network implementation')
                with patch.dict('os.environ',{},clear=True),patch.object(
                        release_build.subprocess,'run',return_value=SimpleNamespace(stdout=b'fixed toolchain')):
                    before=release_build.inputs(Recipe(),root=self.root)
                    source.write_bytes(b'changed network implementation')
                    after=release_build.inputs(Recipe(),root=self.root)
                    self.assertNotEqual(before['source_sha256'],after['source_sha256'])
                    self.assertEqual(before['source_count'],after['source_count'])
                    provenance=self.provenance.read_bytes()
                    with self.assertRaisesRegex(ValueError,'inputs changed'):
                        release_build.finish(Recipe(),self.image,before,root=self.root)
                    self.assertEqual(self.provenance.read_bytes(),provenance)

    def test_cloud_trust_and_endpoint_are_part_of_build_identity_without_host_paths(self):
        ca=self.root/'cloud-ca.der';ca.write_bytes(b'public-cloud-ca')
        class Recipe:
            def describe(self):return {'device':'qemu-virt'}
        configured={'GEN_OS_CLOUD_CA':str(ca),'GEN_OS_CLOUD_HOST':'cloud.ogen.test',
                    'GEN_OS_CLOUD_IP':'10.0.2.2','GEN_OS_CLOUD_PORT':'8443'}
        with patch.dict('os.environ',configured,clear=True):
            first=release_build.configuration(Recipe())
            self.assertNotIn(str(ca),json.dumps(first))
            ca.write_bytes(b'replaced-public-cloud-ca')
            self.assertNotEqual(first,release_build.configuration(Recipe()))
            second=release_build.configuration(Recipe())
            with patch.dict('os.environ',{'GEN_OS_CLOUD_HOST':'another.ogen.test'}):
                self.assertNotEqual(second,release_build.configuration(Recipe()))

    def test_optional_inference_binds_capsule_model_and_manifest_bytes(self):
        from types import SimpleNamespace
        from device_support import pc_inference
        image=self.root/'capsule';image.write_bytes(b'public executable fixture')
        image.with_suffix('.json').write_bytes(b'public compiler provenance')
        model=self.root/'model';model.write_bytes(b'public pinned model')
        class Recipe:
            variant=SimpleNamespace(name='inference-preview',features=('native-inference',))
            def describe(self):return {'device':'qemu-x86-64-uefi'}
        with patch.dict('os.environ',{},clear=True),patch.object(pc_inference,'capsule',return_value=image),patch.object(pc_inference,'model',return_value=model):
            first=release_build.configuration(Recipe())
            self.assertNotIn(str(self.root),json.dumps(first))
            self.assertEqual(first['inference_public_inputs']['admission'],'unqualified-optional-profile')
            image.with_suffix('.json').write_bytes(b'changed compiler provenance')
            self.assertNotEqual(first,release_build.configuration(Recipe()))
            second=release_build.configuration(Recipe())
            model.write_bytes(b'changed model')
            self.assertNotEqual(second,release_build.configuration(Recipe()))

    def test_promotion_preserves_exact_root_and_retry_does_not_create_a_new_publication(self):
        path=releases.register(self.provenance,1,root=self.root)
        record=releases.inspect(path,root=self.root)
        root_bytes=b'{"signed":{},"signatures":[]}'
        root_file=repo.save_bytes(self.root,self.root/'public-root.json',root_bytes)
        pin=hashlib.sha256(root_bytes).hexdigest()
        bundle=repo.save(self.root,self.root/'bundle.json',{'target':'experimental/qemu-virt/gic2'})
        checkpoint={'root':1,'timestamp':1,'snapshot':1,'targets':1,'observed_time':100,
            'timestamp_hash':'1'*64,'snapshot_hash':'2'*64,'targets_hash':'3'*64}
        checked={**record['descriptor'],'checkpoint':checkpoint}
        with patch.object(releases,'native',return_value=checked):
            first=releases.promote(path,'experimental',bundle,root_file,pin,root=self.root)
            checkpoint['observed_time']=101
            self.assertEqual(releases.promote(path,'experimental',bundle,root_file,pin,root=self.root),first)
            event=repo.object_at(self.root,first)
            self.assertEqual(repo.verify_reference(self.root,event['root']).read_bytes(),root_bytes)
            repo.save(self.root,bundle,{'target':'stable/qemu-virt/gic2'},replace=True)
            with self.assertRaises(ValueError):releases.promote(path,'stable',bundle,root_file,pin,root=self.root)

    def test_release_sequences_cannot_alias_another_version(self):
        self.version(1)
        self.build['os_version']=self.metadata['os_version']='0.1.1'
        self.image.with_suffix('.json').write_text(json.dumps(self.metadata))
        repo.save(self.root,self.provenance,self.build,replace=True)
        with self.assertRaisesRegex(ValueError,'sequence'):
            releases.register(self.provenance,1,root=self.root)

    def test_channel_checkpoint_survives_switching_release_and_rejects_old_image(self):
        first=self.version(1);second=self.version(2)
        args,checked=self.publication(first,1)
        with patch.object(releases,'native',return_value=checked):
            releases.promote(*args,root=self.root)
        args,next_checked=self.publication(second,2)
        with patch.object(releases,'native',return_value=next_checked) as verify:
            receipt=releases.promote(*args,root=self.root)
            self.assertEqual(verify.call_args.args[1]['checkpoint'],checked['checkpoint'])
        args,old_checked=self.publication(first,3)
        with patch.object(releases,'native',return_value=old_checked) as verify:
            with self.assertRaisesRegex(ValueError,'older'):
                releases.promote(*args,root=self.root)
            verify.assert_not_called()
        projected=channels.projection(self.root,'qemu-virt','gic2')['channels']['experimental']
        self.assertEqual(projected['descriptor']['release']['sequence'],2)
        self.assertEqual(projected['receipt'],repo.reference(self.root,receipt))

    def test_higher_metadata_version_does_not_allow_conflicting_role_hash_or_root(self):
        path=self.version(1);args,checked=self.publication(path,1)
        with patch.object(releases,'native',return_value=checked):releases.promote(*args,root=self.root)
        args,next_checked=self.publication(path,2)
        next_checked['checkpoint']['targets']=1
        with patch.object(releases,'native',return_value=next_checked):
            with self.assertRaisesRegex(ValueError,'same version'):releases.promote(*args,root=self.root)
        other_root=repo.save_bytes(self.root,self.root/'other-root.json',b'{"another":"root"}')
        new_args=(*args[:3],other_root,repo.reference(self.root,other_root)['sha256'])
        with self.assertRaisesRegex(ValueError,'trust root'):releases.promote(*new_args,root=self.root)

    def test_interrupted_promotion_has_one_commit_point_and_retry_is_idempotent(self):
        path=self.version(1);args,checked=self.publication(path,1)
        save=repo.save
        def before_commit(root,path,value,**kwargs):
            if Path(path).parent.name=='promotions':raise OSError('before commit')
            return save(root,path,value,**kwargs)
        with patch.object(releases,'native',return_value=checked),patch.object(repo,'save',side_effect=before_commit):
            with self.assertRaises(OSError):releases.promote(*args,root=self.root)
        self.assertEqual(channels.projection(self.root,'qemu-virt','gic2')['channels'],{})
        def lost_ack(root,path,value,**kwargs):
            result=save(root,path,value,**kwargs)
            if Path(path).parent.name=='promotions':raise OSError('lost acknowledgement after commit')
            return result
        with patch.object(releases,'native',return_value=checked),patch.object(repo,'save',side_effect=lost_ack):
            with self.assertRaises(OSError):releases.promote(*args,root=self.root)
        self.assertEqual(channels.projection(self.root,'qemu-virt','gic2')['channels']['experimental']['descriptor']['release']['sequence'],1)
        with patch.object(releases,'native',return_value=checked):
            retried=releases.promote(*args,root=self.root)
        self.assertEqual(len(list((path.parent/'promotions').glob('*.json'))),1)
        self.assertTrue(retried.is_file())

    def test_concurrent_different_releases_cannot_overwrite_channel_progress(self):
        first=self.version(1);second=self.version(2)
        args,checked=self.publication(first,1)
        next_args,next_checked=self.publication(second,2)
        entered=Event();finish=Event()
        def verifying(*_args,**_kwargs):
            entered.set()
            if not finish.wait(5):raise AssertionError('Test publisher was not released')
            return checked
        with ThreadPoolExecutor(max_workers=1) as executor,patch.object(releases,'native',side_effect=verifying):
            future=executor.submit(releases.promote,*args,root=self.root)
            try:
                self.assertTrue(entered.wait(5))
                with self.assertRaises(RuntimeError):releases.promote(*next_args,root=self.root)
            finally:finish.set()
            future.result(timeout=5)
        with patch.object(releases,'native',return_value=next_checked) as verify:
            releases.promote(*next_args,root=self.root)
            self.assertEqual(verify.call_args.args[1]['checkpoint'],checked['checkpoint'])

    def test_channel_projection_checks_receipts_without_loading_image_payloads(self):
        path=self.version(1);args,checked=self.publication(path,1)
        with patch.object(releases,'native',return_value=checked):receipt=releases.promote(*args,root=self.root)
        record=releases.inspect(path,root=self.root)
        repo.local(self.root,record['blob']).unlink()
        self.assertIn('experimental',channels.projection(self.root,'qemu-virt','gic2')['channels'])
        event=repo.object_at(self.root,receipt)
        repo.local(self.root,event['metadata']['path']).write_text('{}')
        with self.assertRaises(ValueError):channels.projection(self.root,'qemu-virt','gic2')


if __name__=='__main__':unittest.main()
