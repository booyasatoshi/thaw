#!/usr/bin/env python3
"""Export Thaw artwork for desktop, website, native menus and boot images."""

from __future__ import annotations

import argparse
import hashlib
import io
import json
from pathlib import Path

import cairosvg
from PIL import Image, ImageChops, ImageDraw, ImageOps
from prepare_boot_artwork import prepare as prepare_boot

ROOT = Path(__file__).resolve().parents[1]
MASTER = ROOT / "assets/brand/thaw-master.png"
BACKGROUND = "black"


def png(image: Image.Image, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    image.save(path, format="PNG", optimize=False, compress_level=9)


def artwork(source: Path) -> Image.Image:
    if source.suffix.lower() == ".svg":
        rendered = cairosvg.svg2png(url=str(source), output_width=1254)
        return Image.open(io.BytesIO(rendered)).convert("RGBA")
    with Image.open(source) as original:
        image = ImageOps.exif_transpose(original).convert("RGBA")
    # Only crop empty black margin: preserve the lettering, frost and drops.
    red, green, blue, alpha = image.split()
    light = ImageChops.lighter(ImageChops.lighter(red, green), blue)
    bounds = ImageChops.multiply(light, alpha).point(lambda value: 255 if value > 12 else 0).getbbox()
    if bounds:
        pad = max(2, image.width // 50)
        left, top, right, bottom = bounds
        image = image.crop(
            (max(0, left - pad), max(0, top - pad), min(image.width, right + pad), min(image.height, bottom + pad))
        )
    return image


def mark(source: Path, side: int) -> Image.Image:
    fitted = ImageOps.contain(artwork(source), (side, side), Image.Resampling.LANCZOS)
    image = Image.new("RGBA", (side, side), BACKGROUND)
    image.alpha_composite(fitted, ((side - fitted.width) // 2, (side - fitted.height) // 2))
    return image


def mac_icon(source: Path) -> Image.Image:
    image = Image.new("RGBA", (1024, 1024), BACKGROUND)
    image.alpha_composite(mark(source, 820), (102, 102))
    alpha = Image.new("L", image.size)
    ImageDraw.Draw(alpha).rounded_rectangle((80, 80, 944, 944), radius=192, fill=255)
    image.putalpha(alpha)
    return image


def glyph(image: Image.Image, side: int, opacity: int) -> Image.Image:
    fitted = image.resize((side, side), Image.Resampling.LANCZOS)
    alpha = ImageChops.multiply(ImageOps.grayscale(fitted), fitted.getchannel("A"))
    if opacity != 255:
        alpha = alpha.point(lambda value: value * opacity // 255)
    white = Image.new("RGBA", (side, side), "white")
    white.putalpha(alpha)
    return white


def terminal_logo(image: Image.Image, directory: Path) -> None:
    """Keep one sampled RGB triplet per padded two-by-four braille cell."""
    image = image.resize((64, 64), Image.Resampling.LANCZOS)
    pixels = image.load()
    bits = ((1, 8), (2, 16), (4, 32), (64, 128))
    rows = []
    colors = []
    for y in range(0, 64, 4):
        row = ""
        shades = []
        for x in range(0, 64, 2):
            cell = 0
            visible = []
            for dy in range(4):
                for dx in range(2):
                    red, green, blue, alpha = pixels[x + dx, y + dy]
                    if alpha >= 64 and max(red, green, blue) >= 32:
                        cell |= bits[dy][dx]
                        visible.append((red, green, blue))
            row += chr(0x2800 + cell) if cell else " "
            shades.append(
                tuple(sum(rgb[channel] for rgb in visible) // len(visible) for channel in range(3))
                if visible
                else (0, 0, 0)
            )
        rows.append(row.rstrip())
        colors.append(shades)
    while rows and not rows[-1]:
        rows.pop()
        colors.pop()
    while rows and not rows[0]:
        rows.pop(0)
        colors.pop(0)
    width = max(map(len, rows))
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "logo.txt").write_text("\n".join(rows) + "\n")
    (directory / "logo.rgb").write_bytes(bytes(channel for row in colors for rgb in row[:width] for channel in rgb))


def export(source: Path, output: Path) -> dict:
    original = source.read_bytes()
    image = mark(source, 512)
    png(image, output / "assets/brand/thaw-mark.png")
    wordmark = artwork(source)
    wordmark = ImageOps.contain(wordmark, (960, 960), Image.Resampling.LANCZOS)
    png(wordmark, output / "assets/brand/thaw-wordmark.png")
    png(wordmark, output / "docs/assets/thaw-wordmark.png")
    icon = image.resize((256, 256), Image.Resampling.LANCZOS)
    png(icon, output / "assets/icon/unfr0zen.png")
    mac = mac_icon(source)
    png(mac.resize((512, 512), Image.Resampling.LANCZOS), output / "assets/icon/unfr0zen-macos.png")
    icon.save(
        output / "assets/icon/unfr0zen.ico",
        format="ICO",
        sizes=[(side, side) for side in (16, 24, 32, 48, 64, 128, 256)],
    )
    mac.save(output / "assets/icon/unfr0zen.icns", format="ICNS")
    png(icon, output / "docs/assets/logo.png")
    touch = Image.new("RGBA", (180, 180), BACKGROUND)
    touch.alpha_composite(mark(source, 180))
    png(touch.convert("RGB"), output / "docs/assets/apple-touch-icon.png")
    icon.save(output / "docs/favicon.ico", format="ICO", sizes=[(side, side) for side in (16, 32, 48)])
    png(image.resize((192, 192), Image.Resampling.LANCZOS), output / "platform/common/nlclient/assets/unfr0zen.png")
    png(glyph(image, 80, 190), output / "platform/common/nlclient/assets/unfr0zen-glyph.png")
    png(glyph(image, 52, 255), output / "platform/common/nlclient/assets/gen-e/unfr0zen-glyph.png")
    boot = output / "assets/boot"
    png(image, boot / "thaw-master.png")
    prepare_boot(boot / "thaw-master.png", boot)
    prompt = {
        "file": "thaw-master.png",
        "source": f"../brand/{source.name}",
        "method": "Deterministic 512 px export of the selected Thaw artwork; see assets/brand for design provenance.",
    }
    (boot / "prompt.json").write_text(json.dumps(prompt, indent=2) + "\n")
    png(Image.open(boot / "recovery-logo.png"), output / "platform/common/uboot/boot-logo.png")
    terminal_logo(image, output / "crates/unfr0zen-host/src")
    paths = [
        "assets/brand/thaw-mark.png",
        "assets/brand/thaw-wordmark.png",
        "docs/assets/thaw-wordmark.png",
        "assets/icon/unfr0zen.png",
        "assets/icon/unfr0zen-macos.png",
        "assets/icon/unfr0zen.ico",
        "assets/icon/unfr0zen.icns",
        "docs/assets/logo.png",
        "docs/assets/apple-touch-icon.png",
        "docs/favicon.ico",
        "assets/boot/thaw-master.png",
        "assets/boot/boot-splash.png",
        "assets/boot/boot-animation.png",
        "assets/boot/recovery-logo.png",
        "assets/boot/boot-screen-preview.png",
        "platform/common/uboot/boot-logo.png",
        "platform/common/nlclient/assets/unfr0zen.png",
        "platform/common/nlclient/assets/unfr0zen-glyph.png",
        "platform/common/nlclient/assets/gen-e/unfr0zen-glyph.png",
        "crates/unfr0zen-host/src/logo.txt",
        "crates/unfr0zen-host/src/logo.rgb",
    ]
    record = {
        "source": source.name,
        "source_sha256": hashlib.sha256(original).hexdigest(),
        "exporter": "utils/prepare_thaw_branding.py",
        "pillow": Image.__version__,
        "cairosvg": cairosvg.__version__,
        "sha256": {path: hashlib.sha256((output / path).read_bytes()).hexdigest() for path in paths},
    }
    (output / "assets/brand/exports.json").write_text(json.dumps(record, indent=2) + "\n")
    return record


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=MASTER)
    parser.add_argument(
        "--output-root",
        type=Path,
        default=ROOT,
        help="repository layout to write; a temporary directory can verify reproducibility",
    )
    args = parser.parse_args()
    print(json.dumps(export(args.source, args.output_root), indent=2))


if __name__ == "__main__":
    main()
