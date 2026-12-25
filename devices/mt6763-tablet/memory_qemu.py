"""Execute the exact prepared memory diagnostic in a constrained QEMU model.

The observed DTB is model input; no tablet GIC, panel, storage or watchdog is
simulated. This checks the executable and its page-table handoff, not the BSP.
"""
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time

import port
sys.path.insert(0, str(port.ROOT / "scripts"))
from observations import summarize
from device_support.boot_image import parse_header
from device_support.bringup import validate_probe
from device_support.catalog import load
from device_support.probe_image import decode_kernel


def stub():
    # MOVZ x0, #0x5400, LSL #16; MOVZ x1, #0x4008, LSL #16; BR x1.
    # No tablet header: this ELF is a QEMU-only loader outside the native window.
    code = struct.pack("<3I", 0xd2aa8000, 0xd2a80101, 0xd61f0020)
    header = b"\x7fELF\x02\x01\x01" + bytes(9) + struct.pack("<HHIQQQIHHHHHH", 2, 183, 1,
        0x40280000, 64, 0, 0, 64, 56, 1, 0, 0, 0)
    segment = struct.pack("<IIQQQQQQ", 1, 5, 4096, 0x40280000, 0x40280000, len(code), len(code), 4096)
    return (header + segment).ljust(4096, b"\0") + code


def run(image, runtime_dtb):
    contract, path, meta = validate_probe(load("mt6763-tablet"), image, recovery=True)
    if not meta.get("diagnostic_session"):
        raise ValueError("The native memory image must contain a session descriptor")
    encoded = path.read_bytes()
    part = parse_header(encoded[:1660], len(encoded))["components"]["kernel"]
    native, _ = decode_kernel(encoded[part["offset"]:part["offset"] + part["bytes"]], contract)
    tree = Path(runtime_dtb).read_bytes()
    if not 40 <= len(tree) <= 0x80000:
        raise ValueError("Runtime DTB outside the modeled firmware buffer")
    env = port.environment()
    qemu = os.environ.get("QEMU") or shutil.which("qemu-system-aarch64")
    local = port.ROOT / ".tools" / "qemu" / "usr"
    if not qemu:
        qemu = str(local / "bin" / "qemu-system-aarch64")
        env["LD_LIBRARY_PATH"] = str(local / "lib" / "x86_64-linux-gnu") + os.pathsep + env.get("LD_LIBRARY_PATH", "")
        env["QEMU_MODULE_DIR"] = str(local / "lib" / "x86_64-linux-gnu" / "qemu")
    base = [qemu, "-L", os.environ.get("QEMU_DATA", str(local / "share" / "qemu"))]
    results = []
    with tempfile.TemporaryDirectory(prefix="ogen-native-memory-") as folder:
        folder = Path(folder)
        for name, data in (("probe.bin", native), ("runtime.dtb", tree), ("stub.elf", stub())):
            (folder / name).write_bytes(data)
        for level in (1, 2):
            sock = folder / f"qmp-{level}.sock"
            dump = folder / f"console-{level}.bin"
            machine = "virt-8.2,gic-version=3" + (",virtualization=on" if level == 2 else "")
            args = base + ["-machine", machine, "-cpu", "cortex-a53", "-m", "3072", "-kernel", str(folder / "stub.elf"),
                "-dtb", str(folder / "runtime.dtb"),
                "-device", f"loader,file={folder / 'probe.bin'},addr=0x40080000,force-raw=on",
                "-device", f"loader,file={folder / 'runtime.dtb'},addr=0x54000000,force-raw=on",
                "-nographic", "-monitor", "none", "-nic", "none", "-no-reboot",
                "-qmp", f"unix:{sock},server=on,wait=off"]
            with (folder / f"qemu-{level}.log").open("wb") as output:
                process = subprocess.Popen(args, env=env, stdout=output, stderr=subprocess.STDOUT)
                try:
                    deadline = time.monotonic() + 20
                    while not sock.exists() and time.monotonic() < deadline and process.poll() is None:
                        time.sleep(0.05)
                    with socket.socket(socket.AF_UNIX) as client:
                        client.settimeout(3)
                        while True:
                            try:
                                client.connect(str(sock))
                                break
                            except (ConnectionRefusedError, FileNotFoundError):
                                if process.poll() is not None or time.monotonic() >= deadline:
                                    output.flush()
                                    detail = (folder / f"qemu-{level}.log").read_bytes()[-2048:].decode("utf-8", errors="replace")
                                    raise RuntimeError("QEMU model unavailable: " + detail)
                                time.sleep(0.05)
                        with client.makefile("rwb") as stream:
                            if "QMP" not in json.loads(stream.readline(65536)):
                                raise RuntimeError("Missing QMP greeting")

                            def command(name, arguments=None):
                                stream.write((json.dumps({"execute": name, "arguments": arguments or {}}) + "\n").encode())
                                stream.flush()
                                while True:
                                    response = json.loads(stream.readline(65536))
                                    if "error" in response:
                                        raise RuntimeError(str(response["error"]))
                                    if "return" in response:
                                        return response["return"]

                            command("qmp_capabilities")
                            records = []
                            while time.monotonic() < deadline and process.poll() is None:
                                reply = command("human-monitor-command", {"command-line": f'pmemsave 0x5449f000 0x1000 "{dump}"'})
                                if not dump.is_file():
                                    raise RuntimeError("QEMU console dump failed: " + str(reply))
                                raw = dump.read_bytes()
                                signature, start, size = struct.unpack_from("<3I", raw)
                                if signature != 0x43474244 or start != size or size > len(raw) - 12:
                                    time.sleep(0.05)
                                    continue
                                records = [match.group().decode("ascii") for match in re.finditer(
                                    rb"OGEN_BOOT_V1 id=00050001 stage=[0-9a-f]{8} a=[0-9a-f]{16} b=[0-9a-f]{16}", raw[12:12 + size])]
                                result = summarize([], records, meta["diagnostic_session"])
                                if result["memory_translation_checks_passed"]:
                                    if result["entry_el"] != level:
                                        raise RuntimeError("QEMU entry level differs from the requested CPU model")
                                    results.append(result)
                                    break
                                time.sleep(0.1)
                            else:
                                raise RuntimeError("Native memory executable did not complete in the QEMU model; bounded milestones: "
                                                   + json.dumps(records))
                finally:
                    if process.poll() is None:
                        process.terminate()
                    try:
                        process.wait(timeout=3)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=3)
    report = {"schema": 1, "kind": "qemu-only-native-memory-model", "device": "mt6763-tablet",
              "verified_at_utc": datetime.now(timezone.utc).isoformat(), "image_sha256": meta["sha256"],
              "native_tablet_execution_confirmed": False, "device_mutations": False,
              "physical_controller_emulation": False, "psci_reset_tested": False, "results": results}
    destination = port.ROOT / "artifacts" / "devices" / "mt6763-tablet" / "native-memory-qemu.json"
    destination.parent.mkdir(parents=True, exist_ok=True)
    encoded = json.dumps(report, indent=2) + "\n"
    destination.with_name("native-memory-" + meta["sha256"][:16] + "-qemu.json").write_text(encoded)
    destination.write_text(encoded)
    return report
