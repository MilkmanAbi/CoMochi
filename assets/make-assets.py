"""Makes CoMochi's icons from the logo artwork.

Usage: python assets/make-assets.py
Reads assets/comochi.png (the artwork, transparent background) and writes,
next to it:
  comochi-square.png   trimmed and centred on a square canvas (1024 px)
  comochi-256.png      notifications and the README
  comochi-64.png       small uses
  tray-16/20/24/32/40/48/64.png   the tray icon at each size
  comochi.ico          the programs' icon, 16 to 256 px
  installer-wizard.bmp, installer-small.bmp   for the installer's pages
  comochi.svg          a traced vector version (needs `pip install vtracer`)
"""
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
ART = HERE / "comochi.png"


def square(image: Image.Image, margin: float) -> Image.Image:
    """The artwork trimmed to what is drawn, centred on a square canvas."""
    box = image.getbbox()
    drawn = image.crop(box)
    side = int(max(drawn.size) * (1 + 2 * margin))
    canvas = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    canvas.paste(drawn, ((side - drawn.width) // 2, (side - drawn.height) // 2), drawn)
    return canvas


def bold(image: Image.Image, size: int) -> Image.Image:
    """The artwork for a tiny icon: its dark outline thickened first, so it
    still reads as a mochi at 16 pixels instead of a pale smudge."""
    from PIL import ImageFilter

    scale = image.width / size
    # About half a target pixel wider, whatever the size.
    width = max(3, int(scale * 0.4) | 1)
    grey = image.convert("L")
    alpha = image.getchannel("A")
    dark = Image.eval(grey, lambda v: 255 if v < 110 else 0)
    dark = Image.composite(dark, Image.new("L", image.size, 0), alpha.point(lambda a: 255 if a > 128 else 0))
    thick = dark.filter(ImageFilter.MaxFilter(width))
    ink = Image.new("RGBA", image.size, (70, 48, 46, 255))
    out = image.copy()
    out.paste(ink, (0, 0), thick)
    # The outline may grow past the shape's edge: keep it opaque there.
    out.putalpha(Image.eval(Image.merge("L", [alpha]), lambda a: a).point(lambda a: a))
    merged = Image.composite(ink, out, thick)
    return merged.resize((size, size), Image.LANCZOS)


def flat(image: Image.Image, size: tuple[int, int], background: tuple[int, int, int]) -> Image.Image:
    """The icon centred on a solid background, for bitmaps without transparency."""
    out = Image.new("RGB", size, background)
    side = int(min(size) * 0.8)
    icon = image.resize((side, side), Image.LANCZOS)
    out.paste(icon, ((size[0] - side) // 2, (size[1] - side) // 2), icon)
    return out


def main() -> None:
    art = Image.open(ART).convert("RGBA")
    # Pixels too faint to see would leave a haze in the icons' corners.
    art.putalpha(art.getchannel("A").point(lambda a: a if a > 40 else 0))
    big = square(art, 0.02).resize((1024, 1024), Image.LANCZOS)
    big.save(HERE / "comochi-square.png")
    for size in (256, 64):
        big.resize((size, size), Image.LANCZOS).save(HERE / f"comochi-{size}.png")
    # The tray icon is tiny: less margin, so the mochi fills it.
    tight = square(art, 0.0)
    for size in (16, 20, 24, 32, 40, 48, 64):
        image = bold(tight, size) if size <= 40 else tight.resize((size, size), Image.LANCZOS)
        # Resizing leaves a haze of nearly clear pixels round the edge.
        image.putalpha(image.getchannel("A").point(lambda a: a if a > 12 else 0))
        image.save(HERE / f"tray-{size}.png")
    big.save(
        HERE / "comochi.ico",
        sizes=[(s, s) for s in (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)],
    )
    cream = (255, 250, 244)
    flat(big, (164, 314), cream).save(HERE / "installer-wizard.bmp")
    flat(big, (55, 58), cream).save(HERE / "installer-small.bmp")
    try:
        import vtracer
    except ImportError:
        print("vtracer is not installed; comochi.svg left as it is")
        return
    vtracer.convert_image_to_svg_py(
        str(HERE / "comochi-square.png"),
        str(HERE / "comochi.svg"),
        colormode="color",
        hierarchical="stacked",
        mode="spline",
        filter_speckle=4,
        color_precision=6,
        layer_difference=16,
        corner_threshold=60,
        length_threshold=4.0,
        splice_threshold=45,
        path_precision=3,
    )
    # A view box, so the picture scales to whatever size it is shown at.
    svg = (HERE / "comochi.svg").read_text(encoding="utf-8")
    if "viewBox" not in svg:
        svg = svg.replace('width="1024" height="1024"', 'viewBox="0 0 1024 1024"', 1)
        (HERE / "comochi.svg").write_text(svg, encoding="utf-8")


if __name__ == "__main__":
    main()
