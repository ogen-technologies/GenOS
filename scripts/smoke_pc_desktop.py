#!/usr/bin/env python3
"""Desktop render/interaction measurements on an owned disposable PC volume.

Guest CPU timings are emulator measurements, never physical display FPS.
Use the same profile, display, workload, frontend and accelerator for comparisons.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import tempfile
import time

from device_support.catalog import ROOT, load
from device_support.recipe import resolve_recipe
from device_support.pc import existing_prepared, prepare
from smoke_pc import Guest as NativeGuest
from smoke import Guest as SerialGuest
from smoke_apps import PASSWORD, tool, unlock
from ppm_to_png import convert, read_ppm
from smoke_ecosystem import await_visible_frame
from types import SimpleNamespace


class Guest(NativeGuest):
    def wait(self, pattern, timeout=12):
        end=time.monotonic()+timeout
        encoded=pattern.encode()
        while time.monotonic()<end:
            position=self.output.find(encoded,self.cursor)
            if position>=0:
                self.cursor=position+len(encoded)
                return
            if any(marker in self.output for marker in (b'SYSTEM_BOOT: StorageError', b'KERNEL PANIC',b'FAULT esr=')):
                raise AssertionError(self.output.decode(errors='replace'))
            if self.process.poll() is not None:
                raise AssertionError(f'QEMU stopped ({self.process.returncode}):\n'+self.output.decode(errors='replace'))
            self.drain(min(.1,max(0,end-time.monotonic())))
        raise AssertionError(f'timeout waiting for {pattern!r}:\n'+self.output.decode(errors='replace'))
    send = SerialGuest.send
    desktop = SerialGuest.desktop
    status = SerialGuest.status
    pointer = SerialGuest.pointer
    click = SerialGuest.click

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.cursor = 0


def rect(text, prefix):
    line = next(line for line in text.splitlines() if line.startswith(prefix))
    return tuple(int(v) for v in re.search(r' x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)', line).groups())


def interactions(guest, report, directory):
    def state(predicate):
        end = time.monotonic() + 20
        while time.monotonic() < end:
            text = guest.desktop().decode(errors='replace')
            if predicate(text):
                return text
            time.sleep(.15)
        raise AssertionError('Desktop state did not settle:\n' + text)

    logical=(guest.recipe.display.logical_width,guest.recipe.display.logical_height)
    physical=(guest.recipe.display.width,guest.recipe.display.height)
    def click(r):
        x, y, width, height = r
        center = (x + width // 2, y + height // 2)
        # A desktop mouse first crosses the target, then presses it. Keep
        # the absolute reposition out of the button-down report after a drag.
        guest.pointer(*center, dimensions=logical)
        guest.click(*center, dimensions=logical)

    def capture(name):
        ppm = directory / (name+'.ppm')
        guest.qmp('screendump', {'filename': str(ppm)})
        convert(ppm, report / (name+'.png'))
        return read_ppm(ppm)

    home = state(lambda text: 'screen=Home' in text and 'modal=None' in text)
    modern = 'DOCK_TARGET ' in home
    work = rect(home, 'DESKTOP_WORK ') if 'DESKTOP_WORK ' in home else (8,72,1264,560)
    left_work = (work[0],work[1],work[2]//2,work[3])
    def ready(text, app='Notes'):
        return bool(re.search(r'WINDOW_RECT app='+app+r' .*interactive=true', text))
    def dock(text, action):
        return rect(text, 'DOCK_TARGET action='+action+' ')

    def window(text, app):
        return rect(text, 'WINDOW_RECT app='+app+' ')

    def target(text, app, action):
        return rect(text, 'WINDOW_TARGET app='+app+' action='+action+' ')

    def search_ready(text):
        line=next((l for l in text.splitlines() if l.startswith('DESKTOP_SEARCH ')), '')
        return 'progress=' not in line or 'progress=1024 ' in line

    def drag(start, end):
        guest.pointer(*start, dimensions=logical)
        guest.pointer(*start, True, dimensions=logical, delay=.15)
        for step in range(1,5):
            guest.pointer(start[0]+(end[0]-start[0])*step//4,
                          start[1]+(end[1]-start[1])*step//4,
                          dimensions=logical, delay=.15)
        guest.pointer(*end, False, dimensions=logical, delay=.25)

    if modern:
        click(dock(home,'Desktop(Applications)'))
    else:
        x,y,w,h = rect(home, 'UI_RECT name=communication ')
        click((x+w+24,y,80,64))
    apps = state(lambda text: 'screen=Applications' in text and 'modal=None' in text and ('DESKTOP_APPLICATIONS ' not in text or 'DESKTOP_APPLICATIONS progress=1024 ' in text))
    capture('applications')
    line = next(line for line in apps.splitlines() if line.startswith('LIBRARY_RECT ') and 'item=App(Notes)' in line)
    click(rect(line, 'LIBRARY_RECT '))
    opened = state(lambda text: 'screen=Home' in text and re.search(r'WINDOW_RECT app=Notes .*interactive=true',text))
    capture('window')
    print('PC: applications et fenêtre native',flush=True)
    if modern:
        # Real guest pointer capture, native viewport replies and compositor.
        before = window(opened,'Notes')
        r=target(opened,'Notes','move'); start=(r[0]+r[2]//2,r[1]+r[3]//2)
        drag(start,(start[0]+50,start[1]+20))
        moved=state(lambda t: window(t,'Notes')[:2] != before[:2])
        assert window(moved,'Notes')[2:] == before[2:]
        before=window(moved,'Notes')
        r=target(moved,'Notes','resize');start=(r[0]+r[2]-4,r[1]+r[3]-4)
        drag(start,(start[0]-120,start[1]-80))
        resized=state(lambda t: window(t,'Notes')[2:] != before[2:])
        assert window(resized,'Notes')[0:2] == before[0:2]
        floating=window(resized,'Notes')
        click(target(resized,'Notes','maximize'))
        maximized=state(lambda t: ready(t) and 'maximized=true' in next(l for l in t.splitlines() if l.startswith('WINDOW_RECT app=Notes ')))
        assert window(maximized,'Notes')==work
        r=target(maximized,'Notes','move'); start=(r[0]+r[2]//2,r[1]+r[3]//2)
        drag(start,(start[0]-80,start[1]+80))
        restored_drag=state(lambda t: 'maximized=false' in next(l for l in t.splitlines() if l.startswith('WINDOW_RECT app=Notes ')))
        assert window(restored_drag,'Notes')[2:]==floating[2:]
        # Snap the same window with a second captured gesture.
        r=target(restored_drag,'Notes','move'); start=(r[0]+r[2]//2,r[1]+r[3]//2)
        drag(start,(10,180))
        snapped=state(lambda t: ready(t) and window(t,'Notes')==left_work)
        capture('snap-left')
        click(target(snapped,'Notes','maximize'))
        state(lambda t: ready(t) and window(t,'Notes')==work)
        click(target(guest.desktop().decode(errors='replace'),'Notes','maximize'))
        opened=state(lambda t: ready(t) and window(t,'Notes')!=work)
    click(rect(opened, 'WINDOW_TARGET app=Notes action=minimize '))
    minimized = state(lambda text: re.search(r'WINDOW_RECT app=Notes .*minimized=true', text))
    if modern:
        click(dock(minimized,'ResumeTask(Notes)'))
    else:
        task = next(line for line in minimized.splitlines() if line.startswith('OPEN_TASK ') and 'app=Notes' in line)
        click(rect(task, 'OPEN_TASK '))
    restored = state(lambda text: re.search(r'WINDOW_RECT app=Notes .*minimized=false .*interactive=true', text))
    click(rect(restored, 'WINDOW_TARGET app=Notes action=close '))
    state(lambda text: 'WINDOW_RECT app=Notes' not in text and 'screen=Home' in text)
    print('PC: déplacement, taille, ancrage et cycle de fenêtre',flush=True)
    if modern:
        home=state(lambda t:'screen=Home' in t and 'modal=None' in t)
        # Both pinned identities are real desktop applications, never the
        # mobile Communication sheet, and each remains one dock destination.
        for app in ('Contacts','Messages'):
            click(dock(home,'Launch('+app+')'))
            contact=state(lambda t: re.search(r'WINDOW_RECT app='+app+r' .*interactive=true',t))
            assert 'modal=Some(Communication)' not in contact
            assert contact.count('DOCK_TARGET action=Launch('+app+') ')==1
            capture('window-'+app.lower())
            click(target(contact,app,'close'))
            home=state(lambda t: 'WINDOW_RECT app='+app not in t and 'modal=None' in t)
        click(rect(home,'DESKTOP_OVERVIEW ') if 'DESKTOP_OVERVIEW ' in home else dock(home,'Desktop(Overview)'))
        overview=state(lambda t:'modal=Some(Controls)' in t and ('DESKTOP_OVERVIEW ' not in t or 'progress=1024' in next(l for l in t.splitlines() if l.startswith('DESKTOP_OVERVIEW '))))
        capture('overview')
        if 'DESKTOP_SEARCH ' in overview and 'progress=' in next(l for l in overview.splitlines() if l.startswith('DESKTOP_SEARCH ')):
            click(rect(overview,'DESKTOP_SEARCH '))
            searching=state(lambda t:'modal=Some(Controls)' in t and search_ready(t))
            assert rect(searching,'DESKTOP_SEARCH ')[2]>100
            capture('overview-search')
            click(rect(searching,'DESKTOP_KEYBOARD '))
            visual=state(lambda t:'focused=true visible=true' in next(l for l in t.splitlines() if l.startswith('DESKTOP_KEYBOARD ')))
            click(rect(visual,'DESKTOP_KEYBOARD '))
            state(lambda t:'focused=true visible=false' in next(l for l in t.splitlines() if l.startswith('DESKTOP_KEYBOARD ')))
            guest.qmp('send-key', {'keys':[{'type':'qcode','data':'esc'}], 'hold-time':40})
            state(lambda t:'progress=0 active=false' in next(l for l in t.splitlines() if l.startswith('DESKTOP_SEARCH ')))
            overview=state(lambda t:'modal=Some(Controls)' in t)
        click(dock(overview,'Desktop(Overview)'))
        home=state(lambda t:'modal=None' in t)
        click(dock(home,'Desktop(Applications)'))
        apps=state(lambda t:'screen=Applications' in t and ('DESKTOP_APPLICATIONS ' not in t or 'DESKTOP_APPLICATIONS progress=1024 ' in t))
        line=next(l for l in apps.splitlines() if l.startswith('LIBRARY_RECT ') and 'item=App(Settings)' in l)
        click(rect(line,'LIBRARY_RECT '))
        settings=state(lambda t:'modal=Some(Application(Settings))' in t and ready(t,'Settings'))
        capture('settings-window')
        nav=rect(settings,'SETTINGS_NAV screen=Setting(Connections) ')
        click(nav)
        settings=state(lambda t:'modal=Some(Application(Settings))' in t)
        capture('settings-connections')
        r=target(settings,'Settings','resize');start=(r[0]+r[2]-4,r[1]+r[3]-4)
        drag(start,(start[0]-260,start[1]-100))
        settings=state(lambda t:window(t,'Settings')[2]<1000)
        capture('settings-resized')
        print('PC: communications, supervision et Paramètres redimensionnables',flush=True)
        click(target(settings,'Settings','close'))
        home=state(lambda t:'WINDOW_RECT app=Settings' not in t and 'modal=None' in t)
        click(rect(home,'DESKTOP_SEARCH '))
        search=state(lambda t:search_ready(t) and 'focused=true visible=false' in next(l for l in t.splitlines() if l.startswith('DESKTOP_KEYBOARD ')))
        capture('physical-search')
        click(rect(search,'DESKTOP_KEYBOARD '))
        visual=state(lambda t:'focused=true visible=true' in next(l for l in t.splitlines() if l.startswith('DESKTOP_KEYBOARD ')))
        capture('visual-keyboard')
        click(rect(visual,'DESKTOP_KEYBOARD '))
        state(lambda t:'focused=true visible=false' in next(l for l in t.splitlines() if l.startswith('DESKTOP_KEYBOARD ')))
        guest.qmp('send-key', {'keys':[{'type':'qcode','data':'esc'}], 'hold-time':40})
        state(lambda t:'focused=false visible=false' in next(l for l in t.splitlines() if l.startswith('DESKTOP_KEYBOARD ')))
    guest.send('ui power-menu', 'POWER_')
    time.sleep(.5)
    capture('power')
    # Use the trusted menu action, never the restricted serial lock command.
    click(((logical[0]-64)//2, 410+(logical[1]-720)//2,64,64))
    asleep = state(lambda text: 'device_screen=Off' in text and 'covered=true' in text)
    assert 'WINDOW_RECT' not in asleep
    time.sleep(.5)
    _, _, black = capture('asleep')
    assert not any(black), 'sleep did not present a black security cover'
    guest.qmp('send-key', {'keys':[{'type':'qcode','data':'f12'}], 'hold-time':40})
    locked = state(lambda text: 'device_screen=Locked' in text and 'covered=true' in text)
    assert 'WINDOW_RECT' not in locked
    guest.temp = SimpleNamespace(name=str(directory))
    await_visible_frame(guest,physical)
    capture('locked')
    extra = ['window-move','native-resize','drag-maximized-restore','snap-left','desktop-contacts','desktop-messages','dock-deduplication','desktop-overview','host-settings-window','host-settings-resize','physical-search','explicit-visual-keyboard'] if modern else []
    if 'DESKTOP_OVERVIEW ' in home:
        extra.append('header-logo-overview')
    if 'DESKTOP_SEARCH ' in home and 'progress=' in next(l for l in home.splitlines() if l.startswith('DESKTOP_SEARCH ')):
        extra.append('overview-search-and-inline-keyboard')
    return extra+['mouse-applications', 'native-notes-window', 'minimize', 'resume', 'close', 'power-menu', 'sleep-black-cover', 'wake-locked-cover']


def process_cpu_seconds(process):
    """Linux process ticks include QEMU's vCPU and frontend worker threads."""
    stat = Path(f"/proc/{process.pid}/stat")
    if not stat.exists():
        return None
    fields = stat.read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def exercise_panel(guest, workload):
    """Toggle the real shell control and wait for each transition's final pose."""
    display = guest.recipe.display
    logical = display.logical_width, display.logical_height
    home = guest.desktop().decode()
    applications = workload == 'applications'
    prefix = 'DESKTOP_APPLICATIONS ' if applications else 'DESKTOP_OVERVIEW '
    x, y, w, h = rect(home, 'DOCK_TARGET action=Desktop(Applications) ' if applications else prefix)
    guest.send('ui stats-reset', 'GRAPHICS_STATS_RESET')
    cpu_start = process_cpu_seconds(guest.process)
    start = time.monotonic()
    for progress in (1024, 0) * 3:
        guest.click(x + w // 2, y + h // 2, dimensions=logical)
        deadline = time.monotonic() + 10
        while True:
            lines = guest.desktop().decode().splitlines()
            if any(line.startswith(prefix) and f'progress={progress}' in line.split() for line in lines):
                break
            if time.monotonic() >= deadline:
                raise AssertionError(f'{workload} did not reach {progress}')
            time.sleep(.05)
    duration = time.monotonic() - start
    cpu_end = process_cpu_seconds(guest.process)
    return duration, None if cpu_start is None or cpu_end is None else cpu_end - cpu_start


def run(kernel, label, exercise, screen="pc-fhd", acceleration="tcg", work_dir=None, workload='horizontal-pointer', gtk=False, reference_tree=None, gtk_gl=False):
    board = 'qemu-x86-64-uefi'
    device = load(board, root=reference_tree.resolve()) if reference_tree else load(board)
    recipe = resolve_recipe(device, 'default', screen, 'desktop')
    prepared = existing_prepared(recipe, kernel) if reference_tree else prepare(recipe, kernel)
    report = ROOT / 'artifacts/pc-uix' / label
    report.mkdir(parents=True, exist_ok=True)
    if work_dir is not None:
        work_dir.mkdir(mode=0o700,parents=True,exist_ok=True)
    # QMP stays in /tmp: sockaddr_un paths cannot exceed 107 bytes. Only the
    # fresh disk moves to the requested backing filesystem.
    with tempfile.TemporaryDirectory(prefix='ogen-pc-desktop-') as temporary, tempfile.TemporaryDirectory(prefix='ogen-pc-disk-',dir=work_dir) as disk_temporary:
        directory = Path(temporary)
        disk = Path(disk_temporary) / 'disposable.img'
        tool('provision', disk, directory / 'disposable.recovery', secret=PASSWORD)
        os.chmod(disk, 0o600)
        frontend = 'gtk-gl' if gtk_gl else 'gtk'
        visible = gtk or gtk_gl
        guest = Guest(recipe, prepared, disk, directory, network=False, acceleration=acceleration,
                      headless=not visible, frontend=frontend)
        try:
            # The native storage probe finishes after BOOT_READY. Wait for its
            # locked projection before typing into the disposable volume's UI.
            unlock(guest, ready_marker='SYSTEM_STATE: Locked')
            guest.send('ui display', 'DISPLAY_CONFIG')
            cpu_seconds = None
            if workload != 'horizontal-pointer':
                duration, cpu_seconds = exercise_panel(guest, workload)
            else:
                guest.send('ui stats-reset', 'GRAPHICS_STATS_RESET')
                start = time.monotonic()
                guest.send('ui bench', 'GRAPHICS_BENCH_STARTED')
                guest.wait('GRAPHICS_BENCH_DONE', timeout=100)
                duration = time.monotonic() - start
            guest.send('ui stats', 'UI_STATS')
            desktop = guest.desktop().decode(errors='replace')
            # Capture the actual GOP scanout; no personal volume or credential.
            time.sleep(.5)
            ppm = directory / 'home.ppm'
            guest.qmp('screendump', {'filename': str(ppm)})
            convert(ppm, report / 'native.png')
            text = guest.output.decode(errors='replace')
            statistics = [line for line in text.splitlines() if line.startswith((
                'GRAPHICS_STATS ', 'GRAPHICS_TIMING ', 'GRAPHICS_DISTRIBUTION ',
                'GRAPHICS_WORK ', 'UI_STATS ', 'TIMER_STATS ', 'DISPLAY_CONFIG '))]
            assert statistics and 'KERNEL PANIC' not in text
            assert 'FAULT esr=' not in text
            record = dict(schema=1, passed=True, hardware_measured=False,
                          physical_fps_measured=False, acceleration=acceleration,
                          physical=[recipe.display.width, recipe.display.height], logical=[recipe.display.logical_width, recipe.display.logical_height],
                          profile='Maximum', workload=workload, frontend=frontend if visible else 'headless', benchmark_wall_seconds=duration, qemu_cpu_seconds=cpu_seconds,
                          kernel_sha256=hashlib.sha256(Path(kernel).read_bytes()).hexdigest(),
                          statistics=statistics, desktop=desktop)
            if exercise:
                record['interactions'] = interactions(guest, report, directory)
            (report / 'native.json').write_text(json.dumps(record, indent=2) + '\n')
        finally:
            guest.close()
            (report / 'native.log').write_bytes(guest.output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--reference-tree', type=Path, help='validate an already packaged baseline against its original BSP sources')
    parser.add_argument('--kernel', required=True, type=Path)
    parser.add_argument('--label', required=True)
    parser.add_argument('--interactions', action='store_true')
    window = parser.add_mutually_exclusive_group()
    window.add_argument('--gtk', action='store_true', help='use the software GTK frontend')
    window.add_argument('--gtk-gl', action='store_true', help='use the OpenGL GTK frontend')
    parser.add_argument('--workload', choices=('horizontal-pointer', 'applications', 'overview'), default='horizontal-pointer')
    parser.add_argument('--screen', default='pc-fhd')
    parser.add_argument('--accel', choices=('tcg','kvm'), default='tcg')
    parser.add_argument('--work-dir',type=Path,help='parent for fresh disposable images, to exercise the backing filesystem')
    args = parser.parse_args()
    if not re.fullmatch(r'[a-z0-9-]+', args.label):
        parser.error('label must be a simple artifact name')
    run(args.kernel, args.label, args.interactions, args.screen, args.accel, args.work_dir, args.workload, args.gtk, args.reference_tree, args.gtk_gl)


if __name__ == '__main__':
    main()
