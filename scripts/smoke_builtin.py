#!/usr/bin/env python3
"""EL0 apps, system gestures and guest privacy, with or without a local vault."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile
import time
from build_kernel import build
from display_profiles import resolve
from graphics_backend import resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi
from smoke_apps import PASSWORD, tool, unlock
from smoke_tasks import edge
from smoke_launcher_space import close_all, resume
from qemu_common import ROOT


def region(rgb, ui, left, top, right, bottom):
    x0,y0=ui.point(left,top);x1,y1=ui.point(right,bottom)
    width=ui.dimensions[0]
    return b''.join(rgb[(y*width+x0)*3:(y*width+x1)*3] for y in range(y0,y1))


def contact(ui):
    g=ui.guest
    empty=g.screenshot('builtin-empty-contacts',ui.dimensions)
    ui.click(420,164,'NATIVE_APP os.contacts: Exit(0)')
    for y,text in [(304,'alice'),(436,'012345')]:
        ui.click(180,y)
        for char in text:g.type_character(char,'NATIVE_APP os.contacts: Exit(0)')
        g.qmp('send-key',{'keys':[{'type':'qcode','data':'ret'}],'hold-time':20})
        time.sleep(.35)
    # Both fixtures lack a verified OGEN account: provisioning a local vault
    # alone must not authorize saving contacts. Drafts still belong to the app.
    ui.click(240,ui.height-200,'SETUP_STAGE: Some(Account)')
    g.key('esc','SETUP_STAGE: None')
    time.sleep(.5)
    return empty


def run(args):
    display=resolve(args.screen);backend,node,_=resolve_graphics(args.graphics,args.render_node)
    kernel=build(args.gic,screen=args.screen)
    with tempfile.TemporaryDirectory(prefix='ogen-builtin-') as directory:
        if args.secure:
            subprocess.run(['cargo','build','--locked','--offline','-p','gen-app-tool'],cwd=ROOT,check=True)
            folder=Path(directory);disk=folder/'system.img'
            tool('provision',disk,folder/'recovery',secret=PASSWORD);os.environ['GEN_OS_DISK']=str(disk)
        label=f'builtin-{backend}-gic{args.gic}'+('-vault' if args.secure else '-session')
        def boot(suffix=''):
            guest=Guest(kernel,label+suffix,args.gic,graphics=backend,rendernode=node)
            if args.secure:unlock(guest)
            else:guest.wait('BOOT_READY',30)
            ui=GuestUi(guest,display)
            if not args.secure:
                assert b'locked=true' in guest.status()
                guest.key('ret','DEVICE_SCREEN: Session')  # Explicit local lock-screen action.
                time.sleep(.3)
            return guest,ui
        guest,ui=boot()
        def launch(index, name):
            guest.send('ui apps','UI: Applications');time.sleep(.4)
            ui.launcher_app(index, f'NATIVE_APP os.{name}: Exit(0)')
        try:
            time.sleep(3)
            hidden=guest.screenshot(label+'-home-hidden',ui.dimensions)
            ui.click(16,500)
            shown=guest.screenshot(label+'-home-hint',ui.dimensions)
            time.sleep(2.8)
            faded=guest.screenshot(label+'-home-faded',ui.dimensions)
            crop=lambda rgb:region(rgb,ui,170,ui.height-10,310,ui.height-2)
            assert crop(hidden)!=crop(shown),'interaction must reveal the bar'
            assert crop(hidden)==crop(faded),'bar pixels must be cleared after fading'
            launch(4,'phone')
            empty_dial=guest.screenshot(label+'-phone-empty',ui.dimensions)
            for x in [132,240,348]:ui.click(x,ui.height-460,'NATIVE_APP os.phone: Exit(0)')
            dialled=ui.capture(label+'-phone')
            # Capture returns RGB; the dial string must survive native restarts.
            if dialled is None:dialled=guest.screenshot(label+'-phone',ui.dimensions)
            edge(ui,True);ui.capture(label+'-phone-parent')
            guest.send('ui home','UI: Home');time.sleep(.4)
            resume(ui, 'Phone', 'NATIVE_APP os.phone: Exit(0)')
            time.sleep(.6)
            resumed=guest.screenshot(label+'-phone-resumed',ui.dimensions)
            dial=lambda rgb:region(rgb,ui,40,160,440,224)
            assert dial(dialled)==dial(resumed)
            edge(ui)
            # The library executes native owners, not a diagnostic demo.
            for index,name in [(5,'contacts'),(2,'camera'),(6,'messages')]:
                launch(index,name)
                if name=='contacts':
                    empty_contacts=contact(ui)
                    saved_contact=guest.screenshot(label+'-contacts',ui.dimensions)
                elif name=='camera':
                    ui.click(396,ui.height-112,'NATIVE_APP os.camera: Exit(0)')
                    ui.click(240,ui.height-116,'NATIVE_APP os.camera: Exit(0)')
                    ui.capture(label+'-'+name)
                else:ui.capture(label+'-'+name)
                edge(ui)
            # Every app uses the same EL0 runtime, fields and keyboard.
            for name,index in [('atlas',1),('notes',3)]:
                launch(index,name)
                if name=='atlas':
                    ui.click(240,570,'NATIVE_APP os.atlas: Exit(0)')
                    ui.click(240,656,'NATIVE_APP os.atlas: Exit(0)')
                else:
                    ui.click(180,280)
                    for char in 'une note':guest.type_character(char,'NATIVE_APP os.notes: Exit(0)')
                    ui.capture(label+'-notes-keyboard')
                    guest.qmp('send-key',{'keys':[{'type':'qcode','data':'ret'}],'hold-time':20})
                    time.sleep(.35)
                ui.capture(label+'-'+name)
                edge(ui)
            guest.send('ui home','UI: Home');time.sleep(.4)
            close_all(ui, ['Atlas', 'Notes', 'Messages', 'Camera', 'Contacts', 'Phone'])
            launch(4,'phone')
            time.sleep(.6)
            reopened=guest.screenshot(label+'-phone-reopened',ui.dimensions)
            assert dial(dialled)==dial(reopened)
            assert b'resume=true' in guest.output
            if not args.secure:
                guest.send('lock','OK');guest.send('unlock','OK')
                guest.send('ui home','UI: Home');time.sleep(.3)
                launch(4,'phone');time.sleep(.6)
                cleared=guest.screenshot(label+'-phone-cleared',ui.dimensions)
                assert dial(dialled)!=dial(cleared),'lock must erase ephemeral app data'
            assert b'KERNEL PANIC' not in guest.output and b'Fault {' not in guest.output
        finally:guest.close()
        if args.secure:
            guest,ui=boot('-reboot')
            try:
                launch(4,'phone')
                time.sleep(.6)
                restored=guest.screenshot(label+'-phone-restored',ui.dimensions)
                # A local vault is not a verified account: guest application
                # records are encrypted in RAM and must not survive reboot.
                # Account persistence/isolation is covered by runtime tests.
                assert dial(dialled)!=dial(restored),'guest dial state leaked across reboot'
                assert dial(empty_dial)==dial(restored),'guest phone did not restart empty'
                edge(ui)
                launch(5,'contacts');time.sleep(.6)
                restored_contact=guest.screenshot(label+'-contacts-restored',ui.dimensions)
                contact_region=lambda rgb:region(rgb,ui,76,230,410,480)
                assert contact_region(saved_contact)!=contact_region(restored_contact),'guest contact draft leaked across reboot'
                assert contact_region(empty_contacts)==contact_region(restored_contact),'account-free draft unexpectedly became a saved contact'
            finally:guest.close()
        os.environ.pop('GEN_OS_DISK',None)
        print(f'PASS {label}: contextual bar, six native apps, editing, identity resume, bounded group closure, guest data isolation',flush=True)


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic',type=int,choices=(2,3),default=2)
    parser.add_argument('--screen',default='480x800')
    parser.add_argument('--graphics',choices=('auto','ramfb','virgl'),default='ramfb')
    parser.add_argument('--render-node')
    parser.add_argument('--secure',action='store_true')
    args=parser.parse_args()
    if os.environ.get('GEN_OS_DISK'):parser.error('unset GEN_OS_DISK: test creates its own disposable vault')
    ARTIFACTS.mkdir(exist_ok=True);run(args)
