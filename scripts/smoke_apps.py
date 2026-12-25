#!/usr/bin/env python3
"""Real QEMU: signed external ELF, encrypted disk, authenticated UI unlock."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from qemu_common import ROOT, TARGET
from build_kernel import build
from smoke import Guest, ARTIFACTS

PASSWORD = b"bcdefghijklnoprs"  # Disposable test fixture, never a deployment secret.

def tool(*arguments, secret=None):
    return subprocess.check_output([str(ROOT / "target/debug/gen-app-tool"), *map(str,arguments)], input=secret, cwd=ROOT)

def unlock(guest, *, ready_marker="BOOT_READY"):
    guest.wait(ready_marker, timeout=30)
    guest.send("unlock", "SECURE SESSION")
    for character in PASSWORD.decode():
        guest.qmp("send-key", {"keys":[{"type":"qcode","data":character}],"hold-time":20})
        time.sleep(.09)
    guest.qmp("send-key", {"keys":[{"type":"qcode","data":"ret"}],"hold-time":20})
    # UI and background diagnostic writers can interleave the VAULT log line.
    # The trusted Ready projection and the authoritative policy response are
    # the completion contract, rather than incidental debug text formatting.
    guest.wait("SYSTEM_STATE: Ready", timeout=55)
    status = guest.status()
    assert b"locked=false" in status, status
    time.sleep(.4)

def counter(guest):
    guest.swipe((410,420),(70,420),"UI: Applications")
    guest.click(419,312,"NATIVE_APP org.ogen.counter: Exit(0)")

def wait_for_launcher(guest, timeout=3):
    # The immersive header follows the 320 ms window morph. QEMU's guest
    # clock need not track the harness's fixed sleep under host load.
    expected = (b'header_visible=true', b'app_content=None',
                b'modal=None', b'screen=Applications')
    deadline = time.monotonic() + timeout
    state = b''
    while time.monotonic() < deadline:
        state = guest.desktop()
        if all(value in state for value in expected):
            return
        time.sleep(.1)
    raise AssertionError(f'immersive exit did not restore its launcher: {state!r}')

def run(gic, immersive=False):
    kernel=build(gic)
    subprocess.run(["cargo","build","--locked","--offline","-p","gen-app-tool"],cwd=ROOT,check=True)
    command=["cargo","build","--locked","--offline","--release","--target",TARGET,"--target-dir","target/user","-p","gen-user-counter"]
    if immersive:command += ["--features", "immersive"]
    subprocess.run(command,cwd=ROOT,check=True)
    suffix='-immersive' if immersive else ''
    with tempfile.TemporaryDirectory(prefix="ogen-app-smoke-") as directory:
        folder=Path(directory); key=folder/"publisher.sealed"; recovery=folder/"publisher.recovery"; package=folder/"counter.ogenapp"; disk=folder/"system.img"
        tool("keygen",key,recovery)
        tool("pack",ROOT/"user/counter/manifest.json",ROOT/f"target/user/{TARGET}/release/gen-user-counter",key,recovery,package)
        inspected=json.loads(tool("inspect",package))
        tool("provision",disk,folder/"device.recovery",secret=PASSWORD)
        tool("install",disk,package,inspected["publisher"],secret=PASSWORD)
        os.environ["GEN_OS_DISK"]=str(disk)
        guest=Guest(kernel,f"qemu-apps-gic{gic}{suffix}",gic)
        try:
            unlock(guest)
            guest.swipe((120,30),(120,180),"Some(Controls)")
            guest.drag((184,382),(442,30))
            assert b"Some(Bluetooth)]" in guest.desktop()
            guest.click(240,754)
            time.sleep(.7)  # Debounced preference commit, independent of app data.
            counter(guest)
            guest.screenshot(f"app-counter-before-gic{gic}{suffix}")
            if immersive:
                guest.swipe((120,30),(120,230))
                guest.send('ui desktop','DESKTOP')
                assert b'header_visible=false' in guest.output[guest.output.rfind(b'DESKTOP'):]
            guest.click(240,320 if immersive else 448,"NATIVE_APP org.ogen.counter: Exit(0)")
            after=guest.screenshot(f"app-counter-after-gic{gic}{suffix}")
            if immersive:
                guest.swipe((240,797),(240,660))
                wait_for_launcher(guest)
        finally:guest.close()
        guest=Guest(kernel,f"qemu-apps-restart-gic{gic}{suffix}",gic)
        try:
            unlock(guest)
            assert b"Some(Bluetooth)]" in guest.desktop(),"header preferences did not survive reboot"
            counter(guest)
            restored=guest.screenshot(f"app-counter-restored-gic{gic}{suffix}")
            # Compare only the app viewport; date/status/toast may change.
            begin=(0 if immersive else 128)*480*3;end=768*480*3
            assert restored[begin:end]==after[begin:end],"encrypted app state did not survive reboot"
        finally:guest.close();os.environ.pop("GEN_OS_DISK",None)
    print(f"PASS: GIC{gic}{suffix}, external ARM64 ELF, UI unlock, encrypted app state and header preferences across reboot")

if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument("--gic",type=int,choices=(2,3),default=2)
    parser.add_argument('--immersive',action='store_true',help='Exercise the OGSC/3 view with both headers hidden')
    args=parser.parse_args()
    if os.environ.get('GEN_OS_DISK'):parser.error('unset GEN_OS_DISK: this test provisions a disposable disk')
    ARTIFACTS.mkdir(exist_ok=True);run(args.gic,args.immersive)
