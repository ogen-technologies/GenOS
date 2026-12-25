#!/usr/bin/env python3
"""Exercise the stand-alone UEFI survey before any kernel, on TCG only."""
import os
from pathlib import Path
import re
import selectors
import shutil
import subprocess
import tempfile
import time

from device_support.catalog import ROOT


def main():
    subprocess.run(['cargo', 'build', '--locked', '--offline', '--release', '--target',
                    'x86_64-unknown-uefi', '-p', 'ogen-uefi-platform', '--bin', 'ogen-pc-survey'],
                   cwd=ROOT, check=True)
    binary = ROOT / 'target/x86_64-unknown-uefi/release/ogen-pc-survey.efi'
    firmware = Path(os.environ.get('OVMF_DIR', ROOT / '.tools/qemu/usr/share/OVMF'))
    with tempfile.TemporaryDirectory(prefix='ogen-pc-firmware-') as tmp:
        folder = Path(tmp)
        boot = folder / 'esp/EFI/BOOT'
        boot.mkdir(parents=True)
        shutil.copyfile(binary, boot / 'BOOTX64.EFI')
        variables = folder / 'OVMF_VARS.fd'
        shutil.copyfile(firmware / 'OVMF_VARS_4M.fd', variables)
        args = [os.environ.get('QEMU_X86', 'qemu-system-x86_64'),
                '-machine', 'pc-q35-10.2', '-accel', 'tcg', '-cpu', 'qemu64', '-smp', '4',
                '-m', '512', '-vga', 'none', '-device', 'VGA,romfile=', '-device', 'secondary-vga,romfile=',
                '-device', 'intel-iommu,intremap=off', '-device', 'qemu-xhci',
                '-blockdev', 'driver=null-co,size=8388608,read-zeroes=on,node-name=synthetic',
                '-device', 'nvme,serial=OGEN-LAB,drive=synthetic',
                '-display', 'none', '-serial', 'stdio', '-monitor', 'none', '-nic', 'none',
                '-drive', f'if=pflash,unit=0,format=raw,readonly=on,file={firmware}/OVMF_CODE_4M.fd',
                '-drive', f'if=pflash,unit=1,format=raw,file={variables}',
                '-drive', f'if=none,id=esp,format=raw,readonly=on,file=fat:ro:{folder}/esp',
                '-device', 'virtio-blk-pci,drive=esp,bootindex=1']
        if os.environ.get('QEMU_DATA'):
            args += ['-L', os.environ['QEMU_DATA']]
        log = bytearray()
        process = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                   stdin=subprocess.DEVNULL, bufsize=0)
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                deadline = time.monotonic() + 60
                while time.monotonic() < deadline and len(log) <= 256 * 1024:
                    if selector.select(.25):
                        chunk = os.read(process.stdout.fileno(), 8192)
                        if not chunk:
                            break
                        log.extend(chunk)
                    if re.search(rb'OGEN PC SURVEY END pci=\d+ direct_gop=[1-9]\d*\r', log) or b'OGEN PC SURVEY INCOMPLETE' in log:
                        break
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            process.stdout.close()
        for marker in (rb'CPU x86_64 signature=', rb'class=010802', rb'class=0c0330',
                       rb'GOP \d+x\d+ .*direct=1', rb'ACPI cpu_enabled=4 io_apics=[1-9]\d* ecam_windows=[1-9]\d* remapping_units=[1-9]',
                       rb'OGEN PC SURVEY END pci=\d+ direct_gop=[1-9]\d*\r'):
            if not re.search(marker, log):
                raise RuntimeError(f'Missing {marker!r}\n' + log.decode(errors='replace'))
        displays = re.findall(rb'PCI ([0-9a-f:.]+) [0-9a-f:]+ class=03[0-9a-f]{4}', log)
        if len(set(displays)) != 2:
            raise RuntimeError(f'Expected two distinct display functions, got {displays!r}')
        out = ROOT / 'artifacts/ecosystem-next/pc-uefi-survey.log'
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(log)
        print(f'PASS UEFI PCI/NVMe/xHCI/GOP and ACPI SMP/ECAM/DMAR (QEMU TCG). {out}')


if __name__ == '__main__':
    main()
