"""Generate assets/icon.png (256x256) and assets/icon.ico from one drawing.

The icon is a graphite tile with a small session tree: a root lamp and two
child lamps in MAX status hues (docs/DESIGN.md). Run: python assets/make_icon.py
"""

from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).parent
SIZES = [16, 24, 32, 48, 64, 256]

SURFACE = "#1A1B1F"
HAIRLINE = "#4A4C53"
LINE = "#A4A6AD"
ROOT = "#E8E8EB"
RUNNING = "#6FD08C"
WAITING = "#E3C26D"


def draw(size: int) -> Image.Image:
    # Draw at 8x on a 256-unit grid, then downsample for clean edges.
    scale = size * 8 / 256
    big = Image.new("RGBA", (size * 8, size * 8), (0, 0, 0, 0))
    d = ImageDraw.Draw(big)

    def s(v: float) -> int:
        return round(v * scale)

    def lamp(x: float, y: float, r: float, fill: str) -> None:
        d.ellipse([s(x - r), s(y - r), s(x + r), s(y + r)], fill=fill)

    d.rounded_rectangle(
        [s(8), s(8), s(248), s(248)],
        radius=s(48),
        fill=SURFACE,
        outline=HAIRLINE,
        width=max(1, s(8)),
    )
    stroke = max(1, s(18))
    d.line([s(84), s(76), s(84), s(180)], fill=LINE, width=stroke)
    d.line([s(84), s(180), s(150), s(180)], fill=LINE, width=stroke)
    d.line([s(84), s(118), s(150), s(118)], fill=LINE, width=stroke)
    lamp(84, 76, 30, ROOT)
    lamp(174, 118, 28, RUNNING)
    lamp(174, 180, 28, WAITING)
    return big.resize((size, size), Image.LANCZOS)


def main() -> None:
    images = [draw(n) for n in SIZES]
    images[-1].save(HERE / "icon.png")
    images[-1].save(
        HERE / "icon.ico",
        sizes=[(n, n) for n in SIZES],
        append_images=images[:-1],
    )


if __name__ == "__main__":
    main()
