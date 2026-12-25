#!/usr/bin/env python3
"""Real VirGL failure -> verified reset -> locked VirtIO 2D CPU presentation."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from build_kernel import build
from graphics_backend import resolve_graphics
from smoke import Guest, ARTIFACTS
from scanout_capture import capture
from smoke_apps import PASSWORD, tool, unlock
from smoke_lock import password

def run(gic, secure=False):
    _, node, _ = resolve_graphics('virgl')
    elf = build(gic, screen='480x800')
    label = f'gpu-recovery-gic{gic}' + ('-vault' if secure else '')
    guest = Guest(elf, label, gic, graphics='virgl', rendernode=node, scanout=True)
    try:
        if secure: unlock(guest)
        else:
            guest.wait('BOOT_READY', 30); guest.send('unlock', 'OK')
        guest.send('ui apps', 'UI: Applications'); time.sleep(.3)
        guest.screenshot(label+'-gpu')
        guest.send('ui gpu-fault', 'GPU_FAULT_INJECTED')
        guest.wait('GRAPHICS_RECOVERED: CPU / locked / DMA stopped', 10)
        assert b'locked=true' in guest.status(), guest.output[-2000:]
        time.sleep(1)
        guest.send('ui stats', 'UI_STATS')
        # Read actual display scanout, not the private GPU capture buffer.
        capture(guest, label+'-locked')
        if secure:
            guest.send('unlock', 'SECURE SESSION')
            assert b'locked=true' in guest.status()
            guest.swipe((240,680),(240,530))
            password(guest)
            guest.wait('VAULT: unlocked / registry restored', 55)
            assert b'locked=false' in guest.status()
        else: guest.send('unlock', 'OK')
        guest.send('ui apps', 'UI: Applications'); time.sleep(.4)
        capture(guest, label+'-cpu')
        guest.send('ui stats', 'UI_STATS')
        assert b'backend=cpu-recovery' in guest.output
        guest.key('f12', 'DEVICE_SCREEN: Off'); time.sleep(.3)
        capture(guest, label+'-off', expect_blank=True)
        guest.key('f12', 'DEVICE_SCREEN: Locked'); time.sleep(.3)
        capture(guest, label+'-wake')
        assert guest.output.count(b'GRAPHICS_FAILED:') == 1
        assert b'KERNEL PANIC' not in guest.output
        ARTIFACTS.joinpath(label+'.json').write_text(json.dumps({'schema':1,'passed':True,
            'gic':gic,'verified_reset':True,'cpu_scanout_observed':True,'lock_preserved':True,
            'sleep_black':True,'tablet_tested':False,'encrypted_vault':secure},indent=2)+'\n')
        print(f'PASS GIC{gic}: VirGL fault, verified reset, locked CPU scanout, unlock/sleep/wake')
    finally: guest.close()

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic',type=int,choices=(2,3),default=3)
    parser.add_argument('--secure',action='store_true')
    args=parser.parse_args()
    if os.environ.get('GEN_OS_DISK'): parser.error('Disposable guest only: unset GEN_OS_DISK')
    if args.secure:
        subprocess.run(['cargo','build','--locked','--offline','-p','gen-app-tool'],check=True)
        with tempfile.TemporaryDirectory(prefix='ogen-gpu-recovery-') as temp:
            disk=Path(temp)/'system.img'
            tool('provision',disk,Path(temp)/'recovery',secret=PASSWORD)
            os.environ['GEN_OS_DISK']=str(disk)
            try: run(args.gic, True)
            finally: os.environ.pop('GEN_OS_DISK',None)
    else: run(args.gic)
