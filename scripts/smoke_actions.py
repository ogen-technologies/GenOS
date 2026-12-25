#!/usr/bin/env python3
"""Two signed ABI 3 apps: trusted consent, headless EL0, typed result and reuse.
Uses an ephemeral encrypted disk; never flashes or reads a personal vault.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from build_kernel import build
from qemu_common import ROOT, TARGET
from display_profiles import resolve
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock
from smoke_tasks import edge


def run(gic):
    kernel = build(gic, screen='480x800')
    subprocess.run(['cargo','build','--locked','--offline','-p','gen-app-tool'],cwd=ROOT,check=True)
    with tempfile.TemporaryDirectory(prefix='ogen-actions-') as directory:
        folder=Path(directory); disk=folder/'system.img'; key=folder/'publisher.sealed'; recovery=folder/'publisher.recovery'
        tool('keygen',key,recovery); tool('provision',disk,folder/'device.recovery',secret=PASSWORD)
        for caller in (False,True):
            command=['cargo','build','--locked','--offline','--release','--target',TARGET,'--target-dir','target/user','-p','gen-user-counter']
            command += ['--features','action-chain-selftest' if caller else 'action-selftest']
            subprocess.run(command,cwd=ROOT,check=True)
            manifest='manifest-caller.json' if caller else 'manifest-integrations.json'
            package=folder/('caller.ogenapp' if caller else 'counter.ogenapp')
            manifest_path=ROOT/'user/counter'/manifest
            if not caller:
                fixture=json.loads(manifest_path.read_text());fixture['permissions'].append('files-read')
                (folder/'icons').mkdir()
                for theme in ('dark','light'):(folder/'icons'/f'{theme}.svg').write_bytes((ROOT/'user/counter/icons'/f'{theme}.svg').read_bytes())
                manifest_path=folder/'target.json';manifest_path.write_text(json.dumps(fixture))
            tool('pack',manifest_path,ROOT/f'target/user/{TARGET}/release/gen-user-counter',key,recovery,package)
            info=json.loads(tool('inspect',package))
            tool('install',disk,package,info['publisher'],secret=PASSWORD)
            tool('permission',disk,info['bundle'],'share','always',secret=PASSWORD)
            if not caller: tool('permission',disk,info['bundle'],'files-read','always',secret=PASSWORD)
        os.environ['GEN_OS_DISK']=str(disk)
        label=f'actions-gic{gic}'
        guest=Guest(kernel,label,gic,graphics='ramfb')
        try:
            unlock(guest);ui=GuestUi(guest,resolve('480x800'))
            ui.swipe((420,420),(60,420),'UI: Applications')
            ui.launcher_app(8,'NATIVE_APP org.ogen.actions: Exit(0)')
            time.sleep(.4)
            start=len(guest.output)
            ui.click(240,404,'ACTION_REVIEW request=1')
            ui.capture(label+'-consent')
            # Cancellation sends a typed failure, no execution or target window.
            ui.click(112,638,'NATIVE_APP org.ogen.actions: Exit(0)')
            assert b'ACTION_RESULT' not in guest.output[start:]
            ui.click(240,404,'ACTION_REVIEW request=2')
            ui.click(240,572)
            ui.click(368,638,'ACTION_RESULT request=2 success=true')
            guest.wait('NATIVE_APP org.ogen.actions: Exit(0)')
            # Results 7 and 14 each enqueue the next action from on_event.
            # The second continuation must run without another touch/console IO.
            guest.wait('ACTION_RESULT request=3 success=true')
            guest.wait('ACTION_RESULT request=4 success=true')
            guest.wait('NATIVE_APP org.ogen.actions: Exit(0)')
            ui.capture(label+'-chain-result-21')
            start=len(guest.output)
            ui.click(240,404,'ACTION_RESULT request=5 success=true')
            guest.wait('NATIVE_APP org.ogen.actions: Exit(0)')
            assert b'ACTION_REVIEW' not in guest.output[start:]
            assert b'NATIVE_APP org.ogen.counter' not in guest.output
            ui.capture(label+'-result-28')
            state=guest.desktop()
            assert b'app_content=Some(' in state and b'open_task_count=1' in state,state
            edge(ui,True);ui.capture(label+'-only-caller-in-rail')
            state=guest.desktop()
            assert b'screen=Applications' in state and b'open_task_count=1' in state,state
            assert b'KERNEL PANIC' not in guest.output and b'EL0_ABORT' not in guest.output
        finally: guest.close()
        # Same signed packages + remounted vault: remembered user consent is
        # persistent, while request/instance IDs are fresh and unforgeable.
        guest=Guest(kernel,label+'-remount',gic,graphics='ramfb')
        try:
            unlock(guest);ui=GuestUi(guest,resolve('480x800'))
            ui.swipe((420,420),(60,420),'UI: Applications')
            ui.launcher_app(8,'NATIVE_APP org.ogen.actions: Exit(0)')
            time.sleep(.4);start=len(guest.output)
            ui.click(240,404,'ACTION_RESULT request=1 success=true')
            guest.wait('NATIVE_APP org.ogen.actions: Exit(0)')
            assert b'ACTION_REVIEW' not in guest.output[start:]
            # Provisioning is guest mode: app private data is intentionally
            # ephemeral, while the encrypted OS consent remains persistent.
            # A fresh counter consequently chains 7 -> 14 -> 21 again.
            guest.wait('ACTION_RESULT request=2 success=true')
            guest.wait('ACTION_RESULT request=3 success=true')
            guest.wait('NATIVE_APP org.ogen.actions: Exit(0)')
            ui.capture(label+'-remount-result-21')
            # The real native privacy route must revoke the remembered pair.
            edge(ui)
            ui.click(442,30,'UI: Settings')
            ui.privacy_settings()
            ui.click(220,308,'UI_PRIVACY: Application(') # Actions sorts first.
            ui.click(420,190)
            ui.capture(label+'-privacy-grant')
            ui.click(408,238,'ACTION_GRANT_REVOKED')
            ui.capture(label+'-privacy-revoked')
            ui.click(112,638)
            guest.send('ui apps','UI: Applications');time.sleep(.4)
            ui.launcher_app(8,'NATIVE_APP org.ogen.actions: Exit(0)')
            ui.click(240,404,'ACTION_REVIEW request=4')
            ui.click(112,638,'NATIVE_APP org.ogen.actions: Exit(0)')
        finally: guest.close();os.environ.pop('GEN_OS_DISK',None)
    print(f'PASS GIC{gic}: native consent/cancel, headless signed EL0, denied out-of-scope resource, typed results and bounded chaining, remembered consent across encrypted remount and native privacy revocation',flush=True)

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--gic',type=int,choices=(2,3),default=3)
    args=parser.parse_args()
    if os.environ.get('GEN_OS_DISK'):parser.error('unset GEN_OS_DISK: a disposable disk is required')
    ARTIFACTS.mkdir(exist_ok=True);run(args.gic)
