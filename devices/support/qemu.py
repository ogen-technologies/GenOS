"""QEMU deployment adapter. It cannot select, reboot or flash a USB device."""
import os
import json
from pathlib import Path
import shutil
import subprocess
from .artifacts import verify_image
from .recipe import resolve_recipe
from .catalog import ROOT


def system_disk():
    """Interactive deployment owns one durable disk, independent of resolution.

    Probe/test commands never call this. Exclusive creation never truncates an
    existing image, and raw host devices are not accepted as implicit defaults.
    """
    if os.environ.get("GEN_OS_TEMPORARY") == "1":
        os.environ.pop("GEN_OS_DISK", None)
        return None
    if os.environ.get("GEN_OS_DISK"):
        return Path(os.environ["GEN_OS_DISK"]).resolve(strict=True)
    path = ROOT / "state" / "devices" / "qemu-virt" / "suite-0309" / "system.img"
    path.parent.mkdir(parents=True, exist_ok=True)
    try:
        with path.open("xb") as image:
            os.fchmod(image.fileno(), 0o600)
            image.truncate(64 * 1024 * 1024)
            image.flush()
            os.fsync(image.fileno())
    except FileExistsError:
        pass
    if not path.is_file() or path.stat().st_size != 64 * 1024 * 1024:
        raise ValueError("Image système invalide ; aucun fichier n'a été remplacé")
    os.environ["GEN_OS_DISK"] = str(path)
    return path


def command(recipe, kernel=None, *, graphics="ramfb", services=True,allow_reboot=False):
    device, variant = recipe.device, recipe.variant
    if device.deployment.adapter != "qemu" or graphics not in ("ramfb", "virgl"):
        raise ValueError("QEMU adapter/configuration required")
    kernel = Path(kernel or recipe.image)
    verify_image(kernel, recipe)
    executable = os.environ.get("QEMU") or shutil.which("qemu-system-aarch64")
    if not executable:
        raise RuntimeError("qemu-system-aarch64 absent; see README.md")
    board = device.deployment
    image = str(kernel.resolve()).replace(",", ",,")
    args = [str(executable), "-machine", f"{board.machine},gic-version={variant.gic},secure=off,virtualization=off",
            "-cpu", board.cpu, "-smp", str(board.cpus), "-m", f"{board.memory_mib}M", "-nic", "none",
            "-no-reboot", "-device", f"loader,file={image},cpu-num=0",
            "-device", "virtio-gpu-gl-device,max_hostmem=256M" if graphics == "virgl" else "ramfb,use-legacy-x86-rom=off",
            "-global", "virtio-mmio.force-legacy=false",
            "-object", "rng-random,id=entropy0,filename=/dev/urandom", "-device", "virtio-rng-device,rng=entropy0",
            "-device", "virtio-keyboard-device", "-device", "virtio-tablet-device", "-monitor", "none"]
    if services and os.environ.get("GEN_OS_DISK"):
        disk = Path(os.environ["GEN_OS_DISK"]).resolve(strict=True)
        args += ["-drive", f"file={str(disk).replace(',', ',,')},if=none,id=system0,format=raw,cache=none",
                 "-device", "virtio-blk-device,drive=system0"]
    if services and os.environ.get("GEN_OS_NETWORK") == "1":
        args += ["-netdev", "user,id=network0", "-device", "virtio-net-device,netdev=network0"]
    if os.environ.get("QEMU_DATA"):
        args += ["-L", os.environ["QEMU_DATA"]]
    if allow_reboot:args.remove('-no-reboot')
    return args


def launch(recipe, *, kernel=None, graphics="auto", render_node=None, headless=False):
    if "terminal-maintenance" in recipe.features:
        raise ValueError("Terminal maintenance requires a disposable QEMU volume")
    # Lazy import: GPU probes reuse the compatibility QEMU command adapter.
    from .qemu_graphics import resolve_graphics, probe_kernel, cache_environment
    kernel = Path(kernel or recipe.image)
    verify_image(kernel, recipe)
    disk = system_disk()
    print(f"STORAGE={disk if disk else 'temporary development session'}", flush=True)
    backend, node, reason = resolve_graphics(graphics, render_node)
    if backend == "virgl":
        valid, reason = probe_kernel(kernel, recipe.variant.gic, node)
        if not valid:
            if graphics == "virgl":
                raise ValueError("Pilote GPU refusé : " + reason)
            backend, node, reason = "ramfb", None, "repli logiciel : " + reason
    print(f"DEVICE={recipe.device.id} / VARIANT={recipe.variant.name}", flush=True)
    print(recipe.display.describe(), flush=True)
    print(f"GRAPHICS={backend} / {node or 'CPU'} / {reason}", flush=True)
    print("Bouton latéral : F12 court = veille/réveil ; F12 maintenu = alimentation. Console : 'ui power' / 'ui power-menu'.", flush=True)
    if backend == "virgl" and not headless:
        print("GTK utilise le GPU du compositeur hôte ; --render-node sélectionne la sonde et EGL headless.", flush=True)
    # OGEN uses absolute tablet input; keep the host pointer visible in GTK.
    if backend == "virgl":
        frontend = "egl-headless,rendernode=" + node if headless else "gtk,gl=on,zoom-to-fit=on,show-cursor=on"
    else:
        frontend = "none" if headless else "gtk,zoom-to-fit=on,show-cursor=on"
    try:
        return subprocess.call(command(recipe, kernel, graphics=backend,allow_reboot=True) + ["-serial", "stdio", "-display", frontend],
                               env=cache_environment())
    except KeyboardInterrupt:
        return 0


def recipe_for_image(kernel, gic=2):
    if gic not in (2, 3):
        raise ValueError("only GICv2 and GICv3 are supported")
    if kernel is None:
        return resolve_recipe("qemu-virt", f"gic{gic}")
    try:
        metadata = json.loads(Path(kernel).with_suffix(".json").read_text())
        display = metadata["display"]
        return resolve_recipe("qemu-virt", f"gic{gic}", f'{display["width"]}x{display["height"]}',
                              display["layout"], metadata["features"])
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise ValueError("Image sans manifeste BSP valide : recompiler la cible") from error
