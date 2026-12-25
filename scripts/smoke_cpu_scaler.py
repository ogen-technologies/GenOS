#!/usr/bin/env python3
"""Exact ARM64 software/SIMD conformance, never a physical FPS benchmark."""
import argparse
import json
import os
import re
import select
import subprocess
import time
from build_kernel import build
from qemu_common import command
from graphics_backend import cache_environment
from smoke import Guest, ARTIFACTS

def run(gic):
    build(gic, features=['cpu-scaler-selftest'], lint=True)
    elf=build(gic, features=['cpu-scaler-selftest'])
    guest=Guest(elf,f'cpu-scaler-gic{gic}',gic)
    try:
        guest.wait('CPU_SCALER_PASS',45)
        guest.wait('BOOT_READY',30)
        line=re.search(rb'CPU_SCALER_PASS cases=(\d+) pixels=(\d+) exact=true fp_trapped=true irq_restored=true',guest.output)
        assert line,guest.output.decode(errors='replace')
        ARTIFACTS.mkdir(exist_ok=True)
        r={'schema':1,'gic':gic,'kind':'qemu-cpu-scaler-conformance','passed':True,
            'cases':int(line[1]),'full_frame_pixels':int(line[2]),'bit_exact':True,'device_mutations':False,
            'hardware_performance_measured':False,'softfloat_isolation_verified':True}
        print(line[0].decode(),flush=True)
    finally:guest.close()
    # The real tablet's firmware may enter at EL2. Exercise the exact transition
    # too: EL2 must permit EL1 SIMD while EL0 remains trapped after each row.
    args=command(elf,gic,services=False)
    i=args.index('-machine')+1;args[i]=args[i].replace('virtualization=off','virtualization=on')
    i=next(i for i,v in enumerate(args)if v.startswith('loader,file='));args[i-1:i+1]=['-kernel',str(elf)]
    process=subprocess.Popen(args+['-display','none','-serial','stdio'],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,env=cache_environment())
    output=b'';deadline=time.monotonic()+45
    try:
        while time.monotonic()<deadline and b'BOOT_READY'not in output:
            if process.poll()is not None:break
            if select.select([process.stdout],[],[],.1)[0]:output+=os.read(process.stdout.fileno(),65536)
        assert line[0]in output and b'BOOT_READY'in output,output.decode(errors='replace')
        r['entry_levels_verified']=[1,2]
        (ARTIFACTS/f'cpu-scaler-gic{gic}.json').write_text(json.dumps(r,indent=2)+'\n')
        print('PASS EL2 -> EL1: exact scaler/raster kernels, FP trapped and boot ready',flush=True)
    finally:
        process.terminate();process.wait(timeout=5);process.stdout.close()

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--gic',type=int,choices=[2,3],default=3)
    if os.environ.get('GEN_OS_DISK'):p.error('unset GEN_OS_DISK: use disposable QEMU only')
    run(p.parse_args().gic)
