"""Compatibility facade for the QEMU BSP adapter; no implicit USB target."""
from device_support.catalog import ROOT, load
from device_support.recipe import resolve_recipe
from device_support.qemu import command as device_command, recipe_for_image

TARGET = load().kernel.target


def kernel_path(gic=2, variant="normal"):
    features = () if variant == "normal" else (variant,)
    return resolve_recipe("qemu-virt", f"gic{gic}", "480x800", features=features).elf


KERNEL = resolve_recipe().image


def command(kernel=None, gic=2, *, graphics="ramfb", services=True, allow_reboot=False):
    return device_command(recipe_for_image(kernel, gic), kernel, graphics=graphics,
                          services=services, allow_reboot=allow_reboot)
