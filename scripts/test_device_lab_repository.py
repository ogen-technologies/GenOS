"""Private bounded records and images must survive interrupted/repeated use."""
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from device_support import lab_repository as repo, lab_images as images


class Repository(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name)

    def test_atomic_immutable_records_and_explicit_replacement(self):
        path=repo.save(self.root,'state/sample.json',{'value':1})
        self.assertEqual(path.stat().st_mode&0o777,0o600)
        ref=repo.reference(self.root,path)
        with self.assertRaises(FileExistsError):repo.save(self.root,path,{'value':2})
        self.assertEqual(repo.verify_reference(self.root,ref),path)
        repo.save(self.root,path,{'value':2},replace=True)
        with self.assertRaises(ValueError):repo.verify_reference(self.root,ref)
        self.assertFalse(list(path.parent.glob('.record-*')))

    def test_foreign_symlink_fifo_and_oversized_inputs_fail(self):
        p=self.root/'record';p.write_bytes(b'x'*10)
        (self.root/'link').symlink_to(p)
        (self.root/'parent').symlink_to(self.root,target_is_directory=True)
        for name in ('../outside','/etc/passwd','link','parent/record'):
            with self.assertRaises(ValueError):repo.reference(self.root,name)
        with self.assertRaises(ValueError):repo.object_at(self.root,p,5)
        os.mkfifo(self.root/'pipe')
        with self.assertRaises(ValueError):repo.object_at(self.root,'pipe')
        with self.assertRaises(ValueError):
            with repo.locked(self.root,'pipe'):pass

    def test_same_repository_lock_excludes_another_operation(self):
        with repo.locked(self.root,'lock'):
            with self.assertRaises(RuntimeError):
                with repo.locked(self.root,'lock'):pass
        with repo.locked(self.root,'lock'):pass


class ImageLibrary(unittest.TestCase):
    setUp=Repository.setUp
    def descriptor(self,device='future-tablet',variant='default',unit=None):
        image=self.root/'build.img';image.write_bytes(b'exact-image')
        source=repo.save(self.root,'source.json',{'schema':1},replace=True)
        ref=repo.reference(self.root,image)
        return {'device':device,'variant':variant,'purpose':'diagnostic' if unit else 'os-build',
                'unit_sha256':unit,'image':ref,'metadata':{'sha256':ref['sha256']},
                'source':repo.reference(self.root,source),'os_version':None}

    def test_deduplicates_across_boards_without_hardlinking_mutable_builds(self):
        d=self.descriptor();first=images.register(self.root,d)
        self.assertEqual(first,images.register(self.root,d))
        second=images.register(self.root,{**d,'device':'future-phone'})
        records=[images.verify(self.root,device,path.stem) for device,path in
                 [('future-tablet',first),('future-phone',second)]]
        self.assertEqual(records[0]['blob'],records[1]['blob'])
        self.assertEqual(len(list((self.root/'state/image-library/blobs').iterdir())),1)
        (self.root/'build.img').write_bytes(b'new-build')
        self.assertTrue(images.verify(self.root,'future-tablet',first.stem)['integrity_verified'])
        self.assertFalse(records[0]['deployment_authorized'])

    def test_unit_scope_corruption_and_budget_are_not_silently_ignored(self):
        unit='a'*64;d=self.descriptor(unit=unit);path=images.register(self.root,d)
        self.assertEqual(images.listing(self.root,'future-tablet','b'*64),[])
        with self.assertRaises(ValueError):images.verify(self.root,'future-tablet',path.stem,unit='b'*64)
        record=images.verify(self.root,'future-tablet',path.stem,unit=unit)
        blob=self.root/record['blob'];blob.chmod(0o600);blob.write_bytes(b'corrupt')
        with self.assertRaises(ValueError):images.verify(self.root,'future-tablet',path.stem)
        d=self.descriptor(variant='another')
        with patch.object(images,'MAX_ENTRIES',1):
            with self.assertRaisesRegex(ValueError,'budget'):images.register(self.root,d)

    def test_rejects_changed_source_incomplete_metadata_and_unbound_diagnostic(self):
        d=self.descriptor()
        for alter in ({'unit_sha256':None,'purpose':'diagnostic'}, {'variant':'../escape'},
                      {'metadata':{'sha256':'f'*64}}):
            with self.subTest(alter=alter),self.assertRaises(ValueError):images.register(self.root,{**d,**alter})
        (self.root/'build.img').write_bytes(b'changed')
        with self.assertRaises(ValueError):images.register(self.root,d)

    def test_repeated_preparation_is_one_image_with_distinct_provenance(self):
        d=self.descriptor();first=images.register(self.root,d)
        another=repo.save(self.root,'new-source.json',{'schema':1,'revision':2})
        second=images.register(self.root,{**d,'source':repo.reference(self.root,another)})
        self.assertNotEqual(first,second)
        rows=images.listing(self.root,'future-tablet')
        self.assertEqual(len(rows),1)
        self.assertEqual(set(rows[0]['related_manifests']),{first.stem,second.stem})

    def test_no_automatic_deletion_or_disk_growth_when_space_is_insufficient(self):
        d=self.descriptor()
        with patch.object(images.shutil,'disk_usage',return_value=type('Usage',(),{'free':1})()):
            with self.assertRaisesRegex(ValueError,'disk budget'):images.register(self.root,d)
        self.assertEqual(list((self.root/'state/image-library/blobs').iterdir()),[])

    def test_malformed_manifest_reports_an_error_without_dereferencing_paths(self):
        d=self.descriptor();path=images.register(self.root,d)
        record=repo.object_at(self.root,path)
        record['descriptor']=[];repo.save(self.root,path,record,replace=True)
        with self.assertRaisesRegex(ValueError,'Malformed'):images.listing(self.root,'future-tablet')
