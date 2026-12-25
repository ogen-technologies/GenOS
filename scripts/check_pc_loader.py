#!/usr/bin/env python3
"""Type-check the PC UEFI loader before an expensive kernel compilation.

Only cargo check runs. Its temporary public/signature inputs are deliberately
invalid authentication data, never a signing identity or a bootable image.
"""
import os,subprocess,tempfile
from pathlib import Path
from device_support.catalog import ROOT,load

def check():
 device=load('qemu-x86-64-uefi');layout=device.manifest.parent/'boot_layout.rs'
 with tempfile.TemporaryDirectory(prefix='ogen-uefi-check-')as temporary:
  directory=Path(temporary)
  for name,length in (('elf',64),('public',1952),('signature',3309)):(directory/name).write_bytes(bytes(length))
  environment=dict(os.environ,GEN_OS_PC_LAYOUT=str(layout),GEN_OS_KERNEL_ELF=str(directory/'elf'),GEN_OS_KERNEL_PUBLIC=str(directory/'public'),GEN_OS_KERNEL_SIGNATURE=str(directory/'signature'),RUSTFLAGS='--cfg getrandom_backend="custom" --cfg sha2_backend="soft"')
  subprocess.run([os.environ.get('CARGO','cargo'),'check','--offline','--locked','--release','--target','x86_64-unknown-uefi','--target-dir',str(ROOT/'target/uefi'),'-p','ogen-uefi-loader'],cwd=ROOT,env=environment,check=True)
 print('UEFI source check: PASS (no EFI binary produced or admitted)')
if __name__=='__main__':check()
