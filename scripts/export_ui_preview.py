#!/usr/bin/env python3
"""Export the real Rust renderer's frames; Pillow is optional for the GIF."""
from pathlib import Path
import argparse
from ppm_to_png import convert


def export(directory, keep_frames=False):
    directory = Path(directory)
    # Profile previews use maximum-apps.ppm / low-settings.ppm; all root
    # frames are stills, while animation sources live in named subdirectories.
    stills = sorted(directory.glob("*.ppm"))
    for source in stills:
        destination = source.with_suffix(".png")
        convert(source, destination)
        if not keep_frames:
            source.unlink()
        print(destination)
    try:
        from PIL import Image
    except ImportError:
        # Keep compressed frames if GIF assembly is unavailable. Raw PPM frames
        # otherwise accumulate hundreds of megabytes after every preview run.
        for source in sorted(directory.glob("*/*.ppm")):
            convert(source, source.with_suffix(".png"))
            if not keep_frames:
                source.unlink()
        print("PNG frames ready; Pillow is optional for assembling motion GIFs.")
        return
    for source_dir, name in [("setup-forward", "setup-forward"), ("setup-keyboard", "setup-keyboard"), ("setup-complete", "setup-complete"), ("ui-motion", "permission-motion"),
                             ("controls-motion", "control-center-motion"), ("controls-reorder", "controls-reorder"), ("widgets-motion", "widgets-motion"),
                             *((f"controls-{part}-motion", f"controls-{part}-motion") for part in ("contacts", "settings")),
                             ("apps-motion", "apps-motion"), ("search-motion", "search-motion"),
                             ("keyboard-motion", "keyboard-motion"),
                             ("widget-scroll-motion", "widget-scroll-motion"),
                             ("continuity-widget-resize", "widget-resize"),
                             ("continuity-widget-tags", "widget-tags"),
                             ("continuity-widget-tag-search", "widget-tag-search"),
                             ("continuity-widget-tag-cover", "widget-tag-cover"),
                             ("keyboard-preview-fade", "keyboard-preview-fade"),
                             ("glass-parallax", "glass-parallax"),
                             ("glass-concentration", "glass-concentration"),
                             *((f"lock-{part}", f"lock-{part}") for part in ("checking", "accepted", "rejected")),
                             ("settings-return", "settings-return"),
                             ("window-return", "window-return"),
                             ("settings-forward", "settings-forward"), ("settings-back", "settings-back"),
                             *((f"continuity-{part}", f"continuity-{part}") for part in ("controls", "rail", "rail-widgets", "home-search", "home-drop", "home-reflow", "shelf", "header-app", "communication", "communication-content", "search", "tasks-close", "widgets-float", "apps-float")),
                             *((f"folder-{part}", f"folder-{part}") for part in ("open", "enter", "child", "back", "root", "search"))]:
        frames = []
        folder = directory / source_dir
        sources = sorted(folder.glob("*.ppm")) or sorted(folder.glob("*.png"))
        for source in sources:
            with Image.open(source) as frame:
                frames.append(frame.convert("RGB"))
        if not frames:
            continue
        # GIF timing is rounded from the 16 ms samples to 20 ms; pauses aid review.
        durations = [20] * len(frames)
        if source_dir.startswith("setup-"):
            durations = [40] * len(frames)
            durations[0], durations[-1] = 500, 900
        elif source_dir == "keyboard-preview-fade":
            # One held frame, fifteen 30 ms fade intervals, then the cleared frame.
            durations = [180] + [30] * (len(frames) - 2) + [1000]
        elif source_dir in ("controls-contacts-motion", "controls-settings-motion") and len(frames) == 14:
            # Real samples from the opening and closing shade, with a pause on
            # the unobscured app and on the fully expanded Controls endpoint.
            durations = [600, 20, 30, 40, 50, 60, 200, 600, 40, 40, 60, 80, 180, 600]
        else:
            durations[0], durations[-1] = 900, 1800
        destination = directory / (name + ".gif")
        frames[0].save(destination, save_all=True, append_images=frames[1:],
                      duration=durations, loop=0, disposal=2)
        for frame in frames:
            frame.close()
        if not keep_frames:
            for source in sources:
                source.unlink()
            if not any(folder.iterdir()):
                folder.rmdir()
        print(destination)
    gallery(directory)


def gallery(directory):
    """Assemble real renderer captures without repainting any UI content."""
    parts = ("controls", "rail", "communication", "search")
    stages = ("begin", "middle", "end", "reversed")
    labels = {"controls": "Controles", "rail": "Apps ouvertes / rail",
              "communication": "Communication", "search": "Recherche dossier"}
    rows = [[(f"{labels[part]} - {stage}",
              directory / f"ui-continuity-{part}-{stage}.png") for stage in stages]
            for part in parts]
    gallery_sheet(rows, directory / "continuity-gallery.png")

    views = (("home", "Accueil"), ("controls", "Controles"),
             ("apps-edit", "Applications - edition"), ("widgets-edit", "Widgets - edition"),
             ("contacts", "Communication - Contacts"), ("phone", "Communication - Telephone"),
             ("search", "Recherche dans un dossier"), ("preferences", "Affichage"),
             ("settings", "Parametres"), ("data-sharing", "Partage des donnees"),
             ("home-left", "Accueil - gaucher"), ("controls-left", "Controles - gaucher"))
    cells = [(label, directory / f"ui-adaptive-{name}.png") for name, label in views]
    gallery_sheet([cells[start:start + 4] for start in range(0, len(cells), 4)],
                  directory / "adaptive-gallery.png")

    rows = [[(f"{method} - {stage}", directory / f"ui-adaptive-lock-{method}-{stage}.png")
             for stage in ("begin", "middle", "end", "return")]
            for method in ("pattern", "pin", "phrase")]
    gallery_sheet(rows, directory / "lock-gallery.png")
    gallery_sheet([[(f"Succes - {stage}", directory / f"ui-adaptive-lock-success-{stage}.png")
                    for stage in ("middle", "end")]], directory / "lock-success-gallery.png")


def gallery_sheet(rows, destination):
    from PIL import Image, ImageDraw
    if not all(path.is_file() for row in rows for _, path in row):
        return
    cell_width, caption = 240, 30
    with Image.open(rows[0][0][1]) as source:
        cell_height = round(source.height * cell_width / source.width)
    columns = max(len(row) for row in rows)
    sheet = Image.new("RGB", (cell_width * columns, (cell_height + caption) * len(rows)), "#101622")
    draw = ImageDraw.Draw(sheet)
    for row, cells in enumerate(rows):
        for column, (label, path) in enumerate(cells):
            x, y = column * cell_width, row * (cell_height + caption)
            draw.text((x + 8, y + 8), label, fill="white")
            with Image.open(path) as source:
                sheet.paste(source.convert("RGB").resize((cell_width, cell_height),
                            Image.Resampling.LANCZOS), (x, y + caption))
    sheet.save(destination)
    sheet.close()
    print(destination)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", default="artifacts/ui-preview")
    parser.add_argument("--keep-frames", action="store_true", help="Keep intermediate frames for debugging")
    args = parser.parse_args()
    export(args.directory, args.keep_frames)
