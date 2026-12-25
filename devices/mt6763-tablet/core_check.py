"""Execute a packaged native core's early handoff on QEMU, without USB.

Only CPU entry, DTB validation and exact retained-memory contracts are modeled.
MediaTek watchdog/GIC/panel/storage are NOT emulated, and no full boot is claimed.
"""
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import select
import struct
import subprocess
import tempfile
import time

import core_preview
import port
from device_support.catalog import load
from device_support.discovery.bundle import read
from device_support.boot_image import parse_header
from device_support.probe_image import decode_kernel
from observations import session_stages


LOADER = 0x45ff0000  # Beyond the core/heap, outside the DTB and trace windows.


def loader():
    # x0=firmware DTB, x1=wrapped image, BR x1. QEMU-only ELF, never packaged.
    code = struct.pack("<3I", 0xd2aa8000, 0xd2a80101, 0xd61f0020)
    header = b"\x7fELF\x02\x01\x01" + bytes(9) + struct.pack(
        "<HHIQQQIHHHHHH", 2, 183, 1, LOADER, 64, 0, 0, 64, 56, 1, 0, 0, 0)
    segment = struct.pack("<IIQQQQQQ", 1, 5, 4096, LOADER, LOADER, len(code), len(code), 4096)
    return (header + segment).ljust(4096, b"\0") + code


def accepted(records, session):
    _, stages, matched = session_stages([], records, session)
    address, size = stages.get(0x8a, (0, 0))
    hz, control = stages.get(0x8b, (0, 5))
    return bool(matched and address == 0x54000000 and 40 <= size <= 0x80000
                and hz == 13_000_000 and control & 5 == 0
                and stages.get(0x8c) == (0x7f140000, 0xdb0000)
                and stages.get(0x90) == (core_preview.CORE, core_preview.HEAP_END))


class Monitor:
    """Bounded QMP over private pipes; requires no host socket permissions."""
    def __init__(self, prefix):
        for suffix in (".in", ".out"):
            os.mkfifo(str(prefix) + suffix, 0o600)
        self.input = os.open(str(prefix) + ".in", os.O_RDWR | os.O_NONBLOCK)
        self.output = os.open(str(prefix) + ".out", os.O_RDWR | os.O_NONBLOCK)
        self.buffer = b""

    def close(self):
        os.close(self.input)
        os.close(self.output)

    def receive(self):
        deadline = time.monotonic() + 8
        while b"\n" not in self.buffer:
            if len(self.buffer) > 65536:
                raise RuntimeError("QMP response exceeds 65536 bytes")
            if time.monotonic() >= deadline:
                raise RuntimeError("QMP response timeout after 8 seconds")
            ready, _, _ = select.select([self.output], [], [], 0.05)
            if ready:
                self.buffer += os.read(self.output, 4096)
        line, self.buffer = self.buffer.split(b"\n", 1)
        if len(line)>65536:
            raise RuntimeError("QMP response exceeds 65536 bytes")
        return json.loads(line)

    def command(self, command, arguments=None):
        data = (json.dumps({"execute": command, "arguments": arguments or {}}) + "\n").encode()
        if os.write(self.input, data) != len(data):
            raise RuntimeError("Incomplete QMP command")
        while True:
            reply = self.receive()
            if "error" in reply:
                raise RuntimeError(str(reply["error"]))
            if "return" in reply:
                return reply["return"]


def run(image, runtime_dtb, *, validator=None):
    profile, image, meta = (validator or core_preview.validate)(load("mt6763-tablet"), image)
    data = image.read_bytes()
    part = parse_header(data[:1660], len(data))["components"]["kernel"]
    raw, _ = decode_kernel(data[part["offset"]:part["offset"] + part["bytes"]], profile)
    tree = read(Path(runtime_dtb), 0x80000)
    qemu, env = port.qemu_model()
    results = []
    with tempfile.TemporaryDirectory(prefix="ogen-core-handoff-") as directory:
        folder = Path(directory)
        for name, value in (("core.bin", raw), ("runtime.dtb", tree), ("loader.elf", loader())):
            (folder / name).write_bytes(value)
        for level in (1, 2):
            prefix, dump = folder / f"qmp-{level}", folder / "console.bin"
            monitor = Monitor(prefix)
            machine = "virt-8.2,gic-version=3" + (",virtualization=on" if level == 2 else "")
            args = qemu + ["-machine", machine, "-cpu", "cortex-a53,cntfrq=13000000", "-m", "3072",
                "-kernel", str(folder / "loader.elf"), "-dtb", str(folder / "runtime.dtb"),
                "-device", f"loader,file={folder / 'core.bin'},addr=0x40080000,force-raw=on",
                "-device", f"loader,file={folder / 'runtime.dtb'},addr=0x54000000,force-raw=on",
                "-display", "none", "-serial", "none", "-monitor", "none", "-nic", "none",
                "-no-reboot", "-qmp", f"pipe:{prefix}"]
            with (folder / "qemu.log").open("wb") as output:
                process = None
                phase,records = "spawn",[]
                try:
                    process = subprocess.Popen(args, env=env, stdout=output, stderr=subprocess.STDOUT)
                    phase="qmp-greeting"
                    if "QMP" not in monitor.receive():
                        raise RuntimeError("Missing QMP greeting")
                    monitor.command("qmp_capabilities")
                    phase="native-early-milestones"
                    records = []
                    deadline = time.monotonic() + 20
                    while time.monotonic() < deadline and process.poll() is None:
                        reply = monitor.command("human-monitor-command", {
                            "command-line": f'pmemsave 0x5449f000 0x1000 "{dump}"'})
                        if not dump.is_file():
                            raise RuntimeError("Handoff console dump failed: " + str(reply))
                        console = dump.read_bytes()
                        signature, start, size = struct.unpack_from("<3I", console)
                        if signature == 0x43474244 and start == size and size <= len(console) - 12:
                            records = [m.group().decode("ascii") for m in re.finditer(
                                rb"OGEN_BOOT_V1 id=00050001 stage=[0-9a-f]{8} a=[0-9a-f]{16} b=[0-9a-f]{16}",
                                console[12:12 + size])]
                            if accepted(records, meta["diagnostic_session"]):
                                results.append({"entry_el": level, "early_contract_passed": True})
                                break
                        time.sleep(0.05)
                    else:
                        raise RuntimeError("Native core handoff rejected; bounded milestones: " + json.dumps(records))
                except (ValueError,OSError,RuntimeError) as error:
                    output.flush()
                    failure={"schema":1,"kind":"qemu-only-native-core-handoff-failure",
                             "image_sha256":meta['sha256'],"entry_el":level,"phase":phase,
                             "native_hardware_tested":False,"reason":str(error),
                             "qemu_returncode":process.poll() if process else None,
                             "last_records":records[-16:],
                             "qemu_log":(folder/'qemu.log').read_bytes()[:16384].decode('utf-8',errors='replace')}
                    location=port.ROOT/'state/device-lab'
                    location.mkdir(mode=0o700,parents=True,exist_ok=True)
                    with tempfile.NamedTemporaryFile(mode='w',prefix='handoff-failure-',suffix='.json',
                                                     dir=location,delete=False) as evidence:
                        json.dump(failure,evidence,indent=2)
                        evidence_path=evidence.name
                    raise RuntimeError(f"EL{level} {phase}: {error}; details: {evidence_path}") from error
                finally:
                    if process is not None:
                        if process.poll() is None:
                            process.terminate()
                        try:
                            process.wait(timeout=3)
                        except subprocess.TimeoutExpired:
                            process.kill()
                            process.wait(timeout=3)
                    monitor.close()
    report = {"schema": 1, "kind": "qemu-only-native-core-handoff", "image_sha256": meta["sha256"],
              "verified_at_utc": datetime.now(timezone.utc).isoformat(),
              "runtime_dtb_sha256": hashlib.sha256(tree).hexdigest(), "results": results,
              "device_mutations": False, "native_tablet_execution_confirmed": False,
              "physical_controller_emulation": False, "full_core_boot_confirmed": False}
    destination = port.ROOT / "artifacts" / "devices" / "mt6763-tablet"
    destination.mkdir(parents=True, exist_ok=True)
    (destination / ("native-core-" + meta["sha256"][:16] + "-handoff-qemu.json")).write_text(json.dumps(report, indent=2) + "\n")
    return report
