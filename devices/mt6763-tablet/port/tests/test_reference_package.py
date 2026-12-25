"""Independent ephemeral test key; no hardware or downloaded reference is needed."""
from contextlib import ExitStack
import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import reference_package as package


class SignedReferencePackage(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(); cls.addClassCleanup(cls.tmp.cleanup)
        cls.root = Path(cls.tmp.name)
        base = cls.root/'.tools/t40-analysis'; (base/'recovery-reference').mkdir(parents=True)
        cls.cert = base/'recovery-public-testkey.x509.pem'
        cls.private = base/'recovery-reference/testkey.pk8'
        pem = cls.root/'ephemeral-test-only.pem'
        def openssl(*args):
            return subprocess.run(['openssl',*map(str,args)],check=True,capture_output=True,timeout=30).stdout
        openssl('req','-new','-newkey','rsa:2048','-pkeyopt','rsa_keygen_pubexp:3','-nodes','-x509',
                '-days','1','-subj','/CN=OGEN-TEST-ONLY','-keyout',pem,'-out',cls.cert)
        openssl('pkcs8','-topk8','-nocrypt','-in',pem,'-outform','DER','-out',cls.private)
        modulus = openssl('rsa','-in',pem,'-noout','-modulus').decode().strip().split('=')[1]
        cls.key = int(modulus,16),3

    def setUp(self):
        self.stack = ExitStack(); self.addCleanup(self.stack.close)
        for owner,name,value in ((package.port,'ROOT',self.root),
                (package,'CERT_SHA',hashlib.sha256(self.cert.read_bytes()).hexdigest()),
                (package,'PUBLIC_TEST_KEY_SHA',hashlib.sha256(self.private.read_bytes()).hexdigest())):
            self.stack.enter_context(patch.object(owner,name,value))
        self.stack.enter_context(patch.object(package.reference_scatter,'content',return_value=b'boot 0x630000\n'))

    def test_exact_payload_and_manifest_round_trip_with_actual_rsa_signature(self):
        binary = bytes(range(256))*4; manifest={'session':'ab'*16,'collector_storage_write_allowed':False}
        signed = package.build(binary,manifest,self.key)
        self.assertEqual(package.verify(signed,self.key),(binary,manifest))
        # Replacing either content or signature must fail independently of ZIP CRCs.
        for position in (64,len(signed)-20,len(signed)-1):
            altered=bytearray(signed);altered[position]^=1
            with self.subTest(position=position),self.assertRaises(ValueError):
                package.verify(bytes(altered),self.key)
        with self.assertRaises(ValueError): package.verify(signed,(self.key[0]-2,3))

    def test_correct_signature_does_not_allow_additional_or_traversal_entries(self):
        with patch.object(package,'BINARY','../update-binary'):
            signed=package.build(b'collector',{'schema':1},self.key)
        with self.assertRaisesRegex(ValueError,'Only the collector'):
            package.verify(signed,self.key)

    def test_manifest_must_be_an_object(self):
        with self.assertRaisesRegex(ValueError,'manifest object'):
            package.build(b'collector',[],self.key)

    def test_correct_signature_does_not_allow_changed_partition_metadata(self):
        with patch.object(package.reference_scatter,'content',return_value=b'boot 0x640000\n'):
            signed=package.build(b'collector',{'schema':1},self.key)
        with self.assertRaisesRegex(ValueError,'comparison metadata changed'):
            package.verify(signed,self.key)

    def test_bounded_der_and_footer_reject_truncations_without_index_errors(self):
        signed=package.build(b'collector',{'schema':1},self.key)
        for cut in (0,1,5,22,len(signed)-1,len(signed)-6):
            with self.subTest(cut=cut),self.assertRaises(ValueError): package.verify(signed[:cut],self.key)
        for malformed in (b'',b'\x30',b'\x30\x84\x01',b'\x30\x00',b'\x30\x80',b'\x30\x03\x02'):
            with self.subTest(der=malformed),self.assertRaises(ValueError): package.signature_bytes(malformed)

    def test_changed_local_signing_material_is_refused_before_openssl(self):
        with patch.object(package,'PUBLIC_TEST_KEY_SHA','00'*32),patch.object(package.subprocess,'run') as process:
            with self.assertRaisesRegex(ValueError,'Reference input changed'):
                package.build(b'collector',{'schema':1},self.key)
            process.assert_not_called()


if __name__=='__main__': unittest.main()
