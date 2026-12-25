"""Trusted deployment adapter registry; manifests never provide commands.

Discovery protocols are deliberately registered elsewhere. Adding observations
or a research profile cannot install a production deployment implementation.
"""
from dataclasses import dataclass
import re
from types import MappingProxyType


@dataclass(frozen=True)
class Adapter:
    name: str
    image_format: str
    persistent_writes: bool

    def settings(self, data):
        if data.get("format") != self.image_format or data.get("persistent_writes") is not self.persistent_writes:
            raise ValueError("Deployment format/write policy differs from its trusted adapter")
        # The only implemented production adapter. Additional adapters own
        # their validation, staging, recovery and launch implementations.
        if self.name in ("qemu","qemu-uefi"):
            if (not isinstance(data.get("machine"), str) or not re.fullmatch(r"[a-z0-9.-]+", data["machine"])
                    or not isinstance(data.get("cpu"), str) or not re.fullmatch(r"[a-z0-9-]+", data["cpu"])
                    or type(data.get("cpus")) is not int or data["cpus"] != 1
                    or type(data.get("memory_mib")) is not int or data["memory_mib"] != (512 if self.name=="qemu-uefi" else 256)):
                raise ValueError("Unsupported QEMU handoff")
            return {key: data[key] for key in ("machine", "cpu", "cpus", "memory_mib")}
        raise ValueError("Deployment adapter has no validated settings implementation")


ADAPTERS = MappingProxyType({"qemu": Adapter("qemu", "elf64-aarch64", False), "qemu-uefi":Adapter("qemu-uefi","elf64-x86_64",False)})


def resolve(name):
    if name not in ADAPTERS:
        raise ValueError("No validated production deployment adapter: " + str(name))
    return ADAPTERS[name]


def launch(recipe, **options):
    adapter = resolve(recipe.device.deployment.adapter)
    recipe.device.require_buildable()
    if adapter.name == "qemu-uefi":
        from .pc import launch as pc_launch
        return pc_launch(recipe, **options)
    if adapter.name == "qemu":
        from .qemu import launch as qemu_launch
        return qemu_launch(recipe, **options)
    raise ValueError("Production deployment implementation unavailable")
