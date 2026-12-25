#!/usr/bin/env python3
"""Exercise the native Rust xHCI driver on exclusively disposable QEMU media.

The USB bus belongs to the VM. No host USB forwarding, raw disks, mounting or
physical qualification occurs. One positive run covers BOT/ring wrap/flush,
USB2 hubs, boot HID and cancellation after disconnect. A second unmarked image
must be rejected without writes; an independently attached decoy stays intact.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import selectors
import shutil
import socket
import subprocess
import tempfile
import time

from device_support.recipe import resolve_recipe
from device_support.build import build
from device_support.pc import prepare, command, encoded_path
from device_support import pc_payload
from qemu_common import ROOT
from check_elf import check as check_elf

MAGIC = b"OGENUSB-VOLUME01"
IDENTITY = bytes([0x55]) * 16
SECTORS = 131072
REPORT = ROOT / "artifacts/ecosystem-next"


class Qmp:
    def __init__(self, path):
        self.socket = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        deadline = time.monotonic() + 10
        while True:
            try:
                self.socket.connect(str(path))
                break
            except (FileNotFoundError, ConnectionRefusedError):
                if time.monotonic() >= deadline:
                    raise
                time.sleep(.02)
        self.socket.settimeout(5)
        self.reader = self.socket.makefile("rb")
        hello = self.read()
        if "QMP" not in hello:
            raise ValueError("QMP greeting missing")
        self.sequence = 0
        self.execute("qmp_capabilities")

    def read(self):
        line = self.reader.readline(65537)
        if len(line) > 65536 or not line.endswith(b"\n"):
            raise ValueError("QMP framing/length")
        return json.loads(line)

    def execute(self, name, arguments=None):
        self.sequence += 1
        request = {"execute": name, "id": self.sequence}
        if arguments is not None:
            request["arguments"] = arguments
        self.socket.sendall(json.dumps(request).encode() + b"\n")
        for _ in range(128):
            response = self.read()
            if response.get("id") == self.sequence:
                if "error" in response:
                    raise ValueError(response["error"])
                return response.get("return")
        raise ValueError("QMP response budget")

    def close(self):
        self.reader.close()
        self.socket.close()


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def image(path, valid):
    marker = (MAGIC + IDENTITY + SECTORS.to_bytes(8, "little")).ljust(512, b"\0")
    if not valid:
        marker = b"NOT AN OGEN VOLUME".ljust(512, b"\0")
    with path.open("xb") as out:
        os.fchmod(out.fileno(), 0o600)
        out.write(marker)
        out.truncate(SECTORS * 512)
        out.flush()
        os.fsync(out.fileno())
    return marker


def replay_bundle(path):
    """TEST-only archived bundle. Never alter production image admission."""
    path=Path(path)
    if path.is_symlink():raise ValueError('symlink replay bundle')
    path=path.resolve(strict=True)
    if not (path.is_relative_to(ROOT/'target/boot') or path.is_relative_to('/tmp')):
        raise ValueError('replay requires a frozen target/boot or /tmp bundle')
    record=json.loads(pc_payload.regular(path/'manifest.json',16384))
    if type(record.get('schema'))is not int or record['schema']not in (1,2) or record.get('device')!='qemu-x86-64-uefi' or record.get('kind')!='ogen-qemu-uefi-fixture' or record.get('physical_installation_admitted') is not False or record.get('kernel_signature_enforced_by_loader') is not True or record.get('signer_scope')!='disposable-qemu-fixture':
        raise ValueError('replay is restricted to the disposable UEFI fixture')
    for relative,key,limit in [('kernel.elf','kernel_sha256',64*1024*1024),('esp/EFI/BOOT/BOOTX64.EFI','loader_sha256',32*1024*1024),('signature/kernel.pub','public_key_sha256',65536),('signature/kernel.sig','kernel_signature_sha256',65536)]:
        item=path/relative
        if item.is_symlink() or not item.resolve(strict=True).is_relative_to(path) or not item.is_file() or item.stat().st_size>limit or digest(item)!=record.get(key):
            raise ValueError('frozen replay hash mismatch: '+relative)
    if record['schema']==2:
        pc_payload.verify(path,record.get('boot_payload'))
    elif 'boot_payload'in record:
        raise ValueError('legacy replay cannot claim a transformed kernel')
    return path


def debug_bundle(kernel):
    """Explicit diagnostic path authorized independently of release admission.

    check_elf remains strict, a real disposable ML-DSA key signs the exact frozen
    payload, and the Rust UEFI loader embeds that key/signature and payload. This
    path issues no Device Lab build provenance and cannot promote a release.
    """
    kernel=Path(kernel)
    if kernel.is_symlink():raise ValueError('diagnostic kernel symlink')
    kernel=kernel.resolve(strict=True)
    if not kernel.is_relative_to(ROOT/'target') or not kernel.is_file() or kernel.stat().st_size>64*1024*1024:
        raise ValueError('diagnostic requires a bounded compiled target ELF')
    recipe=resolve_recipe('qemu-x86-64-uefi','default','1280x800','desktop',features=('pc-external-selftest',))
    check_elf(kernel,device=recipe.device)
    original=digest(kernel)
    directory=Path(tempfile.mkdtemp(prefix='ogen-usb-debug-bundle-'))
    frozen=directory/'kernel.elf';shutil.copyfile(kernel,frozen);frozen.chmod(0o400)
    if digest(frozen)!=original or digest(kernel)!=original:raise ValueError('kernel changed while frozen')
    if b'USB SELFTEST: complete PASS' not in frozen.read_bytes():raise ValueError('diagnostic kernel does not contain the USB fixture')
    check_elf(frozen,device=recipe.device)
    payload=pc_payload.create(directory,ROOT/'target/debug/gen-pc-image')
    boot=directory/'kernel.boot.elf'
    signature=directory/'signature'
    subprocess.run([str(ROOT/'target/debug/gen-pc-image'),'--disposable-fixture',str(boot),str(signature)],cwd=ROOT,check=True)
    env=dict(os.environ,GEN_OS_PC_LAYOUT=str(recipe.device.manifest.parent/'boot_layout.rs'),GEN_OS_PC_WIDTH='1280',GEN_OS_PC_HEIGHT='800',GEN_OS_PC_INFERENCE='0',GEN_OS_KERNEL_ELF=str(boot),GEN_OS_KERNEL_PUBLIC=str(signature/'kernel.pub'),GEN_OS_KERNEL_SIGNATURE=str(signature/'kernel.sig'),RUSTFLAGS='--cfg getrandom_backend="custom" --cfg sha2_backend="soft"')
    subprocess.run([os.environ.get('CARGO','cargo'),'build','--offline','--locked','--release','--target','x86_64-unknown-uefi','--target-dir',str(ROOT/'target/uefi'),'-p','ogen-uefi-loader'],cwd=ROOT,env=env,check=True)
    loader=directory/'esp/EFI/BOOT/BOOTX64.EFI';loader.parent.mkdir(parents=True)
    shutil.copyfile(ROOT/'target/uefi/x86_64-unknown-uefi/release/BOOTX64.efi',loader)
    record={'schema':2,'kind':'ogen-qemu-uefi-fixture','architecture':'x86_64','device':recipe.device.id,
            'bsp_sha256':recipe.bsp_sha256,'display':recipe.display.key,
            'kernel_sha256':original,'boot_payload':payload,'loader_sha256':digest(loader),'public_key_sha256':digest(signature/'kernel.pub'),
            'kernel_signature_sha256':digest(signature/'kernel.sig'),'kernel_signature_enforced_by_loader':True,
            'signer_scope':'disposable-qemu-fixture','source_provenance_valid':False,'debug':True,
            'release_promotable':False,'physical_installation_admitted':False,
            'archived_recipe':{'machine':'pc-q35-10.2','cpu':'qemu64','cpus':1,'memory_mib':512,'feature':'pc-external-selftest'}}
    (directory/'manifest.json').write_text(json.dumps(record,indent=2)+'\n')
    print('USB diagnostic bundle (not release provenance): '+str(directory),flush=True)
    return replay_bundle(directory)


def replay_command(work,disk,qmp_path):
    # This isolated TEST composition is recorded in full below. It cannot be
    # selected by Device Lab or grant a current-BSP/physical admission.
    executable=Path(os.environ.get('QEMU_X86',ROOT/'.tools/qemu/usr/bin/qemu-system-x86_64')).resolve(strict=True)
    ovmf=Path(os.environ.get('OVMF_DIR',ROOT/'.tools/qemu/usr/share/OVMF'))
    code=ovmf/'OVMF_CODE_4M.secboot.fd';template=ovmf/'OVMF_VARS_4M.fd'
    for file in (executable,code,template):
        if file.is_symlink() or not file.is_file():raise ValueError('regular QEMU/OVMF fixture files required')
    variables=work/'OVMF_VARS.secboot.fd';shutil.copyfile(template,variables)
    return [str(executable),'-machine','pc-q35-10.2,smm=on','-cpu','qemu64','-smp','1','-m','512M','-rtc','base=utc','-vga','none','-device','VGA,romfile=','-nic','none','-monitor','none','-serial','stdio','-display','none','-no-reboot',
            '-L',str(ROOT/'.tools/qemu/usr/share/qemu'),
            '-drive',f'if=pflash,unit=0,format=raw,readonly=on,file={encoded_path(code)}',
            '-drive',f'if=pflash,unit=1,format=raw,file={encoded_path(variables)}',
            '-drive',f'if=none,id=esp0,format=raw,readonly=on,file=fat:ro:{encoded_path(work/"esp")}',
            '-device','virtio-blk-pci,drive=esp0,disable-legacy=on,addr=0x5,bootindex=1',
            '-drive',f'if=none,id=system0,format=raw,cache=none,file={encoded_path(disk)}',
            '-device','qemu-xhci,id=xhci,addr=0xa,p2=4,p3=0',
            '-device','usb-storage,id=external0,drive=system0,bus=xhci.0,port=1',
            '-device','usb-hub,id=hub0,bus=xhci.0,port=2,ports=4',
            '-device','usb-kbd,id=keyboard0,bus=xhci.0,port=2.1',
            '-device','usb-mouse,id=pointer0,bus=xhci.0,port=2.2',
            '-qmp',f'unix:{qmp_path},server=on,wait=off']


def verify_written(path, marker):
    data = path.read_bytes()
    assert data[:512] == marker, "routing marker was modified"
    expected = bytearray(SECTORS * 512)
    expected[:512] = marker
    # Last producer ring cycle writes round129 to logical sector0 (raw1).
    def rotate(byte, count):
        return ((byte << count) | (byte >> (8 - count))) & 255
    expected[512:1024] = bytes(rotate((i + 129) & 255, 1) for i in range(512))
    expected[1024:1024 + 16384] = bytes(i % 251 for i in range(16384))
    expected[-512:] = bytes([0xa7]) * 512
    assert data == expected, "data outside the explicitly exercised USB sectors changed"


def run_case(recipe, prepared, valid, replay=False):
    label = ('debug-' if replay else '')+("valid" if valid else "refused")
    output = bytearray()
    with tempfile.TemporaryDirectory(prefix="ogen-usb-qemu-") as temporary:
        work = Path(temporary)
        # Fresh disposable firmware variables per run. Never touch the host's
        # EFI variables or reuse a VM's prior boot/controller state.
        (work/'esp/EFI/BOOT').mkdir(parents=True)
        shutil.copyfile(prepared/'esp/EFI/BOOT/BOOTX64.EFI',work/'esp/EFI/BOOT/BOOTX64.EFI')
        shutil.copyfile(prepared / "manifest.json", work / "manifest.json")
        shutil.copyfile(prepared / "kernel.elf", work / "kernel.elf")
        record=json.loads((work/'manifest.json').read_text())
        if record.get('schema')==2:
            for name in ('kernel.boot.elf','kernel-payload.json'):
                shutil.copyfile(prepared/name,work/name)
            pc_payload.verify(work,record.get('boot_payload'))
        disk, decoy = work / "external.img", work / "decoy.img"
        marker = image(disk, valid)
        image(decoy, False)
        original, decoy_original = digest(disk), digest(decoy)
        qmp_path = work / "qmp.sock"
        args = replay_command(work,disk,qmp_path) if replay else command(recipe, work, disk, network=False, headless=True,
                       qmp=f"unix:{qmp_path},server=on,wait=off")
        args += ["-drive", f"if=none,id=decoy,format=raw,cache=none,file={encoded_path(decoy)}",
                 "-device", "usb-storage,id=decoy0,drive=decoy,bus=xhci.0,port=3"]
        if os.environ.get('OGEN_USB_TRACE')=='1':
            for name in ('usb_xhci_oper_write','usb_xhci_runtime_write','usb_xhci_port_write','usb_xhci_fetch_trb','usb_xhci_unimplemented','usb_xhci_enforced_limit'):
                args+=['-trace','enable='+name]
        REPORT.mkdir(parents=True,exist_ok=True)
        archived={'schema':1,'debug_replay':replay,'current_bsp_qualified':False,
                  'physical_installation_admitted':False,
                  'archived_recipe':{'machine':'pc-q35-10.2','cpu':'qemu64','cpus':1,'memory_mib':512,'feature':'pc-external-selftest'},
                  'bundle_manifest':json.loads((prepared/'manifest.json').read_text()),
                  'command':args,'command_sha256':hashlib.sha256(json.dumps(args,separators=(',',':')).encode()).hexdigest(),
                  'qemu_sha256':digest(Path(args[0])),
                  'firmware_variables_initial_sha256':digest(work/'OVMF_VARS.secboot.fd')}
        for i,argument in enumerate(args[:-1]):
            if argument=='-drive' and args[i+1].startswith('if=pflash,unit=0,'):
                archived['firmware_code_sha256']=digest(Path(args[i+1].split('file=',1)[1]))
        (REPORT/f'pc-usb-{label}-composition.json').write_text(json.dumps(archived,indent=2)+'\n')
        process = subprocess.Popen(args, cwd=ROOT, stdin=subprocess.DEVNULL,
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0)
        qmp = None
        sent_hid = detached = False
        try:
            qmp = Qmp(qmp_path)
            deadline = time.monotonic() + 120
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                while time.monotonic() < deadline:
                    for key, _ in selector.select(.05):
                        chunk=os.read(key.fileobj.fileno(), 65536)
                        output.extend(chunk)
                        os.write(1,chunk)
                    if len(output) > 4 * 1024 * 1024:
                        raise AssertionError("bounded USB serial log exceeded")
                    if valid and not sent_hid and b"USB SELFTEST: waiting-HID" in output:
                        qmp.execute("input-send-event", {"events": [
                            {"type": "key", "data": {"down": True, "key": {"type": "qcode", "data": "a"}}},
                            {"type": "rel", "data": {"axis": "x", "value": 10}},
                            {"type": "rel", "data": {"axis": "y", "value": 10}},
                            {"type": "btn", "data": {"down": True, "button": "left"}},
                        ]})
                        sent_hid = True
                    if valid and not detached and b"USB SELFTEST: waiting-disconnect" in output:
                        qmp.execute("device_del", {"id": "external0"})
                        detached = True
                    if b"USB SELFTEST: complete PASS" in output:
                        if not valid:
                            raise AssertionError("unmarked USB volume passed admission")
                        break
                    if not valid and b"USB SELFTEST FAILED: USB fixture dedicated volume admission" in output:
                        break
                    if b"KERNEL PANIC" in output or b"FAULT esr=" in output:
                        time.sleep(.1)
                        raise AssertionError("USB fixture kernel fault")
                    if b"INPUT unavailable:" in output:
                        raise AssertionError("native USB initialization was refused before the fixture")
                    if process.poll() is not None:
                        raise AssertionError("QEMU exited before USB fixture result")
                else:
                    raise AssertionError("USB fixture deadline")
            if valid:
                for receipt in (b"BOT read/write/flush/bounds/identity/ringwrap PASS",
                                b"boot-HID keyboard/mouse/hub PASS",
                                b"disconnect/cancel/DMA-retirement PASS"):
                    assert receipt in output, receipt
                assert sent_hid and detached
                verify_written(disk, marker)
            else:
                assert digest(disk) == original, "unmarked USB device was written"
            assert digest(decoy) == decoy_original, "non-target USB decoy was written"
            assert b'OGEN UEFI signature verified / ownership reserved' in output, 'native UEFI authentication receipt missing'
            return {"case": label, "passed": True, "decoy_unchanged": True,
                    "qmp_hid_exercised": sent_hid, "disconnect_exercised": detached,
                    "volume_sha256": digest(disk)}
        finally:
            if qmp is not None:
                qmp.close()
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            REPORT.mkdir(parents=True, exist_ok=True)
            (REPORT / f"pc-usb-{label}.log").write_bytes(output)


def write_qualification_proof(recipe,prepared,validation):
    """Only a complete fresh build/run may update the virtual capability gate."""
    from device_support.pc_qualification import source_identity
    provenance_path=recipe.image.with_suffix('.provenance.json')
    provenance=json.loads(provenance_path.read_text())
    record=json.loads((prepared/'manifest.json').read_text())
    frozen=prepared/'kernel.elf'
    result=json.loads(validation.read_text())
    if result.get('debug_replay')is not False or result.get('source_provenance_valid')is not True or result.get('coverage')!={'unmarked_volume_refusal':True,'io_hid_disconnect':True} or len(result.get('cases',[]))!=2 or not all(case.get('passed')is True for case in result['cases']):
        raise ValueError('USB qualification requires both complete non-debug cases')
    if provenance.get('kind')!='ogen-release-build' or provenance.get('bsp_sha256')!=recipe.bsp_sha256 or provenance.get('native_sources_sha256')!=source_identity() or digest(frozen)!=record.get('kernel_sha256'):
        raise ValueError('USB qualification sources or frozen image changed after build')
    proof={'schema':1,'kind':'ogen-pc-qemu-proof','scope':'virtual-reference','passed':True,
           'device':recipe.device.id,'bsp_sha256':recipe.bsp_sha256,
           'native_sources_sha256':provenance['native_sources_sha256'],
           'image':{'path':str(frozen.relative_to(ROOT)),'sha256':record['kernel_sha256']},
           'features':['pc-external-selftest'],'cases':['qemu-usb'],
           'source_provenance':{'path':str(provenance_path.relative_to(ROOT)),'sha256':digest(provenance_path)},
           'validation':{'path':str(validation.relative_to(ROOT)),'sha256':digest(validation)},
           'physical_installation_admitted':False}
    output=REPORT/'pc-proofs/pc-usb.json';output.parent.mkdir(parents=True,exist_ok=True)
    output.write_text(json.dumps(proof,indent=2)+'\n')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument('--replay-bundle',type=Path,help='TEST-only frozen verified bundle replay; never current-BSP qualification')
    parser.add_argument('--debug-kernel',type=Path,help='TEST-only ELF checker and disposable signed diagnostic bundle; not source/release provenance')
    parser.add_argument('--case',choices=('all','refused','valid'),default='all')
    args = parser.parse_args()
    if args.replay_bundle and args.debug_kernel:parser.error('choose a replay bundle or diagnostic kernel')
    replay=bool(args.replay_bundle or args.debug_kernel)
    if os.environ.get("GEN_OS_DISK") or os.environ.get("GEN_OS_NETWORK"):
        parser.error("unset GEN_OS_DISK/GEN_OS_NETWORK; only the new disposable USB images are admitted")
    recipe = None if replay else resolve_recipe("qemu-x86-64-uefi", "default", "1280x800", "desktop",
                            features=("pc-external-selftest",))
    if not args.no_build and not replay:
        build(recipe)
    prepared = debug_bundle(args.debug_kernel) if args.debug_kernel else replay_bundle(args.replay_bundle) if args.replay_bundle else prepare(recipe)
    selected=(False,True) if args.case=='all' else (args.case=='valid',)
    cases = [run_case(recipe, prepared, valid,replay=replay) for valid in selected]
    report = {"schema": 1, "profile": "disposable-q35-xhci-usb2-native-rust",
              "firmware_services_used_after_exit": False,
              "physical_installation_admitted": False, "host_usb_accessed": False,
              'debug_replay':replay,'current_bsp_qualified':False,
              'source_provenance_valid':not replay and not args.no_build,
              'coverage':{'unmarked_volume_refusal':False in selected,'io_hid_disconnect':True in selected},
              "cases": cases}
    validation=REPORT / ('pc-usb-debug-validation.json' if replay else "pc-usb-validation.json")
    validation.write_text(json.dumps(report, indent=2) + "\n")
    if not replay and not args.no_build and args.case=='all':
        write_qualification_proof(recipe,prepared,validation)
    print("PASS: USB cases="+args.case+"; exact case coverage and provenance recorded in the report")


if __name__ == "__main__":
    main()
