#!/usr/bin/env python3
"""One disposable ARM64 trace: search, live task rails, Controls and Communication."""
import argparse
import os
import re
import time

from build_kernel import build
from display_profiles import resolve
from graphics_backend import guest_failed, resolve_graphics
from smoke import ARTIFACTS, Guest, GuestUi


def key(guest, code, expected=None):
    guest.cursor = len(guest.output)
    guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': code}], 'hold-time': 20})
    if expected is not None:
        guest.wait(expected)
    time.sleep(.08)


def settled(guest, **fields):
    expected = [f'{name}={str(value).lower() if isinstance(value, bool) else value}'.encode()
                for name, value in fields.items()]
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        state = guest.desktop()
        if all(value in state for value in expected):
            return state
        time.sleep(.05)
    raise AssertionError(f'wrong UI state, expected {expected!r}: {state!r}')


def reorder_controls(ui, label):
    """Real held pointer reports exchange occupied cells and retain empty positions."""
    guest = ui.guest
    source = ui.control_point('Bluetooth')
    target = ui.control_point('Contrast')
    guest.pointer(*ui.point(*source), True, ui.dimensions, delay=.02)
    time.sleep(.5)
    guest.pointer(*ui.point(*source), dimensions=ui.dimensions, delay=.02)
    guest.pointer(*ui.point(*target), dimensions=ui.dimensions, delay=.02)
    time.sleep(.22)
    guest.screenshot(label + '-controls-grid-target', ui.dimensions)
    guest.pointer(*ui.point(*target), False, ui.dimensions, delay=.02)
    time.sleep(.25)
    assert ui.control_point('Bluetooth') == target, 'held drop must occupy the selected grid cell'
    assert ui.control_point('Contrast') == source, 'occupied cells exchange their identities'
    settled(guest, modal='Some(Controls)')
    guest.screenshot(label + '-controls-reordered', ui.dimensions)
    empty = ui.target('controls_grid_cell11')
    guest.pointer(*ui.point(*target), True, ui.dimensions, delay=.02)
    time.sleep(.5)
    guest.pointer(*ui.point(*target), dimensions=ui.dimensions, delay=.02)
    guest.pointer(*ui.point(*empty), dimensions=ui.dimensions, delay=.02)
    guest.pointer(*ui.point(*empty), False, ui.dimensions, delay=.02)
    time.sleep(.25)
    assert ui.control_point('Bluetooth') == empty, 'a free drop preserves its exact cell'
    assert ui.control_point('Contrast') == source, 'other positions do not compact'
    guest.screenshot(label + '-controls-free-placement', ui.dimensions)


def edge(ui, style='fast'):
    """Every accepted exit restores the latest activation context, including slow input."""
    guest = ui.guest
    bottom = ui.height - 3
    guest.pointer(*ui.point(240, bottom), True, ui.dimensions, delay=.02)
    if style == 'initial-hold':
        time.sleep(.3)
    if style == 'coalesced':
        guest.pointer(*ui.point(240, bottom - 160), False, ui.dimensions, delay=.02)
    else:
        lifts = range(20, 181, 20) if style == 'slow' else [40, 80, 120, 160]
        for lift in lifts:
            guest.pointer(*ui.point(240, bottom - lift), dimensions=ui.dimensions,
                          delay=.04 if style == 'slow' else .012)
        if style == 'pause':
            time.sleep(.15)
        guest.pointer(*ui.point(240, bottom - lift), False, ui.dimensions, delay=.02)
    time.sleep(.4)


def targets(guest):
    state = guest.desktop()
    parsed = []
    for match in re.finditer(rb'OPEN_TASK index=(\d+) app=(.+?) x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)', state):
        index, app, x, y, width, height = match.groups()
        parsed.append((app.decode(), tuple(map(int, (x, y, width, height)))))
    return state, parsed


def task_point(ui, app):
    direction = 1
    previous = None
    for _ in range(36):  # Bounded traversal of the 64-identity strip or rail.
        state, visible = targets(ui.guest)
        vx, top, vw, viewport_height = ui.rectangle('open_tasks_viewport', state)
        bottom = top + viewport_height
        for name, (x, y, width, height) in visible:
            if name == app:
                # Match the actual clipped target, not an off-screen icon.
                clipped_top, clipped_bottom = max(y, top), min(y + height, bottom)
                clipped_left, clipped_right = max(x, vx), min(x + width, vx + vw)
                if clipped_bottom - clipped_top >= 48 and clipped_right - clipped_left >= 48:
                    return (clipped_left + clipped_right) // 2, (clipped_top + clipped_bottom) // 2
        if visible == previous:
            direction = -direction
        previous = visible
        margin = min(24, viewport_height // 4)
        upper = (vx + vw // 2, top + margin)
        lower = (vx + vw // 2, bottom - margin)
        if b'screen=Home' in state:
            upper = (vx + 24, top + viewport_height // 2)
            lower = (vx + vw - 24, top + viewport_height // 2)
        ui.swipe(lower if direction > 0 else upper,
                 upper if direction > 0 else lower)
    raise AssertionError(f'{app} has no sufficiently visible task target: {state!r}')


def resume(ui, app, expected):
    ui.click(*task_point(ui, app), expected)


def hold(ui, point):
    ui.guest.pointer(*ui.point(*point), True, ui.dimensions)
    time.sleep(.6)
    ui.guest.pointer(*ui.point(*point), False, ui.dimensions)
    time.sleep(.25)


def close_task(ui, app):
    hold(ui, task_point(ui, app))
    settled(ui.guest, modal=f'Some(AppMenu({app}))')
    # The live-task menu puts Close immediately after Open. Selection uses the
    # ordinary keyboard owner, not a privileged lifecycle command.
    key(ui.guest, 'down')
    key(ui.guest, 'down')
    key(ui.guest, 'ret', f'TASK_CLOSE {app}: Ok(())')
    time.sleep(.4)


def close_all(ui, apps, retained=0):
    """Dismiss each live identity through the Home strip's real drop gesture."""
    guest = ui.guest
    settled(guest, screen='Home', modal='None', open_task_count=len(apps) + retained)
    start = len(guest.output)
    for index, app in enumerate(apps):
        x, y = task_point(ui, app)
        target = ui.rectangle('open_tasks_drop')
        guest.pointer(*ui.point(x, y), True, ui.dimensions)
        guest.pointer(*ui.point(x, y + 28), dimensions=ui.dimensions)
        time.sleep(.16)
        tx, ty, tw, th = target
        guest.pointer(*ui.point(tx + tw // 2, ty + th // 2), dimensions=ui.dimensions)
        time.sleep(.16)
        guest.screenshot(f'launcher-task-drop-{index}', ui.dimensions)
        assert ui.rectangle('open_tasks_drop') == target, 'drop target must keep its footprint'
        guest.pointer(*ui.point(tx + tw // 2, ty + th // 2), False, ui.dimensions)
        settled(guest, screen='Home', modal='None', open_task_count=len(apps) + retained - index - 1)
        time.sleep(.3)
    closed = re.findall(rb'TASK_CLOSE (.+?): Ok\(\(\)\)', guest.output[start:])
    assert set(closed) == {app.encode() for app in apps}, closed
    assert len(closed) == len(apps), 'each dropped identity closes exactly once'


def search_bursts(ui):
    guest = ui.guest
    trace = guest.qmp('trace-event-get-state', {'name': 'virtio_input_queue_full'})
    if any(event['state'] != 'unavailable' for event in trace):
        guest.qmp('trace-event-set-state', {'name': 'virtio_input_queue_full', 'enable': True})
    # Exercise the actual icon-only target and its rounded safe interior.
    # The old 224-unit capsule offsets must not become invisible hit targets.
    for dx, dy in [(0, 0), (16, 0), (-16, 0), (0, 16), (0, -16),
                   (12, 12), (-12, 12), (12, -12), (-12, -12)]:
        guest.send('ui home', 'UI: Home')
        time.sleep(.3)
        cx, cy = ui.target('search_button')
        for _ in range(2):
            guest.pointer(*ui.point(cx + dx, cy + dy), True, ui.dimensions, delay=.02)
            for j in range(120 if (dx, dy) == (0, 0) else 24):
                guest.pointer(*ui.point(cx + dx + j % 3, cy + dy + j % 2),
                              dimensions=ui.dimensions, delay=0)
            guest.pointer(*ui.point(cx + dx, cy + dy + 6), False, ui.dimensions, delay=.02)
            settled(guest, search_active=True)
    assert b'virtio_input_queue_full' not in guest.output, 'input transport dropped a complete report'


def widget_point(ui, slot):
    return ui.widget_point(slot)


def empty_side_search(ui, label):
    """An empty field inserts above the source, and does not replace it."""
    guest = ui.guest
    for command, screen in [('apps', 'Applications'), ('widgets', 'Widgets')]:
        guest.send(f'ui {command}', f'UI: {screen}')
        time.sleep(.35)
        search = ui.rectangle('search_button')
        communication = ui.rectangle('communication')
        clock = ui.rectangle('launcher_clock')
        assert search[1] + search[3] < clock[1], 'Search precedes the clock and other rail actions'
        ui.click_target('search_button')
        settled(guest, search_active=True)
        time.sleep(.3)
        # Hide the keyboard only, retaining the open, empty field and its source.
        key(guest, 'esc')
        settled(guest, search_active=True)
        time.sleep(.35)
        guest.screenshot(label + f'-{command}-search-empty', ui.dimensions)
        ui.click_target('search_field')
        guest.type_character('n')
        time.sleep(.25)
        key(guest, 'backspace')
        key(guest, 'esc')
        settled(guest, search_active=True)
        if command == 'apps':
            # Launch the original grid identity, not a replacement search row.
            ui.launcher_application('Notes', 'NATIVE_APP os.notes: Exit(0)')
            edge(ui)
            settled(guest, screen='Applications', search_active=True)
        else:
            ui.click(*widget_point(ui, 0), 'Some(WidgetEditor')
            key(guest, 'esc')
            settled(guest, screen='Widgets', modal='None', search_active=True)
        ui.click_target('search_close')
        settled(guest, search_active=False)
    guest.send('ui home', 'UI: Home')
    time.sleep(.35)
    close_task(ui, 'Notes')
    settled(guest, open_task_count=0)


def adaptive_customization(ui, label):
    guest = ui.guest
    guest.send('ui apps', 'UI: Applications')
    time.sleep(.35)
    assert b'UI_RECT name=library_add ' not in guest.desktop()
    x, y, width, height = ui.rectangle('apps_viewport')
    hold(ui, (x + width // 2, y + height - 16))
    assert b'UI_EDIT active=true' in guest.desktop()
    ui.click_target('library_add', 'Some(OrbitEditor)')
    for character in 'outils':
        guest.type_character(character)
        time.sleep(.05)
    ui.click_target('orbit_save')
    settled(guest, screen='Applications', modal='None')
    assert b'Category(CategoryId(1))' in guest.desktop()
    guest.screenshot(label + '-library-edit', ui.dimensions)
    ui.click_target('library_done')
    assert b'UI_EDIT active=false' in guest.desktop()

    guest.send('ui widgets', 'UI: Widgets')
    time.sleep(.35)
    assert b'UI_RECT name=widget_add ' not in guest.desktop()
    before = re.search(rb'layout=(.*?) orbit_level=', guest.desktop()).group(1)
    hold(ui, widget_point(ui, 0))
    state = guest.desktop()
    assert b'UI_EDIT active=true' in state
    assert re.search(rb'layout=(.*?) orbit_level=', state).group(1) == before
    ui.swipe(widget_point(ui, 0), widget_point(ui, 2))
    after = re.search(rb'layout=(.*?) orbit_level=', guest.desktop()).group(1)
    assert after != before, 'dropping in another rank must commit a reflow'
    bounds = re.search(rb'WIDGET_RECT slot=0 x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)', guest.desktop())
    assert bounds, 'widget geometry must be available'
    wx, wy, ww, wh = map(int, bounds.groups())
    step = (ui.rectangle('widgets_viewport')[2] + 12) // 4
    ui.swipe((wx + ww - 22, wy + wh - 22), (wx + ww - 22 - step, wy + wh - 22 - step))
    state = guest.desktop()
    resized = re.search(rb'WIDGET_RECT slot=0 x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)', state)
    assert resized and int(resized[3]) < ww and int(resized[4]) < wh, 'the corner gesture must resize both axes'
    assert b'UI_EDIT active=true' in state and b'modal=None' in state, 'resizing stays on the board'
    guest.screenshot(label + '-widgets-resized', ui.dimensions)
    guest.screenshot(label + '-widgets-edit', ui.dimensions)
    add, done = ui.rectangle('widget_add'), ui.rectangle('widget_done')
    assert add[0] + add[2] + 8 == done[0] and add[1] == done[1]
    ui.click(*widget_point(ui, 0), 'Some(WidgetEditor')
    time.sleep(.35)
    guest.screenshot(label + '-widget-customization', ui.dimensions)
    ui.click_target('widget_tags')
    time.sleep(.3)
    ui.wait_widget_tags(0)
    for character in 'pro':
        guest.type_character(character)
    key(guest, 'ret')
    ui.wait_widget_tags(1)
    guest.screenshot(label + '-widget-tags', ui.dimensions)
    ui.click_target('widget_tag_back')
    time.sleep(.25)
    key(guest, 'esc')
    settled(guest, modal='None', screen='Widgets')
    ui.click_target('widget_done')
    assert b'UI_RECT name=widget_add ' not in guest.desktop()
    ui.click_target('search_button')
    time.sleep(.3)
    for character in 'pr':
        guest.type_character(character)
    ui.click_target('tag_completion0')
    state=guest.desktop()
    assert b'screen=Widgets' in state and b'modal=None' in state and b'search_active=true' in state, 'completion filters without opening an editor'
    # The editor borrows a result, not the search input. A four-byte draft has
    # the same caret position as "pro ", exercising owner-aware cache keys.
    ui.click_target('search_result0', 'Some(WidgetEditor(Some(0)))')
    ui.click_target('widget_tags')
    ui.wait_widget_tags(1)
    for character in 'hors':
        guest.type_character(character)
        time.sleep(.04)
    ui.swipe((120, 30), (120, ui.height - 48), 'Some(Controls)')
    settled(guest, modal='Some(Controls)')
    ui.capture(label + '-tag-editor-covered')
    ui.swipe((240, ui.height - 12), (240, ui.height - 220))
    state = settled(guest, modal='Some(WidgetEditor(Some(0)))')
    assert re.search(rb'WIDGET_TAGS count=1 editing=true [^\r\n]*input_bytes=4', state), state
    ui.click_target('widget_tag_back')
    time.sleep(.25)
    key(guest, 'esc')
    state = settled(guest, screen='Widgets', modal='None', search_active=True)
    assert b'UI_RECT name=search_result0 ' in state and b'UI_RECT name=search_result1 ' not in state, 'the restored query must keep its original result'
    ui.swipe((120, 30), (120, ui.height - 48), 'Some(Controls)')
    ui.capture(label + '-tag-search-covered')
    ui.swipe((240, ui.height - 12), (240, ui.height - 220))
    settled(guest, screen='Widgets', modal='None', search_active=True)
    key(guest,'ret')
    guest.screenshot(label + '-widget-tag-filter',ui.dimensions)
    key(guest,'esc')
    settled(guest,modal='None',screen='Widgets')

    guest.send('ui settings', 'UI: Settings')
    time.sleep(.35)
    ui.setting('accessibility', 'UI: Setting(Accessibility)')
    ui.setting('hand', 'UI: Setting(Handedness)')
    ui.setting('hand.left')
    assert b'handedness=Left' in guest.desktop()
    guest.screenshot(label + '-handedness', ui.dimensions)
    guest.send('ui home', 'UI: Home')
    time.sleep(.35)
    # A rightward physical swipe now opens logical Applications.
    ui.swipe((60, 430), (420, 430), 'UI: Applications')
    state = settled(guest, screen='Applications')
    rail = ui.rectangle('launcher_rail', state)
    assert rail[0] > 240, 'left-handed app rail must be on the right'
    ui.click(rail[0] + rail[2] // 2, 190)
    settled(guest, screen='Home')
    guest.send('ui settings', 'UI: Settings')
    time.sleep(.35)
    ui.setting('accessibility', 'UI: Setting(Accessibility)')
    ui.setting('hand', 'UI: Setting(Handedness)')
    ui.setting('hand.right')
    guest.send('ui home', 'UI: Home')
    settled(guest, screen='Home', handedness='Right')
    time.sleep(.4)  # The Settings return must finish before holding a task.
    # Preferences opened a real Settings task. Close that identity before the
    # six native-app lifecycle trace instead of silently counting it as an app.
    close_task(ui, 'Settings')
    settled(guest, open_task_count=0)


def folder_search(ui, label):
    guest = ui.guest
    guest.send('ui apps', 'UI: Applications')
    time.sleep(.4)
    assert b'UI_RECT name=library_add ' not in guest.desktop(), 'normal library hides edit tools'
    hold(ui, ui.library_point(item='App(Notes)'))
    assert b'UI_EDIT active=true' in guest.desktop()
    # Group creation is exclusively a same-category drag, never a menu action.
    ui.click(*ui.library_point(item='Category(CategoryId(1))'), 'Some(OrbitEditor)')
    ui.orbit_action('CategoryApps(CategoryId(1))')
    ui.orbit_action('ToggleApp(Notes)')
    ui.orbit_action('ToggleApp(Camera)')
    key(guest, 'esc')
    settled(guest, screen='Applications', modal='None')
    time.sleep(.35)
    def shelf_point(app):
        state = guest.desktop()
        match = re.search(rb'LIBRARY_RECT index=\d+ item=App\(' + app.encode()
                          + rb'\).*? ix=(-?\d+) iy=(-?\d+) iw=(\d+) ih=(\d+) category=Some\(CategoryId\(1\)\) catalogue=false', state)
        assert match, (app, state)
        x, y, w, h = map(int, match.groups())
        return x + w // 2, y + h // 2
    ui.swipe(shelf_point('Notes'), shelf_point('Camera'))
    ui.click_target('library_done')
    ui.click(*ui.library_point(item='Folder(FolderId(1))'))
    settled(guest, orbit_level='Some(FolderId(1))', screen='Applications')
    time.sleep(.3)
    guest.screenshot(label + '-folder-inline', ui.dimensions)
    ui.click_target('search_button')
    settled(guest, search_active=True)
    guest.type_character('n')
    time.sleep(.3)
    guest.screenshot(label + '-folder-search', ui.dimensions)
    # Only Notes in this group matches the query. Selection must use its stable identity.
    ui.click_target('search_result0', 'NATIVE_APP os.notes: Exit(0)')
    edge(ui)
    settled(guest, orbit_level='Some(FolderId(1))', screen='Applications', search_active=True)
    ui.click_target('search_field')
    guest.type_character('o')
    key(guest, 'ret', 'NATIVE_APP os.notes: Exit(0)')
    edge(ui, 'slow')
    settled(guest, orbit_level='Some(FolderId(1))', search_active=True)
    # One tap on the visible close control dismisses contextual search.
    ui.click_target('search_close')
    settled(guest, orbit_level='Some(FolderId(1))', search_active=False)
    key(guest, 'esc')
    settled(guest, orbit_level='None', screen='Applications')
    time.sleep(.3)  # Closing overlay retains input ownership through its final frame.
    ui.click(32, 190)  # Blank rail space returns Home.
    settled(guest, screen='Home')


def run(args):
    display = resolve(args.screen)
    backend, node, _ = resolve_graphics(args.graphics, args.render_node)
    label = f'continuity-{backend}-{display.size}-gic{args.gic}'
    guest = Guest(build(args.gic, screen=args.screen), label, args.gic,
                  graphics=backend, rendernode=node)
    try:
        guest.wait('BOOT_READY', 40)
        guest.send('unlock', 'OK')
        ui = GuestUi(guest, display)
        search_bursts(ui)
        empty_side_search(ui, label)
        adaptive_customization(ui, label)
        folder_search(ui, label)
        for app in ['phone', 'contacts', 'camera', 'messages', 'atlas'] * 2:
            guest.send('ui apps', 'UI: Applications')
            time.sleep(.4)
            if app in ('contacts', 'messages'):
                # A catalogue shortcut opens the shared hub first. Its native
                # editor remains an embedded task, entered through the hub.
                ui.launcher_application(app.title(), 'Some(Communication)')
                settled(guest, modal='Some(Communication)', communication_route=app.title())
                time.sleep(.35)
                ui.click_target('communication_action', f'NATIVE_APP os.{app}: Exit(0)')
            else:
                ui.launcher_application(app.title(), f'NATIVE_APP os.{app}: Exit(0)')
            if app in ('phone', 'contacts', 'messages'):
                settled(guest, modal='Some(Communication)')
                time.sleep(.35)
            edge(ui)
            settled(guest, screen='Applications', modal='None')
        settled(guest, open_task_count=6)
        ui.click(32, 190)
        settled(guest, screen='Home', open_task_count=6)
        guest.screenshot(label + '-home-open-apps', ui.dimensions)
        assert not any(app in ('Phone', 'Contacts', 'Messages') for app, _ in targets(guest)[1])
        resume(ui, 'Camera', 'NATIVE_APP os.camera: Exit(0)')
        edge(ui, 'pause')
        settled(guest, screen='Home', modal='None', open_task_count=6)
        guest.send('ui apps', 'UI: Applications')
        time.sleep(.4)
        # Rail overflow is a vertical list, retaining all six identities.
        ui.swipe((32, 550), (32, 310))
        settled(guest, screen='Applications', open_task_count=6)
        guest.screenshot(label + '-rail-scrolled', ui.dimensions)
        ui.click(32, 190)
        settled(guest, screen='Home')
        # Pull from the lower quarter, well outside the small capsule.
        _, gy, _, _ = ui.rectangle('communication_gesture')
        ui.swipe((60, gy + 40), (60, 240), 'Some(Communication)')
        settled(guest, modal='Some(Communication)', open_task_count=6)
        ui.click_target('communication_calls', 'NATIVE_APP os.phone: Exit(0)')
        time.sleep(.35)
        ui.click_node(1)
        guest.type_character('1', 'NATIVE_APP os.phone: Exit(0)')
        key(guest, 'esc')
        settled(guest, modal='Some(Communication)')
        guest.screenshot(label + '-phone-embedded', ui.dimensions)
        ui.click_target('communication_history')
        ui.click_target('communication_missed_calls')
        settled(guest, modal='Some(Communication)', communication_route='Calls(History(Missed))')
        guest.screenshot(label + '-call-history', ui.dimensions)
        ui.click_target('communication_voicemail')
        settled(guest, modal='Some(Communication)')
        ui.click_target('communication_dial')
        time.sleep(.35)
        ui.swipe((100, 30), (100, ui.height - 100), 'Some(Controls)')
        settled(guest, modal='Some(Controls)')
        guest.screenshot(label + '-controls', ui.dimensions)
        reorder_controls(ui, label)
        ui.swipe((240, ui.height - 12), (240, ui.height - 220))
        settled(guest, modal='Some(Communication)')
        ui.click_target('communication_contacts')
        ui.click_target('communication_action', 'NATIVE_APP os.contacts: Exit(0)')
        time.sleep(.35)
        ui.click_node(31, 'NATIVE_APP os.contacts: Exit(0)')
        time.sleep(.35)
        ui.click_node(1)
        for character in 'ada':
            guest.type_character(character)
            time.sleep(.05)
        guest.screenshot(label + '-contact-inline', ui.dimensions)
        key(guest, 'esc')  # Keyboard first, then the app's native parent.
        key(guest, 'esc', 'NATIVE_APP os.contacts: Exit(0)')
        settled(guest, modal='Some(Communication)')
        ui.node_point(31)  # Await the native return to the contact list.
        ui.click_target('communication_messages')
        ui.click_target('communication_action', 'NATIVE_APP os.messages: Exit(0)')
        time.sleep(.35)
        ui.click_node(1)
        guest.type_character('1')
        key(guest, 'esc')
        ui.click_node(2)
        for character in 'bonjour':
            guest.type_character(character)
            time.sleep(.05)
        key(guest, 'esc')
        guest.screenshot(label + '-message-inline', ui.dimensions)
        settled(guest, modal='Some(Communication)')
        ui.click_target('communication_contacts')
        ui.click_target('search_button')
        settled(guest, search_active=True)
        guest.type_character('a')
        key(guest, 'esc')
        settled(guest, search_active=True, modal='Some(Communication)')
        ui.click_target('search_close')
        settled(guest, search_active=False, modal='Some(Communication)')
        # The closing gesture starts in the content, not on the clock row.
        _, by, _, _ = ui.rectangle('communication_body')
        ui.swipe((80, by + 100), (80, by + 380))
        settled(guest, screen='Home', modal='None')
        # Closure and privacy are tested during real live-task interactions.
        close_task(ui, 'Camera')
        settled(guest, open_task_count=5)
        close_all(ui, ['Notes', 'Atlas'], retained=3)
        guest.send('ui apps', 'UI: Applications')
        time.sleep(.4)
        ui.click(*ui.library_point(item='Folder(FolderId(1))'))
        time.sleep(.3)
        state = guest.desktop()
        entry = re.search(rb'GROUP_RECT item=App\(Notes\) x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)', state)
        assert entry, state
        x,y,w,h = map(int, entry.groups())
        ui.click(x+w//2,y+h//2, 'NATIVE_APP os.notes: Exit(0)')
        edge(ui)
        settled(guest, screen='Applications', modal='None', open_task_count=4)
        guest.pointer(*ui.point(32, 540), True, ui.dimensions, delay=.02)
        guest.pointer(*ui.point(32, 330), dimensions=ui.dimensions, delay=.02)
        guest.key('f12', 'DEVICE_SCREEN: Off')
        guest.pointer(*ui.point(32, 330), False, ui.dimensions, delay=.02)
        time.sleep(.35)
        blank = guest.screenshot(label + '-locked', ui.dimensions, expect_blank=True)
        assert not any(blank), 'locking during a rail gesture must clear private pixels'
        settled(guest, open_task_count=0, device_screen='Off')
        assert not guest_failed(guest.output), guest.output[-2000:]
        assert b'resume=true' in guest.output, 'a live task must resume without restarting'
        print(f'PASS {label}: burst input, folder search/refocus, six EL0 identities, rails, '
              'current return view, embedded Contacts/Messages/Phone, Controls grid reorder, closure and private clearing', flush=True)
    finally:
        guest.close()
        ARTIFACTS.mkdir(exist_ok=True)
        (ARTIFACTS / (label + '.log')).write_bytes(guest.output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--gic', type=int, choices=(2, 3), default=3)
    parser.add_argument('--screen', default='480x800')
    parser.add_argument('--graphics', choices=('auto', 'ramfb', 'virgl'), default='ramfb')
    parser.add_argument('--render-node')
    args = parser.parse_args()
    if os.environ.get('GEN_OS_DISK') or os.environ.get('GEN_OS_NETWORK'):
        parser.error('unset GEN_OS_DISK and GEN_OS_NETWORK: disposable local session only')
    ARTIFACTS.mkdir(exist_ok=True)
    run(args)


if __name__ == '__main__':
    main()
