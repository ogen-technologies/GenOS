#!/usr/bin/env python3
"""Display selection for host tools; the Rust HAL independently enforces limits.

The host preflight mirrors gen_hal::display for immediate actionable errors.
Boot smoke tests compare these calculations with the actual Rust configuration.
"""
import argparse
from dataclasses import dataclass
from pathlib import Path
import re
import tomllib

ROOT = Path(__file__).resolve().parent.parent
CATALOG = tomllib.loads((ROOT / "config" / "displays.toml").read_text())
DEFAULT = CATALOG["default"]
LAYOUTS = ("adaptive", "classic", "desktop")
# Mirrors gen_graphics::glass::cache_layout; boot smoke checks the total against Rust.
OPTICAL_CACHE_WORDS = 4 * (64 + 18 * 2 * 2 + 1600 * 2)


@dataclass(frozen=True)
class Display:
    width: int
    height: int
    layout: str = "adaptive"

    def __post_init__(self):
        if self.layout not in LAYOUTS:
            raise ValueError("LAYOUT doit être adaptive, classic ou desktop")
        if self.layout == "desktop":
            if (self.width, self.height) in ((1920, 1080), (3440, 1440)):
                return
            if not (800 <= self.width <= 1600 and 600 <= self.height <= 1000
                    and self.width >= self.height and self.width % 4 == 0 and self.height % 4 == 0):
                raise ValueError("Desktop : 800x600..1600x1000 natif (multiples de quatre), ou 1920x1080 / 3440x1440 à 150 %")
            return
        if not (480 <= self.width <= 2160 and 800 <= self.height <= 4096):
            raise ValueError("Dimensions admises : largeur 480..2160, hauteur 800..4096")
        if self.height < self.width or self.height * 2 > self.width * 5:
            raise ValueError("L'interface actuelle exige un format portrait entre 1:1 et 1:2,5")
        if self.width * self.height > 8_388_608:
            raise ValueError("Budget du framebuffer dépassé : 8 388 608 pixels maximum")

    @property
    def size(self):
        return f"{self.width}x{self.height}"

    @property
    def key(self):
        return f"{self.size}-{self.layout}"

    @property
    def logical_height(self):
        if self.layout == "desktop":
            if (self.width, self.height) == (3440, 1440):
                return 960
            return 720 if (self.width, self.height) == (1920, 1080) else self.height
        if self.layout == "classic":
            return 800
        return max(800, (self.height * 480 + self.width * 2) // (self.width * 4) * 4)

    @property
    def logical_width(self):
        if self.layout == "desktop":
            if (self.width, self.height) == (3440, 1440):
                return 2292
            return 1280 if (self.width, self.height) == (1920, 1080) else self.width
        return 480

    @property
    def compositor_budget(self):
        if self.layout == "desktop" and (self.width,self.height) == (3440,1440):
            return 48 * 1024 * 1024
        return (32 if self.layout == "desktop" else 16) * 1024 * 1024

    @property
    def presentation_budget(self):
        return 8 * 1024 * 1024 if self.layout == "desktop" else 0

    @property
    def framebuffer_bytes(self):
        return self.width * self.height * 4

    @property
    def compositor_bytes(self):
        pixels = self.logical_width * self.logical_height
        private_source = pixels if self.layout == "desktop" else 6 * 304 * (self.logical_height * 304 // 480)
        return (pixels * 4 + pixels // 8 + 160 * 160
                + private_source
                + OPTICAL_CACHE_WORDS) * 4

    @property
    def dma_bytes(self):
        scratch = (self.framebuffer_bytes + 4095) & ~4095
        return (scratch + 65536 + 0x1fffff) & ~0x1fffff

    def environment(self):
        return {"GEN_OS_DISPLAY_WIDTH": str(self.width),
                "GEN_OS_DISPLAY_HEIGHT": str(self.height),
                "GEN_OS_DISPLAY_LAYOUT": self.layout}

    def describe(self):
        density = " · interface 150 %" if self.layout == "desktop" and self.width != self.logical_width else ""
        # PC DMA is a BSP reservation shared by its PCI drivers, not this
        # generic framebuffer-plus-scratch estimate used by the ARM adapter.
        dma = "" if self.layout == "desktop" else f"DMA réservée {self.dma_bytes / 1048576:.0f} Mio · "
        return (f"Écran {self.size} · UI {self.logical_width}x{self.logical_height} · {self.layout}{density}\n"
                f"Framebuffer {self.framebuffer_bytes / 1048576:.2f} Mio · "
                f"{dma}"
                f"composition {self.compositor_bytes / 1048576:.2f} Mio\n"
                "Rendu logiciel en unités logiques, puis mise à l'échelle. "
                "Le profil s'applique au prochain démarrage de QEMU.")


def resolve(screen=DEFAULT, layout="adaptive"):
    if screen == "default":
        screen = DEFAULT
    value = CATALOG["profiles"].get(screen, {}).get("size", screen)
    if not re.fullmatch(r"[0-9]{3,4}x[0-9]{3,4}", value):
        raise ValueError("SCREEN inconnu : utiliser un profil de `make displays` ou LARGEURxHAUTEUR")
    width, height = map(int, value.split("x"))
    return Display(width, height, layout)


def image_path(display, gic=2, variant="normal"):
    if gic not in (2, 3) or not re.fullmatch(r"[a-z0-9-]+", variant):
        raise ValueError("invalid board or build variant")
    from device_support.recipe import resolve_recipe
    if display.layout == "desktop":
        recipe = resolve_recipe("qemu-x86-64-uefi", "default", display.size, display.layout)
        return recipe.image
    recipe = resolve_recipe("qemu-virt", f"gic{gic}", display.size, display.layout)
    # Variant is the legacy test-flavor directory, not an arbitrary board path.
    return recipe.image.parents[2] / variant / display.key / "gen-kernel"


def verify_image(path, display, gic=2):
    """Never boot a stale cache ELF belonging to a different display profile."""
    from device_support.recipe import resolve_recipe
    from device_support.artifacts import verify_image as verify_artifact
    recipe = resolve_recipe("qemu-x86-64-uefi", "default", display.size, display.layout) if display.layout == "desktop" else resolve_recipe("qemu-virt", f"gic{gic}", display.size, display.layout)
    verify_artifact(path, recipe)


def arguments(parser):
    parser.add_argument("--screen", default=DEFAULT, help="profil ou LARGEURxHAUTEUR")
    parser.add_argument("--layout", choices=LAYOUTS, default="adaptive")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    arguments(parser)
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--image-path", action="store_true")
    parser.add_argument("--gic", type=int, choices=(2, 3), default=2)
    args = parser.parse_args()
    try:
        if args.list:
            for name, profile in CATALOG["profiles"].items():
                display = resolve(name, profile.get("layout", "adaptive"))
                print(f"{name:15} {display.size:10} UI {display.logical_width}x{display.logical_height:<4}  {profile['description']}")
            print("Personnalisé : make run SCREEN=1200x2600 ; LAYOUT=classic pour conserver la composition 480x800.")
        else:
            display = resolve(args.screen, args.layout)
            print(image_path(display, args.gic) if args.image_path else display.describe())
    except ValueError as error:
        parser.error(str(error))
