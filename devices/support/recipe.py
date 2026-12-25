"""A resolved, immutable build identity, independent of a deployment adapter."""
from dataclasses import dataclass, replace
import re
import tomllib
from .catalog import ROOT, Device, Variant, identifier, load
from display_profiles import Display, resolve


def deployment_version(recipe, version):
    """An explicitly selected artifact owns its version, never the checkout.

    CPU/BSP/display/features remain selected independently by the caller. This
    helper does not make a different board or incompatible artifact admissible.
    """
    if not isinstance(version, str) or len(version) > 64:
        raise ValueError('Invalid deployment version')
    match = re.fullmatch(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-([0-9A-Za-z.-]+))?(?:\+([0-9A-Za-z.-]+))?', version)
    if match is None or any(int(value) > 0xffffffff for value in match.groups()[:3]):
        raise ValueError('Invalid deployment SemVer')
    for index in (4, 5):
        value = match.group(index)
        if value is not None and any(not part or (index == 4 and part.isdigit() and len(part) > 1 and part[0] == '0')
                                     for part in value.split('.')):
            raise ValueError('Invalid deployment SemVer identifiers')
    return replace(recipe, os_version=version)


@dataclass(frozen=True)
class Recipe:
    device: Device
    variant: Variant
    display: Display
    features: tuple[str, ...]
    bsp_sha256: str
    os_version: str

    @property
    def flavor(self):
        return "-".join(self.features) or "normal"

    @property
    def cache(self):
        # Keep existing QEMU caches; profiles share compiled dependencies.
        flavor = "normal" if self.features == ("graphics-selftest",) else self.flavor
        if self.device.id=='qemu-x86-64-uefi':
            # One locked Cargo cache retains common ISA dependencies across
            # reference probes; immutable published images remain per feature.
            flavor='normal'
        return ROOT / "target" / self.variant.namespace / flavor

    @property
    def elf(self):
        return self.cache / self.device.kernel.target / "release" / "gen-kernel"

    @property
    def image(self):
        return ROOT / "target" / "boot" / self.variant.namespace / self.flavor / self.display.key / "gen-kernel"

    def describe(self):
        return {"device": self.device.id, "variant": self.variant.name, "os_version": self.os_version,
                "target": self.device.kernel.target, "features": list(self.features),
                "display": self.display.size, "layout": self.display.layout,
                "kernel_source": str(self.device.kernel.source.relative_to(ROOT)),
                "linker": str(self.device.kernel.linker.relative_to(ROOT)),
                "cache": str(self.cache.relative_to(ROOT)), "image": str(self.image.relative_to(ROOT)),
                "deployment": self.device.deployment.adapter,
                "format": self.device.deployment.format, "persistent_device_writes": False}


def resolve_recipe(device="qemu-virt", variant=None, screen=None, layout="adaptive", features=()):
    device = load(device) if isinstance(device, str) else device
    if device.architecture=='x86_64' and layout=='adaptive':layout='desktop'
    selected = device.variant(variant)  # Reject unimplemented ports before any subprocess or output.
    features = tuple(sorted(set(identifier(feature) for feature in features)))
    if any(feature not in device.kernel.test_features for feature in features):
        raise ValueError(f"{device.id}: unsupported test features")
    display = resolve(screen or device.default_display, layout)
    if not device.configurable_display and display.size != resolve(device.default_display).size:
        raise ValueError(f"{device.id}: display is fixed by the BSP")
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    if not isinstance(version, str) or not re.fullmatch(r"[0-9][a-zA-Z0-9.+-]{0,63}", version):
        raise ValueError("invalid OS release version")
    return Recipe(device, selected, display, features, device.fingerprint(), version)
