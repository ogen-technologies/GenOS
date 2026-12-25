import struct
from pathlib import Path
import tempfile
import unittest
from device_support import supervised_image as image


class SupervisedImage(unittest.TestCase):
    def elf(self):
        data=bytearray(4160)
        data[:7]=b'\x7fELF\x02\x01\x01'
        struct.pack_into('<HHIQQQIHHHHHH',data,16,2,183,1,0x1000,64,128,0,64,56,1,64,4,0)
        struct.pack_into('<II6Q',data,64,1,4,4096,0x1000,0x1000,64,64,4096)
        names=b'\0'+image.SYMBOL+b'\0'
        data[512:512+len(names)]=names
        struct.pack_into('<II4QII2Q',data,192,0,3,0,0,512,len(names),0,0,1,0)
        struct.pack_into('<II4QII2Q',data,256,0,2,0,0,1024,24,1,0,8,24)
        struct.pack_into('<II4QII2Q',data,320,0,1,2,0x1000,4096,64,0,0,1,0)
        struct.pack_into('<IBBHQQ',data,1024,1,0x11,0,3,0x1000,64)
        data[4096:]=image.policy('permanent')
        return data

    def test_only_launch_mode_bytes_change_in_each_qualified_variant(self):
        raw=b'code-prefix'+image.policy('permanent')+b'code-suffix'
        for mode in ('qualification','boot-fault','closure'):
            changed=image.switch(raw,11,'permanent',mode)
            proof=image.pair(raw,changed,11,mode)
            self.assertEqual(proof['changed_bytes'],[29,30])
            self.assertTrue(proof['executable_bytes_identical'])
            self.assertFalse(proof['installation_admitted'])
            for at in (0,10,31,len(raw)-1):
                bad=bytearray(changed);bad[at]^=1
                with self.assertRaises(ValueError):image.pair(raw,bytes(bad),11,mode)
        for mode in ('unknown',None,True):
            with self.assertRaises(ValueError):image.policy(mode)

    def test_elf_object_is_unique_read_only_non_executable_and_file_backed(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/'release.elf';original=self.elf();path.write_bytes(original)
            for mode in ('permanent','qualification','boot-fault','closure'):
                self.assertEqual(image.elf_policy(path,image.policy(mode),0x1000),0)
            for flags in (5,6,7):
                bad=bytearray(original);struct.pack_into('<I',bad,68,flags);path.write_bytes(bad)
                with self.assertRaises(ValueError):image.elf_policy(path,image.policy('permanent'),0x1000)
            path.write_bytes(original)
            for offset,value in ((1024+16,63),(1024+8,0x1001)):
                bad=bytearray(original);struct.pack_into('<Q',bad,offset,value);path.write_bytes(bad)
                with self.assertRaises(ValueError):image.elf_policy(path,image.policy('permanent'),0x1000)
            bad=bytearray(original);struct.pack_into('<Q',bad,256+32,48)
            bad[1048:1072]=bad[1024:1048];path.write_bytes(bad)
            with self.assertRaises(ValueError):image.elf_policy(path,image.policy('permanent'),0x1000)

    def test_unrelated_payload_change_and_noncanonical_policy_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/'release.elf';path.write_bytes(self.elf())
            for at in (0,20,28,63):
                bad=bytearray(image.policy('qualification'));bad[at]^=1
                with self.assertRaises(ValueError):image.elf_policy(path,bytes(bad),0x1000)
