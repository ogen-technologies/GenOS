from pathlib import Path
import sys
import unittest
from types import SimpleNamespace
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
import usb_boot_policy as policy

class Journal:
    def __init__(self):self.data={'phase':'held'};self.events=[]
    def event(self,phase,**kwargs):self.data.update(phase=phase,**kwargs);self.events.append(dict(self.data))
class Transport:
    def __init__(self,j,original='1'):self.j=j;self.value=original;self.commands=[];self.lost=False
    def getvar(self,key):assert key=='off-mode-charge';return self.value
    def run(self,args,timeout):
        assert self.j.data['usb_boot_policy']['pending'];assert timeout==10
        self.commands.append(args);self.value=args[-1]
        if self.lost:self.lost=False;raise RuntimeError('lost reply after environment change')
        return SimpleNamespace(stdout='OKAY',stderr='',returncode=0)

class BootPolicy(unittest.TestCase):
    def test_intent_precedes_change_and_original_policy_returns(self):
        j=Journal();t=Transport(j);policy.acquire(j,t);self.assertEqual(t.value,'0')
        self.assertTrue(j.events[0]['usb_boot_policy']['pending'])
        self.assertFalse(j.events[0]['usb_boot_policy']['set_acknowledged'])
        with self.assertRaises(ValueError):policy.acquire(j,t)
        policy.restore(j,t);self.assertEqual(t.value,'1');self.assertFalse(j.data['usb_boot_policy']['pending'])
        policy.restore(j,t);self.assertEqual(len(t.commands),2)
    def test_uncertain_acknowledgement_is_restored_without_repeating_change(self):
        j=Journal();t=Transport(j);t.lost=True
        with self.assertRaises(RuntimeError):policy.acquire(j,t)
        self.assertTrue(j.data['usb_boot_policy']['pending']);policy.restore(j,t)
        self.assertEqual([c[-1]for c in t.commands],['0','1']);self.assertEqual(t.value,'1')
    def test_already_disabled_or_invalid_policy_never_writes_unnecessarily(self):
        j=Journal();t=Transport(j,'0');policy.acquire(j,t);policy.restore(j,t);self.assertEqual(t.commands,[])
        t.value='unknown'
        with self.assertRaises(ValueError):policy.acquire(j,t)
        self.assertEqual(t.commands,[])

if __name__=='__main__':unittest.main()
