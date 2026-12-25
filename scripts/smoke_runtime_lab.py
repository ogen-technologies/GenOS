#!/usr/bin/env python3
"""Actual kernel lifecycle campaign; optional fresh owned store, no network."""
import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import subprocess
import tempfile
from build_kernel import build
from smoke import Guest
from scanout_capture import capture as capture_scanout
from graphics_backend import resolve_graphics
from device_support.catalog import ROOT
from device_support.lab_volume import build_tool

@contextmanager
def disposable_store(enabled):
    if not enabled:
        yield
        return
    tool = build_tool()
    with tempfile.TemporaryDirectory(prefix='runtime-owned-store-',dir=ROOT/'artifacts') as temp:
        path=Path(temp)/'system.img'
        subprocess.run([str(tool),'format',str(path)],check=True)
        os.environ['GEN_OS_DISK']=str(path)
        try:
            yield
        finally:
            os.environ.pop('GEN_OS_DISK',None)

def boot(guest,owned_store,maintenance_stress=False):
    guest.wait('BOOT_READY',30)
    # An attached drive alone does not prove bootstrap mounted it: the BSP
    # normally suppresses storage in runtime-lab. Require its real projection.
    guest.wait('SYSTEM_STATE: FirstRun' if owned_store else 'SYSTEM_STATE: Temporary',30)
    if owned_store:
        assert b'SYSTEM_BOOT: Temporary' not in guest.output
    if maintenance_stress:
        guest.wait('MAINTENANCE_RUNTIME_PASS:',10)

def run(gic,charge_only=False,owned_store=False,seal_failure=False,maintenance_stress=False,graphics='ramfb',render_node=None,maintenance_failure=False):
    backend,node,_=resolve_graphics(graphics,render_node)
    features=['runtime-seal-selftest' if seal_failure else 'runtime-store-selftest' if owned_store else 'runtime-lab']+(['charge-only-selftest'] if charge_only else [])
    if maintenance_stress:features.append('maintenance-selftest')
    if maintenance_failure:features.append('maintenance-failure-selftest')
    build(gic,features=features,screen='480x800',lint=True)
    guest=Guest(build(gic,features=features,screen='480x800'),f'runtime-lab-gic{gic}',gic,allow_reboot=True,graphics=backend,rendernode=node,scanout=backend=='virgl')
    try:
        boot(guest,owned_store,maintenance_stress)
        if maintenance_failure:
            guest.wait('RUNTIME_FAILURE: 9 ',10)
            guest.wait('CHARGE_ONLY: ready / storage closed / display retired',10)
            if backend=='virgl':
                capture_scanout(guest,f'runtime-lab-maintenance-failed-gic{gic}',(480,800),expect_blank=True)
            else:
                guest.screenshot(f'runtime-lab-maintenance-failed-gic{gic}',(480,800),expect_blank=True)
            guest.wait('CHARGE_ONLY_QUALIFICATION: complete',12)
            guest.wait('BOOT_READY',30)
            assert b'RUNTIME_EVENT: 1 ' not in guest.output
            assert b'RUNTIME_EVENT: 2 ' not in guest.output
            assert b'KERNEL PANIC' not in guest.output
            print(f'PASS runtime laboratory GICv{gic}: early maintenance failure closes the real owned store and retires graphics before its public report',flush=True)
            return
        if seal_failure:
            for event in (1,2):
                guest.wait(f'RUNTIME_EVENT: {event} ',15)
            guest.wait('RUNTIME_FAILURE: 7 ',15)
            guest.wait('RUNTIME_SEALED: private service closed / durability unverified',10)
            guest.wait('RUNTIME_QUALIFICATION: retired=false',10)
            assert b'SYSTEM_POWER: prepared' not in guest.output
            assert b'CHARGE_ONLY: ready' not in guest.output
            assert guest.output.count(b'BOOT_READY')==1
            print(f'PASS runtime laboratory GICv{gic}: failed power intent closes the owned service before a negative diagnostic; no durability or reset claim',flush=True)
            return
        for event in (1,2,3):
            guest.wait(f'RUNTIME_EVENT: {event} ',15)
        if charge_only:
            guest.wait('CHARGE_ONLY: ready / storage closed / display retired',10)
            if backend=='virgl':
                capture_scanout(guest,f'runtime-lab-charge-gic{gic}',(480,800),expect_blank=True)
            else:
                guest.screenshot(f'runtime-lab-charge-gic{gic}',(480,800),expect_blank=True)
            guest.wait('CHARGE_ONLY_QUALIFICATION: complete',12)
        else:
            guest.wait('RUNTIME_QUALIFICATION: retired=true',10)
        guest.wait('BOOT_READY',30)
        assert guest.output.count(b'BOOT_READY')==2
        for marker in (b'KERNEL PANIC',b'GRAPHICS_FAILED',b'UNHANDLED EXCEPTION',b'retired=false'):
            assert marker not in guest.output,guest.output.decode(errors='replace')
        print(f'PASS runtime laboratory GICv{gic}: main/service, sleep/wake, durable power handshake; headless={charge_only}, owned_store={owned_store}',flush=True)
    finally: guest.close()
    if charge_only:
        # Exercise failed-episode closure through the REAL UI/service/retirement
        # owners. The original failure stays visible; cleanup is not coverage.
        guest=Guest(build(gic,features=features,screen='480x800'),f'runtime-lab-failed-close-gic{gic}',gic,allow_reboot=True,graphics=backend,rendernode=node,scanout=backend=='virgl')
        try:
            boot(guest,owned_store,maintenance_stress)
            guest.wait('RUNTIME_EVENT: 1 ',15)
            guest.key('f12','DEVICE_SCREEN: Session' if owned_store else 'DEVICE_SCREEN: Locked')
            guest.wait('RUNTIME_FAILURE: 6 ',15)
            guest.wait('CHARGE_ONLY: ready / storage closed / display retired',10)
            guest.wait('CHARGE_ONLY_QUALIFICATION: complete',12)
            guest.wait('BOOT_READY',30)
            assert b'RUNTIME_EVENT: 2 ' not in guest.output
            assert b'RUNTIME_EVENT: 3 ' not in guest.output
            assert b'KERNEL PANIC' not in guest.output
            print(f'PASS runtime laboratory GICv{gic}: failed episode durably closes before terminal diagnostics',flush=True)
        finally:guest.close()
        return
    # An external wake is a different episode, not proof that the scheduled
    # sleep interval completed. Keep its failure distinct from a GPU failure.
    guest=Guest(build(gic,features=features,screen='480x800'),f'runtime-lab-interrupted-gic{gic}',gic,graphics=backend,rendernode=node,scanout=backend=='virgl')
    try:
        boot(guest,owned_store,maintenance_stress)
        guest.wait('RUNTIME_EVENT: 1 ',15)
        guest.key('f12','DEVICE_SCREEN: Session' if owned_store else 'DEVICE_SCREEN: Locked')
        guest.wait('RUNTIME_FAILURE: 6 ',15)
        guest.wait('RUNTIME_QUALIFICATION: retired=false',5)
        assert b'RUNTIME_EVENT: 2 ' not in guest.output
        assert b'RUNTIME_EVENT: 3 ' not in guest.output
        print(f'PASS runtime laboratory GICv{gic}: external wake diagnosed, incomplete episode rejected',flush=True)
    finally: guest.close()

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic',type=int,choices=(2,3),default=3)
    parser.add_argument('--charge-only',action='store_true')
    parser.add_argument('--owned-store',action='store_true',help='mount a fresh formatted disposable ObjectStore')
    parser.add_argument('--seal-failure',action='store_true',help='exercise terminal diagnostics when the power intent is refused')
    parser.add_argument('--maintenance-stress',action='store_true',help='exercise bounded device exchanges between actual compositions')
    parser.add_argument('--maintenance-failure',action='store_true',help='diagnose a terminal device fault before the scheduled sleep')
    parser.add_argument('--graphics',choices=('ramfb','virgl'),default='ramfb')
    parser.add_argument('--render-node')
    args=parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable QEMU only')
    if args.seal_failure and not (args.owned_store and args.charge_only):
        parser.error('--seal-failure requires --owned-store --charge-only')
    if args.maintenance_stress and not (args.owned_store and args.charge_only):
        parser.error('--maintenance-stress requires --owned-store --charge-only')
    if args.maintenance_failure and not args.maintenance_stress:
        parser.error('--maintenance-failure requires --maintenance-stress')
    with disposable_store(args.owned_store):
        run(args.gic,args.charge_only,args.owned_store,args.seal_failure,args.maintenance_stress,args.graphics,args.render_node,args.maintenance_failure)
