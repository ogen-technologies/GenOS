"""Bind every output to its BSP, variant, CPU, display and exact bytes.

These hashes detect mixups/corruption; they are not a secure-boot signature.
"""
from dataclasses import asdict
from contextlib import contextmanager
import hashlib
import io
import json
import os
from pathlib import Path
import tarfile
import tempfile
from .catalog import ROOT


def metadata(recipe, image):
    return {"schema": 2, "device": recipe.device.id, "variant": recipe.variant.name,
            "os_version": recipe.os_version,
            "target": recipe.device.kernel.target, "bsp_sha256": recipe.bsp_sha256,
            "features": list(recipe.features), "format": recipe.device.deployment.format,
            "display": asdict(recipe.display), "sha256": hashlib.sha256(image).hexdigest()}


def verify_metadata(value, image, recipe):
    if recipe.device.fingerprint() != recipe.bsp_sha256 or value != metadata(recipe, image):
        raise ValueError("Image absente, modifiée ou incompatible avec le BSP, la variante ou l'affichage. Recompiler cette cible.")


def verify_image(path, recipe):
    path = Path(path)
    try:
        if path.stat().st_size > 64 * 1024 * 1024 or path.with_suffix(".json").stat().st_size > 16384:
            raise ValueError("artifact exceeds development image limits")
        value = json.loads(path.with_suffix(".json").read_text())
        verify_metadata(value, path.read_bytes(), recipe)
        return value
    except (OSError, TypeError, KeyError, json.JSONDecodeError) as error:
        raise ValueError(f"Image ou manifeste manquant/invalide : {path}") from error


def publish(recipe):
    destination = recipe.image
    destination.parent.mkdir(parents=True, exist_ok=True)
    image = recipe.elf.read_bytes()
    value = metadata(recipe, image)
    verify_metadata(value, image, recipe)
    # A concurrent launch observes the old inode, or rejects an incomplete pair.
    with tempfile.TemporaryDirectory(prefix=".publish-", dir=destination.parent) as temporary:
        staged = Path(temporary) / "gen-kernel"
        staged.write_bytes(image)
        staged.with_suffix(".json").write_text(json.dumps(value, indent=2) + "\n")
        os.replace(staged, destination)
        os.replace(staged.with_suffix(".json"), destination.with_suffix(".json"))
    return destination


def _package_contents(path, recipe, *, deployment=False):
    if "terminal-maintenance" in recipe.features:
        raise ValueError("Terminal maintenance is restricted to local QEMU tests")
    try:
        with tarfile.open(path, "r:gz") as archive:
            members = []
            for member in archive:
                members.append(member)
                if len(members) > 2 or member.size > 64 * 1024 * 1024:
                    raise ValueError("deployment package limit exceeded")
            if (len(members) != 2 or {m.name for m in members} != {"gen-kernel", "manifest.json"}
                    or any(not m.isfile() or m.size > 64 * 1024 * 1024 for m in members)
                    or archive.getmember("manifest.json").size > 16384):
                raise ValueError("invalid deployment package members")
            value = json.load(archive.extractfile("manifest.json"))
            image = archive.extractfile("gen-kernel").read()
            if deployment:
                from .recipe import deployment_version
                recipe = deployment_version(recipe, value.get('os_version'))
            verify_metadata(value, image, recipe)
            return value, image
    except (OSError, tarfile.TarError, json.JSONDecodeError) as error:
        raise ValueError("invalid deployment package") from error


def verify_package(path, recipe):
    return _package_contents(path, recipe)[0]


def package_recipe(path, recipe):
    """Select the explicit archive's SemVer while retaining the caller's BSP."""
    from .recipe import deployment_version
    value, _image = _package_contents(path, recipe, deployment=True)
    return deployment_version(recipe, value['os_version'])


@contextmanager
def staged_package(path, recipe):
    """Hold an exact verified release for the emulator's entire lifetime.

    No archive paths are extracted; only two bounded known files are written.
    Concurrent builds cannot replace this version underneath a launch.
    """
    value, image = _package_contents(path, recipe)
    with tempfile.TemporaryDirectory(prefix="ogen-device-") as folder:
        kernel = Path(folder) / "gen-kernel"
        kernel.write_bytes(image)
        kernel.with_suffix(".json").write_text(json.dumps(value))
        verify_image(kernel, recipe)
        yield kernel


def package(recipe):
    if "terminal-maintenance" in recipe.features:
        raise ValueError("Terminal maintenance is restricted to local QEMU tests")
    value = verify_image(recipe.image, recipe)
    image = recipe.image.read_bytes()
    verify_metadata(value, image, recipe)  # Do not package a concurrent replacement.
    manifest = (json.dumps(value, sort_keys=True, indent=2) + "\n").encode()
    identity = hashlib.sha256(manifest).hexdigest()[:20]
    folder = ROOT / "target" / "packages" / recipe.device.id / recipe.variant.name
    folder.mkdir(parents=True, exist_ok=True)
    destination = folder / f"gen-os-{recipe.os_version}-{recipe.display.key}-{identity}.tar.gz"
    if destination.exists():
        verify_package(destination, recipe)
        return destination
    with tempfile.TemporaryDirectory(prefix=".package-", dir=folder) as temporary:
        staged = Path(temporary) / "release.tar.gz"
        with tarfile.open(staged, "w:gz") as archive:
            for name, contents in [("gen-kernel", image), ("manifest.json", manifest)]:
                info = tarfile.TarInfo(name)
                info.size, info.mode = len(contents), 0o644
                archive.addfile(info, io.BytesIO(contents))
        verify_package(staged, recipe)
        os.replace(staged, destination)
    return destination
