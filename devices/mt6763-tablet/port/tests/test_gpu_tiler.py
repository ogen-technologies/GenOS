"""Pinned tiler ABI checks are offline and cannot grant hardware authority."""
from pathlib import Path
import sys
import unittest
from xml.etree import ElementTree as ET

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import gpu_descriptors as abi
import gpu_tiler_check as tiler


class TilerAbi(unittest.TestCase):
    def test_checked_workspace_fixture_stays_bound_to_xml(self):
        result=tiler.run()
        self.assertEqual(result['cases'],8)
        self.assertEqual(result['native_staging_bytes'],240)
        self.assertFalse(result['device_mutations'])
        self.assertFalse(result['tiler_submission_qualified'])

    def test_alignment_modifier_does_not_wrap_or_encode_a_rounded_page_count(self):
        tree=ET.fromstring('<root><struct name="H"><field name="Size" size="32" '
                           'start="1:0" type="uint" modifier="align(4096)"/></struct></root>')
        for value,expected in ((0,0),(1,4096),(4095,4096),(4096,4096),
                               (4097,8192),(0xfffff000,0xfffff000)):
            self.assertEqual(abi.pack(tree,'H',{'Size':value}),expected<<32)
        for value in (-1,True,0xfffff001,0xffffffff,1<<32):
            with self.assertRaises(ValueError):abi.pack(tree,'H',{'Size':value})
