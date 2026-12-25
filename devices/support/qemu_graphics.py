"""Host-only graphics negotiation. No disk, USB or guest image is opened by probes."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import selectors
import time

from .catalog import ROOT, load
from .qemu import command, recipe_for_image


def guest_failed(output):
    # Host shader errors do not necessarily become a VirtIO error response.
    # A guest that reaches BOOT_READY with missing shaders is still unusable.
    return any(marker in output for marker in (
        b"startup stopped", b"GRAPHICS_FAILED", b"FAULT", b"KERNEL PANIC",
        b"Shader failed to compile", b"Illegal shader", b"Dropping rendering"))


def cache_environment():
    env = os.environ.copy()
    env.setdefault("MESA_SHADER_CACHE_DIR", str(ROOT / "target/graphics-shaders"))
    env.setdefault("MESA_SHADER_CACHE_MAX_SIZE", "64M")
    return env


def probe(node):
    executable = os.environ.get("QEMU") or shutil.which("qemu-system-aarch64")
    if not executable:
        return False, "qemu-system-aarch64 absent"
    path = Path(node)
    if not path.is_char_device() or not os.access(path, os.R_OK | os.W_OK):
        return False, f"nœud GPU inaccessible : {path}"
    board = load("qemu-virt").deployment
    command = [executable, "-machine", board.machine, "-cpu", board.cpu, "-m", "64M",
               "-S", "-nic", "none", "-serial", "none", "-monitor", "none",
               "-display", "egl-headless,rendernode=" + str(path),
               "-device", "virtio-gpu-gl-device,max_hostmem=256M", "-qmp", "stdio"]
    if os.environ.get("QEMU_DATA"):
        command += ["-L", os.environ["QEMU_DATA"]]
    requests = b'\n'.join(json.dumps({"execute": name}).encode()
                          for name in ("qmp_capabilities", "query-status", "quit")) + b'\n'
    try:
        result = subprocess.run(command, input=requests, capture_output=True, timeout=5,
                                env=cache_environment(), check=False)
    except (OSError, subprocess.TimeoutExpired) as error:
        return False, str(error)
    healthy = result.returncode == 0 and b'"status"' in result.stdout
    detail = result.stderr.decode(errors="replace").strip()[-700:]
    return healthy, detail or ("EGL/VirGL initialisé" if healthy else "sonde QEMU refusée")


def resolve_graphics(requested="auto", rendernode=None):
    if requested not in ("auto", "virgl", "ramfb"):
        raise ValueError("GRAPHICS doit être auto, virgl ou ramfb")
    if requested == "ramfb":
        return "ramfb", None, "rendu logiciel explicitement sélectionné"
    selected = rendernode or os.environ.get("GEN_OS_RENDER_NODE")
    nodes = [selected] if selected else sorted(map(str, Path("/dev/dri").glob("renderD*")))
    failures = []
    for node in nodes:
        ok, detail = probe(node)
        if ok:
            return "virgl", node, detail
        failures.append(detail)
    reason = "; ".join(failures) or "aucun nœud GPU /dev/dri/renderD* accessible"
    if requested == "virgl":
        raise ValueError("VirGL demandé mais indisponible : " + reason)
    return "ramfb", None, "repli logiciel : " + reason


def probe_kernel(kernel, gic, node):
    """Validate guest shaders/caps/memory before booting any persistent session."""
    args = command(recipe_for_image(kernel, gic), kernel, graphics="virgl", services=False) + [
        "-serial", "stdio", "-display", "egl-headless,rendernode=" + node]
    output = bytearray()
    process = subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, env=cache_environment())
    try:
        with selectors.DefaultSelector() as selector:
            selector.register(process.stdout, selectors.EVENT_READ)
            deadline = time.monotonic() + 12
            while time.monotonic() < deadline and process.poll() is None:
                if selector.select(.1):
                    output += os.read(process.stdout.fileno(), 4096)
                    if guest_failed(output):
                        break
                    if b"GRAPHICS: virgl" in output and b"BOOT_READY" in output:
                        return True, "pilote, shaders et budget GPU validés"
                    if len(output) > 32768:
                        break
        return False, output.decode(errors="replace")[-900:] or "délai de validation GPU dépassé"
    finally:
        process.terminate()
        try:
            process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=2)
        process.stdout.close()
