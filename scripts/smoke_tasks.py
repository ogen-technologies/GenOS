#!/usr/bin/env python3
"""Signed task lifecycle: current parents, stable resumes, closure and native Back."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
from build_kernel import build
from display_profiles import resolve
from graphics_backend import resolve_graphics
from qemu_common import ROOT, TARGET
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock
from smoke_launcher_space import close_task, edge as exit_edge, resume, settled, targets, task_point


def edge(ui, hold=False):
    # Existing callers may request a hold; it changes the input trace only.
    exit_edge(ui, 'pause' if hold else 'fast')


def run(args):
    display=resolve(args.screen);backend,node,_=resolve_graphics(args.graphics,args.render_node)
    kernel=build(args.gic,screen=args.screen)
    subprocess.run(['cargo','build','--locked','--offline','-p','gen-app-tool'],cwd=ROOT,check=True)
    subprocess.run(['cargo','build','--locked','--offline','--release','--target',TARGET,'--target-dir','target/user','-p','gen-user-counter'],cwd=ROOT,check=True)
    with tempfile.TemporaryDirectory(prefix='ogen-tasks-') as directory:
        folder=Path(directory);key=folder/'publisher.sealed';recovery=folder/'publisher.recovery';disk=folder/'system.img'
        tool('keygen',key,recovery);tool('provision',disk,folder/'device.recovery',secret=PASSWORD)
        # Two identities running the same signed test ELF: verify switching
        # never sends an activation to the neighbouring icon or wrong instance.
        (folder/'icons').mkdir()
        for theme in ('dark','light'):
            (folder/'icons'/f'{theme}.svg').write_bytes((ROOT/'user/counter/icons'/f'{theme}.svg').read_bytes())
        for i in range(2):
            name='manifest-integrations.json' if i==0 else 'manifest.json'
            manifest=json.loads((ROOT/'user/counter'/name).read_text())
            manifest['bundle']=f'org.ogen.counter{i}';manifest['name']=f'Compteur {i+1}'
            path=folder/f'manifest{i}.json';path.write_text(json.dumps(manifest))
            package=folder/f'counter{i}.ogenapp'
            tool('pack',path,ROOT/f'target/user/{TARGET}/release/gen-user-counter',key,recovery,package)
            inspected=json.loads(tool('inspect',package))
            assert bool(inspected['integration']['actions']) == (i==0)
            assert bool(inspected['integration']['icons']) == (i==0)
            tool('install',disk,package,inspected['publisher'],secret=PASSWORD)
        os.environ['GEN_OS_DISK']=str(disk)
        label=f'tasks-{backend}-{display.width}x{display.height}-gic{args.gic}'
        guest=Guest(kernel,label,args.gic,graphics=backend,rendernode=node)
        try:
            unlock(guest);ui=GuestUi(guest,display)

            def app_tap(x, y, app, source):
                start = len(guest.output)
                ui.click(x, y, f'NATIVE_APP org.ogen.counter{app}: Exit(0)')
                guest.wait('\n')
                lines = re.findall(rb'NATIVE_APP [^\r\n]+', guest.output[start:])
                assert lines and f'image={source}'.encode() in lines[-1], lines

            ui.swipe((420,420),(60,420),'UI: Applications')
            app_tap(419,312,0,'verified')
            app_tap(240,448,0,'resident')
            ui.capture(label+'-app')
            edge(ui)
            settled(guest, screen='Applications', modal='None', open_task_count=1)
            _, visible = targets(guest)
            first_id = visible[0][0]
            ui.capture(label+'-return-apps')
            app_tap(125,420,1,'verified')
            edge(ui,True)
            settled(guest, screen='Applications', modal='None', open_task_count=2)
            _, visible = targets(guest)
            second_id = next(name for name, _ in visible if name != first_id)
            app_tap(*task_point(ui, first_id),0,'resident')
            ui.capture(label+'-resumed-from-rail')
            edge(ui)
            settled(guest, screen='Applications', modal='None')
            guest.send('ui home', 'UI: Home'); time.sleep(.4)
            app_tap(*task_point(ui, first_id),0,'resident')
            edge(ui)
            settled(guest, screen='Home', modal='None')
            # Close both identities through their ordinary live-task menus.
            # A closed image must be verified again on the next launch.
            close_task(ui, first_id)
            settled(guest, open_task_count=1)
            close_task(ui, second_id)
            settled(guest, open_task_count=0)
            ui.capture(label+'-closed')
            guest.send('ui apps', 'UI: Applications'); time.sleep(.4)
            app_tap(419,312,0,'verified')
            edge(ui)
            ui.click(442,30,'UI: Settings')
            ui.privacy_settings()
            # Native back recognition, including coalesced edge reports and
            # the longer inset gesture. Neither is an app/window dismissal.
            for start,end in [(8,68),(72,242)]:
                guest.pointer(*ui.point(start,310),True,ui.dimensions,delay=.025)
                guest.pointer(*ui.point(end,312),False,ui.dimensions,delay=.025)
                time.sleep(.4)
                assert b'screen=Setting(Privacy)' in guest.desktop()
                ui.setting('privacy.apps', 'UI: Privacy')
            edge(ui,True);ui.capture(label+'-settings-parent')
            guest.send('ui home', 'UI: Home'); time.sleep(.4)
            resume(ui, 'Settings', 'UI: Privacy')
            edge(ui)
            assert b'screen=Home' in guest.desktop()
            for command, page in [('widgets','Widgets'), ('home','Home')]:
                guest.send('ui '+command, 'UI: '+page); time.sleep(.4)
                ui.click(442,30,'UI: Settings')
                edge(ui)
                assert ('screen='+page).encode() in guest.desktop()
            # OGSC/4 child route -> native Back event -> real EL0 parent scene.
            guest.send('ui apps', 'UI: Applications'); time.sleep(.4)
            ui.launcher_application('Contacts', 'Some(Communication)')
            settled(guest, modal='Some(Communication)', communication_route='Contacts')
            time.sleep(.35)
            ui.click_target('communication_action', 'NATIVE_APP os.contacts: Exit(0)')
            time.sleep(.5)
            root=guest.screenshot(label+'-contacts-root',ui.dimensions)
            ui.click_node(31,'NATIVE_APP os.contacts: Exit(0)')
            time.sleep(.35)  # Finish the embedded native route's entrance.
            guest.cursor=len(guest.output)
            guest.pointer(*ui.point(8,310),True,ui.dimensions,delay=.025)
            guest.pointer(*ui.point(68,312),False,ui.dimensions,delay=.025)
            guest.wait('NATIVE_APP os.contacts: Exit(0)')
            time.sleep(.4)
            parent=guest.screenshot(label+'-contacts-back',ui.dimensions)
            # Content only; battery/date and the touch-up glow are independent.
            x0,y0=ui.point(24,300);x1,y1=ui.point(456,450)
            content=lambda image:b''.join(image[(y*display.width+x0)*3:(y*display.width+x1)*3] for y in range(y0,y1))
            assert content(root)==content(parent), 'native Back must restore the contact list'
            assert b'resume=true' in guest.output, 'existing task must resume, not restart'
            assert b'KERNEL PANIC' not in guest.output and b'GRAPHICS_FAILED' not in guest.output
            print(f'PASS {label}: legacy/extended signed apps and SVGs, verified/resident/evicted images, Home/rail identity and closure, Settings back gestures and EL0 child Back',flush=True)
        finally:
            guest.close();os.environ.pop('GEN_OS_DISK',None)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic',type=int,choices=(2,3),default=3)
    parser.add_argument('--screen',default='phone-qhd')
    parser.add_argument('--graphics',choices=('auto','ramfb','virgl'),default='auto')
    parser.add_argument('--render-node')
    args=parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'): parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: this test creates a disposable device')
    ARTIFACTS.mkdir(exist_ok=True);run(args)
