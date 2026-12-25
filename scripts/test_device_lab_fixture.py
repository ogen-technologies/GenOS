"""A diagnostic file protocol cannot become an unbounded raw-volume grant."""
import os
import struct
import unittest
import zlib

from device_support import lab_fixture as fixture

TOKEN='42'*16


def packet():
    raw=bytearray(128);raw[:8]=b'OGFIXT01';raw[104:120]=bytes.fromhex(TOKEN)
    for at,value in ((8,16384),(16,os.makedev(259,1)),(24,42),(40,0x80010),(48,0xef53),(56,4096),(80,4096*100),(88,16384)):
        struct.pack_into('<Q',raw,at,value)
    for at,value in ((32,0x8000|0o600),(64,1),(68,1),(96,1),(100,40)):
        struct.pack_into('<I',raw,at,value)
    return raw


def plan():
    raw=bytearray(104);raw[:8]=b'OGFIXP01'
    struct.pack_into('<4Q4I',raw,8,61071360,15630336,884736,15904768,32,8,1,0xce949110)
    data=fixture.initial(TOKEN)
    struct.pack_into('<2I',raw,56,zlib.crc32(data[4096:4608]),zlib.crc32(data[4608:5120]))
    raw[64:80]=bytes.fromhex(TOKEN);raw[80:96]=bytes([0xa5])*16
    struct.pack_into('<I',raw,96,33);struct.pack_into('<I',raw,100,zlib.crc32(raw[:100]))
    return raw


class FixtureProtocol(unittest.TestCase):
    def test_metadata_blocks_are_distinct_from_the_single_file_data_extent(self):
        value=fixture.decode(packet(),TOKEN)
        self.assertEqual(value['allocated_sectors'],40)
        self.assertEqual(value['extent_bytes']//512,32)
        self.assertEqual(value['physical'],409600)
        for at,fmt,value in ((68,'I',2),(96,'I',0x2001),(96,'I',0x801),(96,'I',0x81),
                             (40,'Q',0x80810),(32,'I',0x8000|0o666),(80,'Q',123),(88,'Q',8192)):
            raw=packet();struct.pack_into('<'+fmt,raw,at,value)
            with self.assertRaises(ValueError):fixture.decode(raw,TOKEN)

    def test_invalid_helper_or_nonce_never_produces_a_mapping(self):
        for data in (packet()[:-1],packet()+b'x',b'garbage'):
            with self.assertRaises(ValueError):fixture.decode(data,TOKEN)
        for token in ('00','42'*17,'AB'*16,'00'*16+'$()'):
            with self.assertRaises(ValueError):fixture.initial(token)
        raw=bytearray(128);raw[:8]=b'OGFIXERR';struct.pack_into('<Qq',raw,8,10,-22)
        with self.assertRaisesRegex(ValueError,'stage 10'):fixture.decode(raw,TOKEN)

    def test_reset_marker_changes_only_the_second_reserved_sector(self):
        before=fixture.initial(TOKEN);after=fixture.expected_after_reset(TOKEN)
        self.assertEqual(before[:4608],after[:4608]);self.assertEqual(before[5120:],after[5120:])
        self.assertTrue(all(a^b==0x3c for a,b in zip(before[4608:5120],after[4608:5120])))

    def test_plan_rejects_geometry_tampering_even_if_checksum_is_recomputed(self):
        value=fixture.decode_plan(plan());self.assertEqual((value['first'],value['last'],value['max_writes']),(15904776,15904777,3))
        for at,fmt,value in ((8,'Q',1<<32),(16,'Q',2**64-8),(32,'Q',15630336),
                             (32,'Q',16515064),(40,'I',128),(44,'I',0),(48,'I',65536),(96,'I',129)):
            raw=plan();struct.pack_into('<'+fmt,raw,at,value);struct.pack_into('<I',raw,100,zlib.crc32(raw[:100]))
            with self.assertRaises(ValueError):fixture.decode_plan(raw)
        raw=plan();raw[64]^=1;struct.pack_into('<I',raw,100,zlib.crc32(raw[:100]))
        with self.assertRaises(ValueError):fixture.decode_plan(raw)


if __name__=='__main__':unittest.main()
