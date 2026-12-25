#!/usr/bin/env python3
"""Execute an existing IA capsule probe in a fresh virtual machine only.

No build/sign, no personal vault, no physical device and no old proof rebinding.
Output is bounded UART from the explicitly public inference fixture.
"""
import argparse,hashlib,json,os,re,selectors,subprocess,tempfile,time
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/'scripts'))
from device_support.catalog import ROOT
from device_support.recipe import resolve_recipe
from device_support.pc import command

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--prepared',required=True,type=Path)
    parser.add_argument('--timeout',type=int,default=600)
    parser.add_argument('--variant',choices=('inference-preview','inference-2b-preview','inference-avx2-preview'),default='inference-preview')
    args=parser.parse_args()
    if not 1<=args.timeout<=900:raise ValueError('Bounded inference fixture deadline required')
    recipe=resolve_recipe('qemu-x86-64-uefi',args.variant,'1280x800','desktop',{'inference-selftest'})
    logs=ROOT/'artifacts';kernel_hash=hashlib.sha256((args.prepared/'kernel.elf').read_bytes()).hexdigest()
    prefix='inference-native-'+args.variant+'-'+kernel_hash[:12]
    uart=logs/(prefix+'.log');output=bytearray();started=time.monotonic()
    with tempfile.TemporaryDirectory(prefix='ogen-inference-')as temporary:
        temporary=Path(temporary);disk=temporary/'blank.img'
        with disk.open('xb')as stream:os.fchmod(stream.fileno(),0o600);stream.truncate(64*1024*1024)
        before=hashlib.sha256(disk.read_bytes()).hexdigest()
        process=subprocess.Popen(command(recipe,args.prepared,disk,network=False,headless=True),cwd=ROOT,
            stdin=subprocess.DEVNULL,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,bufsize=0)
        selector=selectors.DefaultSelector();selector.register(process.stdout,selectors.EVENT_READ)
        passed=False
        try:
            with uart.open('wb')as report:
                while time.monotonic()-started<args.timeout:
                    for key,_ in selector.select(.2):
                        block=os.read(key.fileobj.fileno(),65536);output.extend(block);report.write(block);report.flush()
                        if len(output)>4*1024*1024:raise ValueError('Inference UART budget exceeded')
                    success=output.find(b'INFERENCE SELFTEST:')
                    if success>=0 and b'\n'in output[success:]:passed=True;break
                    failures=[output.find(marker)for marker in (b'KERNEL PANIC',b'FAULT esr=',b'INFERENCE SELFTEST FAILED')]
                    if any(at>=0 and b'\n'in output[at:]for at in failures):break
                    if process.poll()is not None:break
        finally:
            process.terminate()
            try:process.wait(5)
            except subprocess.TimeoutExpired:process.kill();process.wait()
            selector.close()
        schema_valid=False
        if passed:
            begin=output.find(b'INFERENCE PUBLIC FIXTURE: ')
            end=output.find(b'INFERENCE: steps=',begin)
            if begin>=0 and end>begin:
                text=bytes(output[begin+len(b'INFERENCE PUBLIC FIXTURE: '):end]).strip()
                validation=subprocess.run([str(ROOT/'target/debug/examples/validate_tool')],input=text,capture_output=True,timeout=15)
                schema_valid=validation.returncode==0
        isolation=b'INFERENCE: legacy retained-memory and unowned-SYSCALL denied'in output
        checkpoint=b'INFERENCE: expired syscall replayed exactly once'in output
        descriptors=b'INFERENCE: canonical mmap descriptors accepted'in output
        stats=re.search(rb'INFERENCE: steps=(\d+) cpu_us=(\d+) max_step_us=(\d+)',output)
        measured=({'quanta':int(stats[1]),'guest_accounted_execution_us':int(stats[2]),'maximum_observed_step_us':int(stats[3])}if stats else None)
        result={'schema':1,'kind':'ogen-inference-native-diagnostic','scope':'disposable-qemu-tcg-isolation',
            'passed':passed and schema_valid and isolation and checkpoint and descriptors,'public_fixture_completed':passed,'production_parser_validated_fixture':schema_valid,'retained_memory_and_syscall_probes':isolation,'expired_syscall_exactly_once':checkpoint,'canonical_mmap_descriptors':descriptors,'native_assistant_admitted':False,'kernel_sha256':kernel_hash,
            'qualification_passed':False,'scheduled_step_limit_us':5000,'measured_execution':measured,'observed_step_deadline_met':bool(measured and measured['maximum_observed_step_us']<=5000),
            'bsp_sha256':recipe.bsp_sha256,'wall_seconds':round(time.monotonic()-started,3),
            'harness_sha256':hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
            'blank_volume_unchanged':hashlib.sha256(disk.read_bytes()).hexdigest()==before,
            'personal_vault_accessed':False,'physical_device_accessed':False,'historical_proofs_rebound':False}
        (logs/(prefix+'.json')).write_text(json.dumps(result,indent=2)+'\n')
    print(json.dumps(result,indent=2))
    return 0 if result['passed'] else 1

if __name__=='__main__':raise SystemExit(main())
