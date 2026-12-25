from pathlib import Path
import struct
import sys
import unittest
import zlib

sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
sys.path.insert(0,str(Path(__file__).resolve().parents[4]/'scripts'))
import usb_wire_check


class UsbWire(unittest.TestCase):
    def test_decoder_checks_full_ring_contents_capacity_and_integrity(self):
        capacity=144
        lines=['OGEN_BOOT_V1 id=00050001 stage=00000001 a=4242424242424242 b=4242424242424242']
        lines += [f'OGEN_BOOT_V1 id=00050001 stage={0x400+i:08x} a={i:016x} b={i^0xffffffffffffffff:016x}' for i in range(1,capacity)]
        def wire(records):
            text=('\n'.join(records)+'\n').encode()
            body=struct.pack('<III',0x43474244,len(text),len(text))+text
            return b'OGENLAB1'+struct.pack('<II',len(body),zlib.crc32(body))+bytes.fromhex(usb_wire_check.SESSION)+body
        valid=wire(lines)
        self.assertEqual(usb_wire_check.decode(valid,capacity)['records'],capacity)
        for data,size in ((valid,128),(valid,True),(valid[:-1],capacity),
                          (wire(lines[:-1]+[lines[-2]]),capacity),(wire(lines[1:]),capacity)):
            with self.subTest(size=size),self.assertRaises(ValueError):
                usb_wire_check.decode(data,size)
