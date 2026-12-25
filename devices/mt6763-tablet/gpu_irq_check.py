"""QEMU-only SPI lease/delivery qualification; never flashes or emulates Mali."""
import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path
import port


def run():
    manifest=port.BOARD/'irq-test/Cargo.toml'
    args=['--locked','--offline','--release','--target',port.TARGET,'--manifest-path',str(manifest),
          '--target-dir',str(port.CACHE),'--features','gpu-spi']
    # The acceptance runner merges stdout/stderr before decoding its one JSON
    # document. Compiler chatter must stay captured, including on warm builds.
    for command in (['fmt','--manifest-path',str(manifest),'--','--check'],
                    ['clippy',*args,'--','-D','warnings'],['build',*args]):
        import os
        try:
            p=subprocess.run([os.environ.get('CARGO','cargo'),*command],cwd=port.ROOT,
                env=port.environment(),capture_output=True,text=True,timeout=60)
        except subprocess.TimeoutExpired as error:
            raise ValueError('GPU SPI test build timed out') from error
        if p.returncode:raise ValueError('GPU SPI test build failed: '+(p.stdout+p.stderr)[-4096:])
    raw=(port.CACHE/port.TARGET/'release/ogen-t40-irq-selftest').read_bytes()
    command,env=port.qemu_model();results=[]
    with tempfile.TemporaryDirectory(prefix='ogen-gpu-spi-') as folder:
        staged=Path(folder)/'spi-test.elf';staged.write_bytes(raw);staged.chmod(0o400)
        for level in (1,2):
            machine='virt-8.2,gic-version=3'+(',virtualization=on' if level==2 else '')
            p=subprocess.run(command+['-machine',machine,'-cpu','cortex-a53','-m','256','-kernel',str(staged),
                '-nographic','-monitor','none','-nic','none','-no-reboot'],cwd=port.ROOT,env=env,
                capture_output=True,text=True,timeout=15,check=True)
            output=p.stdout+p.stderr
            expected=f'GPU_SPI_PASS entry_el={level} count=100 restored=1 unexpected=0'
            event_expected=f'GPU_JOB_EVENT_PASS entry_el={level} tickets=6'
            if output.count(expected)!=1 or output.count(event_expected)!=1 or re.search(r'FAIL|panic',output):
                raise ValueError('SPI routing/delivery/restore failed: '+output[-2048:])
            results.append({'entry_el':level,'interrupts':100,'job_event_tickets':6,'restored':True})
    return {'schema':1,'kind':'qemu-gpu-spi-lease','passed':True,'elf_sha256':hashlib.sha256(raw).hexdigest(),
        'device_mutations':False,'native_hardware_tested':False,'gpu_emulated':False,'qemu_intid':200,'tablet_intid':290,
        'security_model':'QEMU single world; native firmware groups are not emulated','results':results}


if __name__=='__main__':print(json.dumps(run(),indent=2))
