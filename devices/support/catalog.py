"""Versioned declarative BSP profiles; observations never enable a build."""
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import re
from .deployment_adapters import resolve as deployment_adapter

ROOT = Path(__file__).resolve().parents[2]
DEVICES = ROOT / "devices"


def identifier(value):
    if not isinstance(value, str) or not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", value):
        raise ValueError("invalid device, variant or feature identifier")
    return value


def repository_file(value, root=ROOT):
    if not isinstance(value, str) or Path(value).is_absolute():
        raise ValueError("BSP files must be repository-relative")
    path = (root / value).resolve()
    if not path.is_relative_to(root.resolve()) or not path.is_file():
        raise ValueError(f"missing or external BSP file: {value}")
    return path


@dataclass(frozen=True)
class Variant:
    name: str
    features: tuple[str, ...]
    namespace: str
    gic: int | None = None


@dataclass(frozen=True)
class Kernel:
    target: str
    feature: str
    source: Path
    linker: Path
    entry: Path
    extra_sources: tuple[Path, ...]
    load_start: int
    load_end: int
    test_features: tuple[str, ...]


@dataclass(frozen=True)
class Deployment:
    adapter: str
    format: str = "unavailable"
    machine: str = ""
    cpu: str = ""
    cpus: int = 1
    memory_mib: int = 0


@dataclass(frozen=True)
class Inspection:
    """Installed-system selectors, never a hardware attestation or flash grant."""
    adapter: str
    board: str
    hardware: str


@dataclass(frozen=True)
class Device:
    id: str
    name: str
    status: str
    architecture: str
    manifest: Path
    default_display: str
    configurable_display: bool
    default_variant: str | None
    variants: tuple[Variant, ...]
    kernel: Kernel | None
    deployment: Deployment
    evidence: Path | None
    blockers: tuple[str, ...]
    inspection: Inspection | None = None

    def require_buildable(self):
        if self.status != "supported" or self.kernel is None:
            raise ValueError(f"{self.id}: portage non démarrable. " + " ".join(self.blockers))

    def variant(self, name=None):
        self.require_buildable()
        name = identifier(name or self.default_variant)
        for variant in self.variants:
            if variant.name == name:
                return variant
        raise ValueError(f"{self.id}: variante inconnue {name}")

    def fingerprint(self):
        files = [self.manifest]
        if self.kernel:
            files += [self.kernel.source, self.kernel.linker, self.kernel.entry, *self.kernel.extra_sources]
        digest = hashlib.sha256()
        for path in files:
            contents = path.read_bytes()
            digest.update(len(contents).to_bytes(8, "little"))
            digest.update(contents)
        return digest.hexdigest()


def load(device_id="qemu-virt", *, root=ROOT):
    identifier(device_id)
    manifest = repository_file(f"devices/{device_id}/device.json", root)
    try:
        data = json.loads(manifest.read_text())
        if data["schema"] != 1 or data["id"] != device_id:
            raise ValueError("invalid BSP schema or identity")
        status = data["status"]
        if status not in ("supported", "research"):
            raise ValueError("invalid BSP status")
        display = data["display"]
        if not isinstance(display["configurable"], bool) or not isinstance(display["default"], str):
            raise ValueError("invalid display policy")
        deploy = data["deployment"]
        if deploy["persistent_writes"] is not False:
            raise ValueError("no persistent device deployment adapter is implemented")
        blockers = tuple(data["blockers"])
        if any(not isinstance(reason, str) or not reason for reason in blockers):
            raise ValueError("invalid porting blockers")
        inspection = None
        if "inspection" in data:
            probe = data["inspection"]
            if (probe.get("adapter") != "adb-usb"
                    or any(not isinstance(probe.get(key), str)
                           or not re.fullmatch(r"[a-zA-Z0-9_-]{1,64}", probe[key])
                           for key in ("board", "hardware"))):
                raise ValueError("invalid USB inspection selectors")
            inspection = Inspection(probe["adapter"], probe["board"], probe["hardware"])
        kernel = None
        variants = ()
        deployment = Deployment("unavailable")
        if status == "supported":
            if blockers:
                raise ValueError("no validated deployment adapter for this BSP")
            adapter = deployment_adapter(deploy["adapter"])
            settings = adapter.settings(deploy)
            k = data["kernel"]
            if (data["architecture"], k["target"]) not in (("aarch64","aarch64-unknown-none-softfloat"),("x86_64","x86_64-unknown-none")):
                raise ValueError("unsupported CPU/target contract")
            start, end = k["load_start"], k["load_end"]
            if (type(start) is not int or type(end) is not int or not 0 < start < end <= 2**32
                    or start % 4096 or end % 4096):
                raise ValueError("invalid kernel load window")
            kernel = Kernel(k["target"], identifier(k["feature"]),
                            *(repository_file(k[key], root) for key in ("source", "linker", "entry")),
                            tuple(repository_file(path, root) for path in k.get("extra_sources", [])),
                            start, end, tuple(identifier(f) for f in k["test_features"]))
            variants = tuple(Variant(identifier(name), tuple(identifier(f) for f in value["features"]),
                                     identifier(value["namespace"]), value.get("gic"))
                             for name, value in data["variants"].items())
            if (not variants or len({v.namespace for v in variants}) != len(variants)
                    or any((type(v.gic) is not int or v.gic not in (2,3)) if data["architecture"]=="aarch64" else v.gic is not None for v in variants)
                    or any(("gic-v3" in v.features) != (v.gic == 3) for v in variants)
                    or data["default_variant"] not in {v.name for v in variants}):
                raise ValueError("invalid board variants")
            for variant in variants:
                # Existing QEMU artifact/cache paths are retained during migration.
                namespace = f"qemu-gic{variant.gic}" if device_id == "qemu-virt" else f"{device_id}-{variant.name}"
                if variant.namespace != namespace:
                    raise ValueError("BSP artifact namespace must be unique to its device/variant")
            # Named adapter settings, never executable commands from a manifest.
            deployment = Deployment(adapter.name, adapter.image_format, **settings)
        elif deploy["adapter"] != "unavailable" or "kernel" in data or not blockers:
            raise ValueError("research profiles must remain non-executable and explain blockers")
        return Device(device_id, data["name"], status, data["architecture"], manifest,
                      display["default"], display["configurable"], data.get("default_variant"),
                      variants, kernel, deployment,
                      repository_file(data["evidence"], root) if "evidence" in data else None,
                      blockers, inspection)
    except (KeyError, TypeError, json.JSONDecodeError) as error:
        raise ValueError(f"invalid BSP manifest {device_id}: {error}") from error


def catalogue():
    return tuple(load(path.parent.name) for path in sorted(DEVICES.glob("*/device.json"))
                 if not path.parent.name.startswith("_"))
