#!/usr/bin/env python3
"""Real UI profile changes, encrypted persistence and sleep on disposable QEMU."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from build_kernel import build
from display_profiles import resolve
from qemu_common import ROOT
from smoke import Guest,GuestUi,ARTIFACTS
from smoke_apps import tool,unlock,PASSWORD

def wait_profile(guest,mode):
    end=time.monotonic()+8
    while time.monotonic()<end:
        state=guest.desktop()
        if ('graphics='+mode).encode()in state:return state
        time.sleep(.05)
    raise AssertionError('Profile persistence did not acknowledge '+mode+': '+repr(state))

def run(gic):
    elf=build(gic,screen='480x800',lint=True)
    elf=build(gic,screen='480x800')
    subprocess.run(['cargo','build','--offline','--locked','-p','gen-app-tool'],cwd=ROOT,check=True)
    with tempfile.TemporaryDirectory(prefix='ogen-profile-modes-')as temp:
        disk=Path(temp)/'system.img';tool('provision',disk,Path(temp)/'recovery',secret=PASSWORD)
        os.environ['GEN_OS_DISK']=str(disk);guest=None
        try:
            guest=Guest(elf,'graphics-profiles',gic);unlock(guest)
            ui=GuestUi(guest,resolve('480x800'))
            assert b'graphics=Maximum'in guest.desktop()
            guest.send('ui settings','UI: Settings');time.sleep(.4)
            ui.click(180,434);time.sleep(.4)
            for mode,x in [('Balanced',240),('Low',376),('Maximum',104),('Low',376)]:
                ui.click(x,310)
                state=wait_profile(guest,mode)
                assert b'accessibility_motion=false'in state
                assert (b'motion=true'in state)==(mode=='Low')
                guest.screenshot('graphics-profile-'+mode.lower(),ui.dimensions)
            guest.key('f12','DEVICE_SCREEN: Off');time.sleep(.2)
            guest.screenshot('graphics-profile-low-off',ui.dimensions,expect_blank=True)
            guest.close();guest=None
            guest=Guest(elf,'graphics-profile-reboot',gic)
            guest.wait('BOOT_READY',30)
            wait_profile(guest,'Low')  # The storage service projects hints after BOOT_READY.
            guest.cursor=0;unlock(guest)
            state=wait_profile(guest,'Low')
            assert b'motion=true'in state and b'accessibility_motion=false'in state
            assert b'locked=false'in guest.status()
            for failure in (b'KERNEL PANIC',b'GRAPHICS_FAILED',b'UNHANDLED EXCEPTION'):assert failure not in guest.output
            ARTIFACTS.mkdir(exist_ok=True)
            (ARTIFACTS/f'graphics-profiles-gic{gic}.json').write_text(json.dumps({'schema':1,'passed':True,
                'kind':'qemu-graphics-profiles','gic':gic,'profiles':['Maximum','Balanced','Low'],
                'native_hardware_measured':False,'encrypted_persistence_verified':True,'low_sleep_verified':True,
                'accessibility_preference_preserved':True},indent=2)+'\n')
            print('PASS: all three profiles via real UI, durable Gen-Cypher settings, low-motion sleep and reboot',flush=True)
        finally:
            if guest:guest.close()
            os.environ.pop('GEN_OS_DISK',None)

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--gic',type=int,choices=[2,3],default=3)
    if os.environ.get('GEN_OS_DISK'):p.error('unset GEN_OS_DISK: disposable test disks only')
    run(p.parse_args().gic)
