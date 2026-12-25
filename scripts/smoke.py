#!/usr/bin/env python3
"""Boot integration: real ELF, real MMU faults, serial services, QEMU screenshots."""
import argparse
import json
import os
from pathlib import Path
import re
import selectors
import subprocess
import tempfile
import time
from check_elf import check
from ppm_to_png import convert, read_ppm
from qemu_common import ROOT, command
from graphics_backend import cache_environment
from build_kernel import build
from display_profiles import resolve

ARTIFACTS = ROOT / "artifacts"


def absolute_coordinate(pixel, extent):
    """Exact inverse of HAL's floor(raw * (extent - 1) / 32767)."""
    assert 1 < extent <= 8192 and 0 <= pixel < extent
    return (pixel * 32767 + extent - 2) // (extent - 1)


class Guest:
    def __init__(self, kernel, label, gic=2, *, graphics="ramfb", rendernode="/dev/dri/renderD128", clock_start=None, allow_reboot=False, scanout=False, machine_args=None):
        self.label = label
        self.graphics = graphics
        self.temp = tempfile.TemporaryDirectory(prefix="gen-os-qemu-")
        # Named pipes also work in sandboxes that prohibit all socket binding.
        self.qmp_path = str(Path(self.temp.name) / "qmp")
        os.mkfifo(self.qmp_path + ".in", 0o600)
        os.mkfifo(self.qmp_path + ".out", 0o600)
        self.qmp_read = os.open(self.qmp_path + ".out", os.O_RDWR | os.O_NONBLOCK)
        self.qmp_write = os.open(self.qmp_path + ".in", os.O_RDWR | os.O_NONBLOCK)
        self.qmp_buffer = b""
        self.qmp_ready = False
        display = "egl-headless,rendernode=" + rendernode if graphics == "virgl" else "none"
        if machine_args is None:
            machine_args = command(kernel, gic, graphics=graphics, allow_reboot=allow_reboot) + ["-serial", "stdio", "-display", display]
        args = [*machine_args, "-qmp", f"pipe:{self.qmp_path}"]
        self.scanout_path = str(Path(self.temp.name) / "scanout")
        if scanout:
            # Private Unix socket, no network listener. EGL feeds this display
            # observer; QMP screendump cannot read SCANOUT_TEXTURE in QEMU 8.2.
            args += ["-vnc", "unix:" + self.scanout_path]
        if clock_start is not None:
            # Deterministic clocks for before/after pixel comparisons only.
            from datetime import datetime
            start = datetime.fromisoformat(clock_start).isoformat()
            args += ["-rtc", "base=" + start + ",clock=vm"]
        self.process = subprocess.Popen(args, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0, env=cache_environment())
        self.selector = selectors.DefaultSelector()
        self.selector.register(self.process.stdout, selectors.EVENT_READ)
        self.output = b""
        self.cursor = 0

    def wait(self, pattern, timeout=12):
        end = time.monotonic() + timeout
        encoded = pattern.encode()
        while time.monotonic() < end:
            position = self.output.find(encoded, self.cursor)
            if position >= 0:
                self.cursor = position + len(encoded)
                return
            if self.process.poll() is not None:
                raise AssertionError(f"QEMU stopped ({self.process.returncode}):\n{self.output.decode(errors='replace')}")
            for key, _ in self.selector.select(min(0.1, max(0, end - time.monotonic()))):
                chunk = os.read(key.fileobj.fileno(), 65536)
                if chunk:
                    self.output += chunk
        raise AssertionError(f"timeout waiting for {pattern!r}:\n{self.output.decode(errors='replace')}")

    def send(self, text, expected):
        self.cursor = len(self.output)
        self.process.stdin.write(text.encode() + b"\n")
        self.process.stdin.flush()
        self.wait(expected)
        self.wait("gen> ")

    def key(self, qcode, expected):
        self.cursor = len(self.output)
        self.qmp("send-key", {"keys": [{"type": "qcode", "data": qcode}], "hold-time": 20})
        self.wait(expected)

    def type_character(self, character, expected=None):
        """Literal ASCII fixture text on the guest's default French keyboard."""
        assert len(character) == 1 and (character.isascii() and (character.isalnum() or character == ' '))
        lower = character.lower()
        qcode = {'a': 'q', 'q': 'a', 'z': 'w', 'w': 'z', 'm': 'semicolon', ' ': 'spc'}.get(lower, lower)
        keys = ([{'type': 'qcode', 'data': 'shift'}] if character.isdigit() or character.isupper() else [])
        keys.append({'type': 'qcode', 'data': qcode})
        self.cursor = len(self.output)
        self.qmp('send-key', {'keys': keys, 'hold-time': 20})
        if expected is not None:
            self.wait(expected)

    def pointer(self, x, y, down=None, dimensions=(480, 800), delay=0.05):
        width, height = dimensions
        assert 0 <= x < width and 0 <= y < height
        events = [
            {"type": "abs", "data": {"axis": "x", "value": absolute_coordinate(x, width)}},
            {"type": "abs", "data": {"axis": "y", "value": absolute_coordinate(y, height)}},
        ]
        if down is not None:
            events.append({"type": "btn", "data": {"button": "left", "down": down}})
        self.qmp("input-send-event", {"events": events})
        if delay:
            time.sleep(delay)

    def click(self, x, y, expected=None, dimensions=(480, 800)):
        self.cursor = len(self.output)
        self.pointer(x, y, True, dimensions)
        self.pointer(x, y, False, dimensions)
        if expected is not None:
            self.wait(expected)
        # Allow the 240 ms transition to settle before the next interaction.
        time.sleep(0.3)

    def swipe(self, start, end, expected=None):
        self.cursor = len(self.output)
        self.pointer(*start, True)
        for step in range(1, 5):
            self.pointer(start[0] + (end[0]-start[0])*step//4,
                         start[1] + (end[1]-start[1])*step//4)
        self.pointer(*end, False)
        if expected:
            self.wait(expected)
        time.sleep(0.3)

    def drag(self, start, end):
        self.pointer(*start, True)
        time.sleep(0.5)
        self.pointer(*end)
        self.pointer(*end, False)
        time.sleep(0.15)

    def desktop(self):
        start = len(self.output)
        self.send("ui desktop", "DESKTOP")
        return self.output[start:]

    def status(self):
        start = len(self.output)
        self.send("status", "GEN OS / development")
        return self.output[start:]

    def qmp_response(self, timeout=5):
        end = time.monotonic() + timeout
        with selectors.DefaultSelector() as ready:
            ready.register(self.qmp_read, selectors.EVENT_READ)
            while time.monotonic() < end:
                if b"\n" in self.qmp_buffer:
                    line, self.qmp_buffer = self.qmp_buffer.split(b"\n", 1)
                    return json.loads(line)
                if ready.select(0.1):
                    self.qmp_buffer += os.read(self.qmp_read, 65536)
        raise AssertionError("QMP response timeout")

    def qmp(self, operation, arguments=None, *, timeout=5):
        if not self.qmp_ready:
            greeting = self.qmp_response()
            assert "QMP" in greeting
            self.qmp_ready = True
            self.qmp("qmp_capabilities")
        request = {"execute": operation}
        if arguments is not None:
            request["arguments"] = arguments
        os.write(self.qmp_write, json.dumps(request).encode() + b"\n")
        while True:
            response = self.qmp_response(timeout)
            if "event" in response:
                continue
            assert "error" not in response, response
            return response.get("return")

    def screenshot(self, name, dimensions=(480, 800), *, expect_blank=False):
        path = ARTIFACTS / (name + ".ppm")
        if self.graphics == "virgl":
            self.send("ui capture", "CAPTURE: Ok")
            raw = path.with_suffix(".raw")
            width, height = dimensions
            try:
                # QHD/4K readback writes tens of MB to the host filesystem.
                # This diagnostic timeout does not alter any guest deadline.
                self.qmp("pmemsave", {"val": 0x48000000, "size": width * height * 4,
                                     "filename": str(raw)}, timeout=30)
                data = raw.read_bytes()
                rgb = bytearray(width * height * 3)
                rgb[0::3], rgb[1::3], rgb[2::3] = data[2::4], data[1::4], data[0::4]
                path.write_bytes(f"P6\n{width} {height}\n255\n".encode() + rgb)
            finally:
                raw.unlink(missing_ok=True)
        else:
            self.qmp("screendump", {"filename": str(path)})
        width, height, rgb = read_ppm(path)
        assert (width, height) == dimensions, (width, height)
        if expect_blank:
            assert not any(rgb), "sleeping framebuffer contains visible pixels"
        else:
            assert len(set(rgb)) > 10, "blank framebuffer"
        convert(path, path.with_suffix(".png"))
        path.unlink()  # Only retain the compressed capture, not its raw duplicate.
        return rgb

    def close(self):
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                # A fault probe may leave QEMU unresponsive to graceful stop.
                # Reap only this owned child; never leak a busy emulator.
                self.process.kill()
                self.process.wait(timeout=5)
        os.close(self.qmp_read)
        os.close(self.qmp_write)
        self.selector.close()
        self.process.stdin.close()
        self.process.stdout.close()
        ARTIFACTS.mkdir(exist_ok=True)
        (ARTIFACTS / (self.label + ".log")).write_bytes(self.output)
        self.temp.cleanup()



class GuestUi:
    """Logical UI coordinates shared by software and native-resolution GPU tests."""
    def __init__(self, guest, display):
        self.guest = guest
        self.dimensions = (display.width, display.height)
        self.height = display.logical_height
        report = re.search(rb"DISPLAY_CONFIG[^\r\n]+", guest.output)[0]
        self.viewport = tuple(map(int, re.search(
            rb"viewport=(\d+),(\d+),(\d+)x(\d+)", report).groups()))

    def point(self, x, y):
        left, top, width, height = self.viewport
        return (left + (2 * x + 1) * width // 960,
                top + (2 * y + 1) * height // (2 * self.height))

    def click(self, x, y, expected=None):
        self.guest.click(*self.point(x, y), expected, self.dimensions)

    def swipe(self, start, end, expected=None):
        self.guest.cursor = len(self.guest.output)
        self.guest.pointer(*self.point(*start), True, self.dimensions)
        for step in range(1, 5):
            x = start[0] + (end[0] - start[0]) * step // 4
            y = start[1] + (end[1] - start[1]) * step // 4
            self.guest.pointer(*self.point(x, y), dimensions=self.dimensions)
        self.guest.pointer(*self.point(*end), False, self.dimensions)
        if expected:
            self.guest.wait(expected)
        time.sleep(.3)

    def launcher_app(self, index, expected=None):
        self.click(*self.library_point(index=index), expected)

    def launcher_application(self, app, expected=None):
        self.click(*self.library_point(item=f'App({app})'), expected)

    def library_point(self, *, index=None, item=None):
        """Find a stable identity in the current folder and reveal its icon."""
        assert (index is None) != (item is None)
        for _ in range(12):
            state = self.guest.desktop()
            entries = re.finditer(
                rb'LIBRARY_RECT index=(\d+) item=(.+?) x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)'
                rb' ix=(-?\d+) iy=(-?\d+) iw=(\d+) ih=(\d+)', state)
            found = None
            for entry in entries:
                values = entry.groups()
                if (index is not None and int(values[0]) == index
                        or item is not None and values[1].decode() == item):
                    found = tuple(map(int, values[6:]))
                    break
            assert found is not None, (index, item, state)
            x, y, width, height = found
            vx, vy, vw, vh = self.rectangle('apps_viewport', state)
            if vy <= y and y + height <= vy + vh:
                return x + width // 2, y + height // 2
            cx = vx + vw // 2
            if y < vy:
                self.swipe((cx, vy + 40), (cx, vy + vh - 40))
            else:
                self.swipe((cx, vy + vh - 40), (cx, vy + 40))
        raise AssertionError(f'library target did not become visible: {index}, {item}')

    def rectangle(self, name, state=None):
        """Read public geometry; never reproduce the renderer's placement."""
        if state is None:
            state = self.guest.desktop()
        match = re.search(
            rb'UI_RECT name=' + re.escape(name.encode())
            + rb' x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)', state)
        assert match, (name, state)
        return tuple(map(int, match.groups()))

    def target(self, name, state=None):
        x, y, width, height = self.rectangle(name, state)
        assert width > 0 and height > 0, (name, x, y, width, height)
        point = x + width // 2, y + height // 2
        assert 0 <= point[0] < 480 and 0 <= point[1] < self.height, (name, point)
        return point

    def click_target(self, name, expected=None):
        self.click(*self.target(name), expected)

    def widget_point(self, slot):
        state = self.guest.desktop()
        match = re.search(rb'WIDGET_RECT slot=' + str(slot).encode()
                          + rb' x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)', state)
        assert match, state
        x, y, width, height = map(int, match.groups())
        return x + width // 2, y + height // 2

    def wait_widget_tags(self, count):
        deadline = time.monotonic() + 5
        observed = b''
        while time.monotonic() < deadline:
            state = self.guest.desktop()
            match = re.search(rb'WIDGET_TAGS count=(\d+) editing=(true|false)[^\r\n]*', state)
            observed = match[0] if match else b'no active tag editor'
            if match and int(match[1]) == count and match[2] == b'true':
                return
            time.sleep(.05)
        raise AssertionError(f'tag count {count} not reached: {observed!r}')

    def setting(self, key, expected=None):
        """Reveal a native setting from the guest's public catalogue geometry."""
        for _ in range(12):
            state = self.guest.desktop()
            x, y, width, height = self.rectangle('settings_' + key, state)
            vx, vy, vw, vh = self.rectangle('settings_viewport', state)
            if vy <= y and y + height <= vy + vh:
                return self.click(x + width // 2, y + height // 2, expected)
            cx = vx + vw // 2
            if y < vy:
                self.swipe((cx, vy + 40), (cx, vy + vh - 40))
            else:
                self.swipe((cx, vy + vh - 40), (cx, vy + 40))
        raise AssertionError(f'setting did not become visible: {key}')

    def privacy_settings(self):
        self.setting('privacy', 'UI: Setting(Privacy)')
        self.setting('privacy.apps', 'UI: Privacy')

    def node_point(self, node, state=None):
        """The guest only exposes visible interactive bounds, never field text."""
        supplied = state is not None
        deadline = time.monotonic() + 3
        while True:
            if not supplied:
                state = self.guest.desktop()
            match = re.search(
                rb'NODE_RECT id=' + str(node).encode()
                + rb' x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)', state)
            if match or supplied or time.monotonic() >= deadline:
                break
            # A native transition owns input until its final frame. Await its
            # actual target instead of tapping through a moving child view.
            time.sleep(.05)
        assert match, (node, state)
        x, y, width, height = map(int, match.groups())
        assert width > 0 and height > 0, (node, state)
        return x + width // 2, y + height // 2

    def click_node(self, node, expected=None):
        self.click(*self.node_point(node), expected)

    def menu_action(self, action, expected=None):
        state = self.guest.desktop()
        match = re.search(
            rb'MENU_RECT action=' + re.escape(action.encode())
            + rb' x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)', state)
        assert match, (action, state)
        x, y, width, height = map(int, match.groups())
        self.click(x + width // 2, y + height // 2, expected)

    def orbit_action(self, action, expected=None):
        state = self.guest.desktop()
        match = re.search(
            rb'ORBIT_RECT action=' + re.escape(action.encode())
            + rb' x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)', state)
        assert match, (action, state)
        x, y, width, height = map(int, match.groups())
        self.click(x + width // 2, y + height // 2, expected)

    def control_point(self, control):
        # Favorites and the scrolling grid share their real projection with
        # the guest input owner. Pinning, handedness and labels may move them.
        state = self.guest.desktop()
        match = re.search(
            rb'CONTROL_RECT control=' + re.escape(control.encode())
            + rb' x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)', state)
        assert match, (control, state)
        x, y, width, height = map(int, match.groups())
        assert width > 0 and height > 0, (control, state)
        return x + width // 2, y + height // 2

    def capture(self, name):
        time.sleep(3)  # Let any diagnostic notice expire.
        self.guest.screenshot(name, self.dimensions)


def functional_boot(kernel, gic):
    label = "qemu" if gic == 2 else "qemu-gic3"
    guest = Guest(kernel, label + "-boot", gic)
    try:
        guest.wait("MMU: ON")
        guest.wait("DISPLAY: 480x800")
        guest.wait("INPUT: ready")
        guest.wait(f"INTERRUPTS: GICv{gic}")
        guest.wait("EL0: 4 private resident images")
        guest.wait("BOOT_READY")
        guest.wait("gen> ")
        boot = guest.screenshot(label + "-01-boot")
        # Exercise the empty-queue -> sleep -> wake boundary at varied offsets
        # from the timer. Each read-only request must finish without a second
        # input to wake an accidentally parked service actor.
        for trial in range(48):
            time.sleep((trial % 7) * .001)
            guest.send("status", "GEN OS / development")
        for line, expected in [
            ("try", "DENIED: Locked"), ("unlock", "OK"), ("try", "DENIED: NoGrant"),
            ("allow once 60", "OK"), ("try", "UNAVAILABLE:"), ("try", "DENIED: Exhausted"),
            ("kill on", "OK"), ("allow always 60", "OK"), ("try", "DENIED: KillSwitch"),
            ("kill off", "OK"), ("lock", "OK"), ("try", "DENIED: Locked"), ("unlock", "OK"),
            ("allow foreground 60", "OK"), ("foreground none", "OK"), ("try", "DENIED: Background"),
            ("foreground atlas", "OK"),
            ("select files-write", "SELECTED:"), ("allow always 60", "OK"),
            ("note message-isole", "NOTE STORED:"), ("select files-read", "SELECTED:"),
            ("allow always 60", "OK"), ("select share", "SELECTED:"), ("allow once 60", "OK"),
            ("share-send notes", "DENIED: ShareNotGranted"), ("share-grant notes text 60", "OK"),
            ("share-send capture", "DENIED: ShareNotGranted"), ("share-send notes", "DELIVERED: TEXT to NOTES"),
            ("app notes", "OK"), ("inbox", "DENIED: NoGrant"),
            ("select files-read", "SELECTED:"), ("allow once 60", "OK"),
            ("inbox", "INBOX from ATLAS: message-isole"), ("inbox", "DENIED: Exhausted"),
        ]:
            guest.send(line, expected)
        assert guest.screenshot(label + "-02-controls") != boot
        guest.send("select files-write", "SELECTED: files-write")
        guest.send("allow once 60", "OK")
        guest.send("note keyboard-authorized", "NOTE STORED:")
        guest.send("run", "APP EL0 NOTES: Exit(-13)")
        guest.send("allow once 60", "OK")
        guest.send("run", "APP EL0 NOTES: Exit(0)")
        guest.send("run", "APP EL0 NOTES: Exit(-13)")
        guest.send("select files-read", "SELECTED:")
        guest.send("allow once 60", "OK")
        guest.send("read", "NOTE: Bonjour depuis une application Rust EL0")
        guest.screenshot(label + "-03-el0")
        guest.send("app atlas", "OK")
        guest.send("lock", "OK")
        guest.send("try", "DENIED: Locked")
        # Lock cover owns keyboard input; application/developer shortcuts cannot
        # execute behind it. Exercise the emergency shortcut after authentication.
        guest.qmp("send-key", {"keys": [{"type": "qcode", "data": "p"}], "hold-time": 20})
        assert b"locked=true" in guest.status()
        guest.send("unlock", "OK")
        assert b"device_screen=Session" in guest.desktop(), "command ack must follow its policy snapshot"
        time.sleep(.35)
        guest.key("c", "UI: Privacy")
        time.sleep(.35)
        guest.key("p", "STOP:")
        guest.send("unlock", "OK")
        guest.send("try", "DENIED: KillSwitch")
        guest.send("audit", "EmergencyStop")
        # Dedicated EL0 builds intentionally emit EL0_FAULT records. Only a
        # fatal kernel exception or panic invalidates this integration run.
        assert re.search(rb"^FAULT\s",guest.output,re.MULTILINE) is None and b"KERNEL PANIC" not in guest.output
        print(f"PASS GICv{gic}: boot, framebuffer, keyboard, timer/UART, permissions, EL0 launch, note delivery, emergency stop")
    finally:
        guest.close()


def graphical_controls(kernel, gic):
    label = f"qemu-ui-gic{gic}"
    guest = Guest(kernel, label, gic)
    try:
        guest.wait("BOOT_READY")
        guest.wait("gen> ")
        ui = GuestUi(guest, resolve('480x800'))
        guest.screenshot(label + "-home")
        guest.send("unlock", "OK")
        time.sleep(.35)
        guest.key("c", "UI: Privacy")
        time.sleep(0.3)
        guest.click(200, 190, "UI_PRIVACY: System")
        assert b"locked=false" in guest.status()
        guest.click(434, 102, "UI_PRIVACY: Applications")
        guest.screenshot(label + "-privacy")
        guest.click(200, 384, "UI_PRIVACY: Application(")  # Atlas
        guest.screenshot(label + "-app-access")
        guest.click(200, 384, "UI_PRIVACY: Permission(")  # Precise location
        # A canceled drag must not grant a permission, even on return to origin.
        guest.pointer(188, 426, True)
        guest.pointer(148, 426)
        guest.pointer(188, 426, False)
        guest.send("try", "DENIED: NoGrant")
        guest.click(200, 750)  # Footer contains no hidden grant target.
        guest.click(292, 674)  # Ten minutes, then a single operation.
        guest.type_character("1", "APP_PERMISSION")
        status = guest.status()
        now = int(re.search(rb"uptime=(\d+)s", status)[1])
        expiry = re.search(rb"gps: Rule \{ mode: Once, expires_at: Some\((\d+)\)", status)
        assert expiry and 598 <= int(expiry[1]) - now <= 600, status
        guest.screenshot(label + "-permission")
        guest.send("try", "UNAVAILABLE:")
        guest.send("try", "DENIED: Exhausted")
        guest.click(434, 102, "UI_PRIVACY: Application(")
        guest.click(434, 102, "UI_PRIVACY: Applications")
        guest.click(200, 190, "UI_PRIVACY: System")
        guest.click(400, 384, "OK")
        guest.send("try", "DENIED: KillSwitch")
        guest.click(400, 384, "OK")
        guest.click(434, 102, "UI_PRIVACY: Applications")
        # Grant Notes one write, without changing the policy's console selection.
        guest.click(200, 612, "UI_PRIVACY: Application(")
        guest.pointer(230, 600, True)
        guest.pointer(230, 200)
        time.sleep(.15)  # Stop inertia at a deterministic offset of 400.
        guest.pointer(230, 200, False)
        time.sleep(.3)
        guest.click(200, 668, "UI_PRIVACY: Permission(")  # FilesWrite, row 10
        guest.click(188, 426, "APP_PERMISSION")
        guest.send("ui home", "UI: Home")
        time.sleep(.3)
        guest.swipe((420, 600), (60, 600), "UI: Applications")
        guest.click(419, 204, "NATIVE_APP os.notes: Exit(0)")
        # Private app data does not consume a shared-files grant. The explicit
        # developer fixture still exercises that one-operation capability.
        guest.send("app notes", "OK")
        guest.send("select files-write", "SELECTED:")
        guest.send("run", "APP EL0 NOTES: Exit(0)")
        guest.send("run", "APP EL0 NOTES: Exit(-13)")
        guest.send("ui home", "UI: Home")
        guest.key("j", "UI: Activity")
        time.sleep(0.3)
        guest.screenshot(label + "-activity")
        guest.click(442, 30, "UI: Settings")
        ui.setting('accessibility', "UI: Setting(Accessibility)")
        ui.setting('motion.reduce')
        ui.setting('contrast')
        guest.screenshot(label + "-preferences")
        # Accessibility now has a native page. Cover it with the real Controls
        # modal to retain the keyboard-isolation check of the retired sheet.
        guest.swipe((120, 30), (120, 760), "Some(Controls)")
        assert b'modal=Some(Controls)' in guest.desktop()
        # No hidden permission, app launch or emergency shortcut may run behind it.
        guest.status()
        start = len(guest.output)
        for key in ["1", "x", "p", "r", "c", "t", "spc"]:
            guest.qmp("send-key", {"keys": [{"type": "qcode", "data": key}], "hold-time": 20})
            time.sleep(0.08)
        assert b"locked=false" in guest.status()
        assert b"KEY:" not in guest.output[start:] and b"APP EL0" not in guest.output[start:]
        guest.swipe((240, 788), (240, 580))
        state = guest.desktop()
        assert b'modal=None' in state and b'screen=Setting(Accessibility)' in state, state
        guest.key('esc', "UI: Settings / None")
        guest.key("c", "UI: Privacy")
        time.sleep(0.3)
        guest.click(10, 764)  # The margin contains no app or emergency target.
        assert b"locked=false" in guest.status()
        guest.click(372, 102, "STOP:")
        status = guest.status()
        assert b"locked=true" in status and status.count(b"kill=true") == 17, status
        guest.send("audit", "EmergencyStop")
        guest.send("ui stats", "UI_STATS")
        stats = re.findall(rb"UI_STATS[^\r\n]+", guest.output)[-1].decode()
        assert b"FAULT" not in guest.output and b"KERNEL PANIC" not in guest.output
        print(f"PASS GICv{gic}: real pointer, canceled drag, modal capture, timed single-use grant, EL0 launch, accessibility, emergency; {stats}")
    finally:
        guest.close()


def desktop_gestures(kernel, gic):
    guest = Guest(kernel, f"desktop-gic{gic}", gic)
    try:
        guest.wait("BOOT_READY")
        guest.wait("gen> ")
        guest.send("unlock", "OK")
        time.sleep(2.2)  # The unlock notice deliberately intercepts touches over it.
        ui = GuestUi(guest, resolve('480x800'))
        # Global header, fullscreen shade, replace/remove/restore a favorite.
        guest.swipe((120,30), (120,180), "Some(Controls)")
        guest.screenshot(f"desktop-gic{gic}-controls")
        favorite = ui.control_point('Settings')
        guest.drag(ui.control_point('Bluetooth'), favorite)
        assert b"Some(Bluetooth)]" in guest.desktop()
        guest.click(*ui.control_point('Camera'), "OK")
        status=guest.status()
        assert re.search(rb"camera-front: [^\r\n]+kill=true",status),status
        assert re.search(rb"camera: [^\r\n]+kill=true",status),status
        guest.click(*ui.control_point('Camera'), "OK")
        # Holding a pinned icon while expanded returns it without any drag or toggle.
        bluetooth = ui.control_point('Bluetooth')
        guest.pointer(*bluetooth, True)
        time.sleep(0.55)
        assert b"Some(Location), None]" in guest.desktop()
        guest.pointer(*bluetooth, False)
        assert b"Some(Location), None]" in guest.desktop()
        guest.drag(ui.control_point('Settings'), favorite)
        assert b"Some(Settings)]" in guest.desktop()
        guest.click(*ui.control_point('Location'), "OK")
        status=guest.status()
        assert re.search(rb"gps-approx: [^\r\n]+kill=true",status),status
        assert re.search(rb"gps: [^\r\n]+kill=true",status),status
        guest.click(*ui.control_point('Location'), "OK")
        guest.swipe((240,788), (240,580))
        assert b'modal=None' in guest.desktop()
        # Right-hand app library and the context menu's direct privacy route.
        guest.swipe((420,600), (60,600), "UI: Applications")
        guest.screenshot(f"desktop-gic{gic}-apps")
        point = ui.library_point(index=0)
        guest.pointer(*point, True)
        time.sleep(0.5)
        guest.pointer(*point, False)
        time.sleep(0.3)
        assert b'UI_EDIT active=true' in guest.desktop()
        ui.click(*ui.library_point(index=0), 'Some(AppMenu(Settings))')
        assert b'modal=Some(AppMenu(Settings))' in guest.desktop()
        ui.menu_action('Privacy', 'UI: Privacy')
        state = guest.desktop()
        assert b'screen=Privacy' in state and b'UI_PRIVACY: Application(Settings)' in guest.output, state
        guest.click(434, 102, 'UI_PRIVACY: Applications')
        guest.click(434, 102, 'UI: Applications')
        guest.swipe((60,600), (420,600), "UI: Home")
        guest.click(240,400, "search=true")
        for letter in "notes":
            guest.qmp("send-key", {"keys":[{"type":"qcode","data":letter}],"hold-time":20})
            time.sleep(0.08)
        guest.screenshot(f"desktop-gic{gic}-search")
        guest.key("ret", "NATIVE_APP os.notes: Exit(0)")
        time.sleep(0.3)
        guest.send("ui home", "UI: Home")
        # Widgets are the left page. Holding enters editing, then a drag into
        # an occupied rank pushes the other cards in the four-column plan.
        guest.swipe((60,600), (420,600), "UI: Widgets")
        point = ui.widget_point(0)
        guest.pointer(*point, True)
        time.sleep(.6)
        guest.pointer(*point, False)
        time.sleep(.3)
        assert b'UI_EDIT active=true' in guest.desktop()
        ui.swipe(ui.widget_point(0), ui.widget_point(2))
        assert b"field: Uptime, presentation: Metric, accent: Mint, cell: 8" in guest.desktop()
        ui.click_target('widget_add', "WidgetEditor(None)")
        guest.click(180,490, "WidgetEditor(Some(3))")  # Private Notes preview.
        # The same native Back owner returns through picker to the board.
        for modal in (b'modal=Some(WidgetEditor(None))', b'modal=None'):
            guest.qmp('send-key', {'keys': [{'type': 'qcode', 'data': 'esc'}], 'hold-time': 20})
            time.sleep(.4)
            assert modal in guest.desktop()
        ui.click_target('widget_done')
        guest.screenshot(f"desktop-gic{gic}-widgets-private")
        # A real application writes a note; publishing it remains a separate opt-in.
        for line, expected in [("unlock","OK"),("app notes","OK"),("select files-write","SELECTED:"),("allow once 60","OK"),("run","APP EL0 NOTES: Exit(0)")]:
            guest.send(line, expected)
        time.sleep(0.3)
        guest.click(442,30,"UI: Settings")
        ui.setting('widgets', 'UI: Setting(WidgetData)')
        _, top, _, _ = ui.rectangle('settings_viewport')
        ui.click(180, top + 28 + 3 * 64 + 32, "WIDGET_SHARE NotePreview=true")
        guest.screenshot(f"desktop-gic{gic}-data-sharing")
        guest.key('esc', 'UI: Settings')
        guest.send("ui home", "UI: Home")
        time.sleep(.35)  # Finish the app-to-Home transition before a new page gesture.
        # The sharing notice sits above the Home task strip; start outside it.
        guest.swipe((60,540),(420,540),"UI: Widgets")
        guest.screenshot(f"desktop-gic{gic}-widgets-shared")
        guest.click(442,30,"UI: Settings")
        ui.setting('account', "SETUP_STAGE: Some(Account)")
        time.sleep(.6)
        assert b"profile=LocalOnly connected=false" in guest.desktop()
        account=guest.screenshot(f"desktop-gic{gic}-account")
        choices=lambda rgb:rgb[334*480*3:472*480*3]
        # With no account gateway, both entry points stay visibly unavailable;
        # a local vault/session must not become a connected account by tapping.
        for y in (366,440):
            guest.click(180,y)
            time.sleep(.5)
            unchanged=guest.screenshot(f"desktop-gic{gic}-account-disabled-{y}")
            assert choices(account)==choices(unchanged),'unavailable account choice changed page'
            assert b"profile=LocalOnly connected=false" in guest.desktop()
        guest.key("esc","SETUP_STAGE: None")
        assert b"screen=Settings" in guest.desktop()
        assert b"FAULT" not in guest.output and b"KERNEL PANIC" not in guest.output
        print(f"PASS GICv{gic}: launcher reflow, header favorites, context privacy, direct search, text input, widget edit/reflow/publication, optional cloud without network")
    finally:
        guest.close()


def memory_probes(gic):
    probes = [("probe-write-text", 0x25, 0x0f), ("probe-execute-data", 0x21, 0x0e), ("probe-stack-guard", 0x25, 0x07)]
    for feature, expected_class, expected_status in probes:
        path = build(gic, [feature])
        guest = Guest(path, f"gic{gic}-{feature}", gic)
        try:
            guest.wait("PROBE:")
            guest.wait("FAULT esr=")
            guest.wait("\n")
            match = re.search(rb"FAULT esr=(0x[0-9a-f]+)", guest.output)
            assert match, guest.output
            esr = int(match[1], 16)
            assert (esr >> 26) & 0x3f == expected_class, hex(esr)
            assert esr & 0x3f == expected_status, hex(esr)
            assert b"BOOT_READY" not in guest.output
            print(f"PASS GICv{gic}: {feature}, architectural fault ESR={esr:#x}")
        finally:
            guest.close()


def user_probes(gic):
    path = build(gic, ["el0-selftest"])
    guest = Guest(path, f"gic{gic}-el0-selftest", gic)
    try:
        guest.wait("EL0_TEST complete: PASS")
        guest.wait("gen> ")
        guest.send("run", "APP EL0 ATLAS: Exit(")
        guest.send("status", "locked=true")
        tests = re.findall(rb"EL0_TEST ([a-z0-9-]+): PASS", guest.output)
        assert len(tests) == 37 and len(set(tests)) == 37, tests
        assert b"scheduled-infinite-loop-preempted" in tests
        assert b"SCHEDULER_TEST four-context-preemption: PASS" in guest.output
        assert b"KERNEL PANIC" not in guest.output
        print(f"PASS GICv{gic}: 37 EL0 isolation/service probes, four-context preemption, scheduled budget, resident eviction and supervisor recovery")
    finally:
        guest.close()


def keyboard_and_swipes(kernel, gic):
    guest = Guest(kernel, f"keyboard-gic{gic}", gic)
    try:
        guest.wait("BOOT_READY")
        guest.wait("gen> ")
        guest.send("unlock", "OK")
        assert b"device_screen=Session" in guest.desktop()
        # The authenticated arrival owns input for its 240 ms fade. A gesture
        # begun during that handoff is correctly cancelled by the OS.
        time.sleep(.3)
        # A diagonal that already moves the page must commit on the same axis.
        guest.swipe((390,420), (150,580), "UI: Applications")
        guest.swipe((90,420), (330,580), "UI: Home")
        guest.cursor = len(guest.output)
        guest.pointer(100,450,True)
        guest.pointer(102,456)
        guest.pointer(350,475)
        guest.pointer(350,475,False)
        guest.wait("UI: Widgets")
        time.sleep(0.3)
        guest.swipe((400,600), (80,600), "UI: Home")
        guest.click(240,384,"search=true")
        time.sleep(0.15)
        for x,y in [(355,689), (401,577), (217,577), (125,577), (79,633)]:
            guest.click(x,y)  # notes, entirely through the on-screen keyboard
        guest.screenshot(f"keyboard-gic{gic}-typing")
        # Append é via a held e; the incomplete query must not submit a result.
        guest.pointer(125,577,True)
        time.sleep(0.45)
        guest.pointer(170,515)
        guest.screenshot(f"keyboard-gic{gic}-accents")
        guest.pointer(170,515,False)
        start = len(guest.output)
        guest.click(440,752)
        assert b"locked=false" in guest.status()
        assert b"APP EL0" not in guest.output[start:]
        guest.click(442,689)  # Backspace removes the complete UTF-8 accent.
        guest.click(440,752,"NATIVE_APP os.notes: Exit(0)")
        guest.send("ui home","UI: Home")
        guest.send("ui search","search=true")
        time.sleep(.35)
        guest.click(447,526)  # Hide, retaining the field and its text.
        guest.click(33,577)  # The hidden keyboard cannot append an a.
        guest.key("ret","NATIVE_APP os.notes: Exit(0)")
        guest.send("ui home","UI: Home")
        guest.send("ui search","search=true")
        time.sleep(.35)
        guest.click(240,384)  # Refocus shows it again.
        guest.click(396,526)  # Clear field.
        guest.click(42,752)  # Numbers, then symbols.
        guest.click(79,577)
        guest.click(38,689)
        guest.click(33,577)
        guest.screenshot(f"keyboard-gic{gic}-symbols")
        guest.click(42,752)
        guest.click(396,526)
        for c in "notes":
            guest.qmp("send-key", {"keys":[{"type":"qcode","data":c}],"hold-time":20})
            time.sleep(0.08)
        guest.qmp("send-key", {"keys":[{"type":"qcode","data":"left"}],"hold-time":20})
        time.sleep(0.08)
        guest.qmp("send-key", {"keys":[{"type":"qcode","data":"backspace"}],"hold-time":20})
        time.sleep(0.08)
        guest.qmp("send-key", {"keys":[{"type":"qcode","data":"e"}],"hold-time":20})
        time.sleep(0.08)
        guest.key("ret","NATIVE_APP os.notes: Exit(0)")
        guest.send("ui home","UI: Home")
        guest.swipe((90,420), (330,580), "UI: Widgets")
        assert b"KERNEL PANIC" not in guest.output and b"FAULT" not in guest.output
        print(f"PASS GICv{gic}: diagonal/jitter swipes, keyboard typing, accents, symbols, caret editing, hide/refocus and local submission")
    finally:
        guest.close()


def launcher_input(kernel, gic, dimensions=(480, 800)):
    label = f"launcher-input-gic{gic}-{dimensions[0]}"
    guest = Guest(kernel, label, gic)
    width, height = dimensions
    viewport_width = 480 * height // 800
    left = (width - viewport_width) // 2

    def point(x, y, down=None, delay=0.05):
        guest.pointer(left + x * height // 800, y * height // 800,
                      down, dimensions, delay=delay)

    try:
        guest.wait("INPUT: interrupt wakeups enabled")
        guest.wait("BOOT_READY")
        guest.wait("gen> ")
        guest.send("unlock","OK")
        time.sleep(.3)  # Authentication owns input until its arrival fade ends.
        for trial in range(3):
            # Do not use click()/swipe() pauses: the lost first press appeared
            # after a burst, while a quick second press was muted by animation.
            for i in range(120):
                point(240 + i % 3, 384 + i % 3, delay=0)
            guest.cursor = len(guest.output)
            point(240, 384, True)
            point(240, 384, False)
            point(240, 384, True)
            point(240, 384, False)
            guest.wait("UI: Home / None / search=true")
            time.sleep(0.5)
            point(396, 526, True)  # Clear the retained query.
            point(396, 526, False)
            for c in "notes":
                guest.qmp("send-key", {"keys": [{"type": "qcode", "data": c}], "hold-time": 20})
                time.sleep(0.04)
            if trial == 0:
                guest.screenshot(label + "-search", dimensions)
            guest.key("ret", "NATIVE_APP os.notes: Exit(0)")
            guest.send("ui home","UI: Home")
            time.sleep(.35)  # Window dismissal takes 320 ms; bursts start afterward.
        assert b"locked=false" in guest.status()
        assert b"KERNEL PANIC" not in guest.output and b"FAULT" not in guest.output
        print(f"PASS GICv{gic} {width}x{height}: repeated pointer bursts, first/rapid second launcher taps, search, typing and reopening")
    finally:
        guest.close()


def alternate_display():
    path = build(3, ["qemu-tablet-display"])
    guest = Guest(path, "qemu-800x1280-boot", 3)
    try:
        guest.wait("DISPLAY: 800x1280")
        guest.wait("BOOT_READY")
        guest.wait("gen> ")
        ui = GuestUi(guest, resolve('800x1280', 'classic'))

        def open_session():
            guest.send('unlock', 'OK')
            state = guest.desktop()
            for field in (b'device_screen=Session', b'screen=Home', b'modal=None'):
                assert field in state, state
            # session_opened navigates Home with the shared 240 ms transition.
            # Its acknowledged state precedes the header becoming interactive.
            time.sleep(.3)

        rgb = guest.screenshot("qemu-800x1280", (800, 1280))
        # 480:800 UI scales to 768:1280, centered with sixteen black pixels.
        for y in range(1280):
            row = rgb[y*800*3:(y+1)*800*3]
            assert row[:16*3] == bytes(16*3) and row[-16*3:] == bytes(16*3)
        assert b'locked=true' in guest.status()
        guest.click(0, 260 * 8 // 5, dimensions=(800, 1280))
        assert b"locked=true" in guest.status(), "letterbox input must be ignored"
        open_session()
        ui.click(442, 30, 'UI: Settings')
        ui.privacy_settings()
        ui.click(200, 190, 'UI_PRIVACY: System')
        ui.click(410, 190, 'DEVICE_SCREEN: Locked')
        assert b'locked=true' in guest.status(), 'input must share the display transform'
        guest.send("run", "APP EL0 ATLAS: Exit(")
        guest.send("status", "locked=true")
        assert b"FAULT" not in guest.output and b"KERNEL PANIC" not in guest.output
        open_session()
        guest.send('ui apps', 'UI: Applications')
        time.sleep(.3)
        ui.launcher_app(3, 'NATIVE_APP os.notes: Exit(0)')
        ui.click(240, 280)
        guest.type_character('a', 'NATIVE_APP os.notes: Exit(0)')
        ui.capture('qemu-800x1280-editing')

        def partial_frames():
            guest.send('ui stats', 'UI_STATS')
            stats = re.findall(rb'UI_STATS[^\r\n]+', guest.output)[-1]
            return int(re.search(rb'partial=(\d+)', stats)[1])

        # A real field edit/caret update exercises regional copies. Home has
        # no decorative idle animation and must not be used to force damage.
        before = partial_frames()
        for character in 'bcd':
            guest.type_character(character, 'NATIVE_APP os.notes: Exit(0)')
            time.sleep(.12)
        deadline = time.monotonic() + 3
        while partial_frames() <= before:
            assert time.monotonic() < deadline, 'native editing produced no regional copy'
            time.sleep(.05)
        guest.send("ui home", "UI: Home")
        time.sleep(0.3)
        guest.cursor = len(guest.output)
        for x,down in [(576,True), (304,None), (4,None), (4,False)]:
            guest.pointer(x,960,down,(800,1280))
        guest.wait("UI: Applications")
        time.sleep(0.3)
        guest.cursor = len(guest.output)
        for x,down in [(176,True), (400,None), (795,None), (795,False)]:
            guest.pointer(x,960,down,(800,1280))
        guest.wait("UI: Home")
        print("PASS: alternate 800x1280 display, aspect ratio, captured swipes through margins, rejection of margin taps, keyboard and EL0")
    finally:
        guest.close()
    launcher_input(path, 3, (800, 1280))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--faults", action="store_true")
    parser.add_argument("--matrix", action="store_true")
    parser.add_argument("--gic", type=int, choices=(2, 3), default=2)
    options = parser.parse_args()
    ARTIFACTS.mkdir(exist_ok=True)
    for gic in (2, 3) if options.matrix else (options.gic,):
        kernel = build(gic)
        check(kernel)
        functional_boot(kernel, gic)
        graphical_controls(kernel, gic)
        desktop_gestures(kernel, gic)
        keyboard_and_swipes(kernel, gic)
        launcher_input(kernel, gic)
        user_probes(gic)
        if options.faults:
            memory_probes(gic)
    if options.matrix:
        alternate_display()
