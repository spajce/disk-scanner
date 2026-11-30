"""Draw the Disk Scanner icon and write every format the three desktops want.

The mark is the app's own chart: concentric arcs (a sunburst) around an empty
hub, on the same dark card the window uses.

Outputs, all under `apps/desktop-gpui/assets`:

- `icon.ico` — Windows, one hand-written entry per size so the small drawings
  stay crisp instead of being rescaled from the big one.
- `icon.png` — 512 px, embedded in the macOS binary as its Dock icon and used
  anywhere a single square PNG is asked for.
- `AppIcon.icns` — macOS, the whole Retina ladder, including the 1024 px slot.
- `linux/hicolor/<N>x<N>/apps/disk-scanner.png` — the freedesktop icon theme
  layout that ships in the Linux archive.

Run it with any Python that has Pillow: `python3 scripts/make-icon.py`.
"""

from __future__ import annotations

import io
import struct
from pathlib import Path

from PIL import Image, ImageDraw

SIZE = 1024
ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "apps" / "desktop-gpui" / "assets"

BACKDROP_TOP = (18, 24, 35, 255)
BACKDROP_BOTTOM = (9, 13, 20, 255)
HUB = (12, 17, 25, 255)
RING_COLORS = [
    (96, 156, 255, 255),   # blue   — the biggest slice
    (86, 200, 176, 255),   # teal
    (232, 161, 58, 255),   # amber  — a file sliver
    (150, 120, 235, 255),  # violet
    (60, 110, 190, 255),   # deep blue
]

# (ring share of the used radius, slices as (start fraction, end fraction))
RINGS = [
    (0.00, 0.34, [(0.02, 0.46), (0.47, 0.63), (0.64, 0.80), (0.81, 0.99)]),
    (0.36, 0.62, [(0.02, 0.28), (0.30, 0.44), (0.45, 0.62), (0.63, 0.80), (0.82, 0.99)]),
    (0.64, 0.82, [(0.02, 0.20), (0.22, 0.40), (0.42, 0.60), (0.62, 0.80), (0.82, 0.99)]),
    (0.84, 0.94, [(0.02, 0.30), (0.32, 0.55), (0.57, 0.73), (0.75, 0.99)]),
]

# Two fat rings instead of four thin ones: below ~48 px the detail above
# collapses into an indistinct donut, so small sizes get their own drawing.
RINGS_SIMPLE = [
    (0.16, 0.48, [(0.02, 0.40), (0.45, 0.64), (0.69, 0.98)]),
    (0.53, 0.92, [(0.02, 0.32), (0.37, 0.60), (0.65, 0.98)]),
]

# Everything at and below this size is drawn with the simplified rings.
SIMPLE_BELOW = 48

# Windows wants a frame per DPI step; 256 is the largest an .ico can carry.
ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]

# The freedesktop icon theme asks for one directory per size.
LINUX_SIZES = [16, 24, 32, 48, 64, 128, 256, 512]

# macOS icon types and the pixel size each one holds. `icp4`–`ic07` are the
# plain sizes, `ic11`–`ic14` the @2x slots a Retina screen picks up, and `ic10`
# is 512 pt at 2x.
ICNS_TYPES = [
    (b"icp4", 16),
    (b"icp5", 32),
    (b"icp6", 64),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024),
    (b"ic11", 32),
    (b"ic12", 64),
    (b"ic13", 256),
    (b"ic14", 512),
]


def vertical_gradient(size: int, top, bottom) -> Image.Image:
    grad = Image.new("RGBA", (1, size))
    for y in range(size):
        t = y / max(1, size - 1)
        grad.putpixel(
            (0, y),
            tuple(round(top[i] + (bottom[i] - top[i]) * t) for i in range(4)),
        )
    return grad.resize((size, size))


def rounded_mask(size: int, radius: int) -> Image.Image:
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, size - 1, size - 1), radius, fill=255)
    return mask


def annulus_slice_mask(size: int, centre: float, outer: float, inner: float,
                       start_deg: float, end_deg: float) -> Image.Image:
    """Opaque wedge between two radii; drawn on an L mask so holes really cut."""
    mask = Image.new("L", (size, size), 0)
    draw = ImageDraw.Draw(mask)
    draw.pieslice(
        (centre - outer, centre - outer, centre + outer, centre + outer),
        start_deg,
        end_deg,
        fill=255,
    )
    if inner > 0.5:
        draw.ellipse(
            (centre - inner, centre - inner, centre + inner, centre + inner),
            fill=0,
        )
    return mask


def make_master(rings=RINGS) -> Image.Image:
    # Everything is drawn at 2x and downscaled, so the arc edges are smooth.
    scale = 2
    size = SIZE * scale
    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    plate = vertical_gradient(size, BACKDROP_TOP, BACKDROP_BOTTOM)
    canvas.paste(plate, (0, 0), rounded_mask(size, int(size * 0.22)))

    ctx = ImageDraw.Draw(canvas, "RGBA")
    centre = size / 2
    radius = size * 0.40
    hub = size * 0.115

    # Soft halo behind the chart, so the arcs read against the card. It has to
    # be composited rather than drawn: on an RGBA canvas a translucent fill
    # replaces the pixels (and the card under them) instead of blending.
    halo = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    ImageDraw.Draw(halo).ellipse(
        (centre - radius * 1.16, centre - radius * 1.16,
         centre + radius * 1.16, centre + radius * 1.16),
        fill=(40, 70, 120, 34),
    )
    canvas.alpha_composite(halo)

    for ring_index, (inner, outer, slices) in enumerate(rings):
        for slice_index, (start, end) in enumerate(slices):
            colour = RING_COLORS[(ring_index + slice_index) % len(RING_COLORS)]
            # 12 o'clock start, clockwise, small gaps between slices.
            mask = annulus_slice_mask(
                size,
                centre,
                radius * outer,
                radius * inner,
                -90 + 360 * start,
                -90 + 360 * end,
            )
            canvas.paste(Image.new("RGBA", (size, size), colour), (0, 0), mask)

    ctx.ellipse(
        (centre - hub, centre - hub, centre + hub, centre + hub),
        fill=HUB,
    )
    # A single bright tick in the hub, like the cursor line of the chart.
    ctx.line(
        (centre - hub * 0.55, centre, centre + hub * 0.55, centre),
        fill=RING_COLORS[0],
        width=max(2, int(size * 0.012)),
    )
    return canvas.resize((SIZE, SIZE), Image.LANCZOS)


def draw(master: Image.Image, simple: Image.Image, size: int) -> Image.Image:
    """The drawing for one pixel size: the full chart, or the small version."""
    source = simple if size < SIMPLE_BELOW else master
    return source.resize((size, size), Image.LANCZOS)


def png_bytes(image: Image.Image) -> bytes:
    buffer = io.BytesIO()
    image.save(buffer, format="PNG")
    return buffer.getvalue()


def write_ico(path: Path, frames: list[Image.Image]) -> None:
    """Write a multi-image .ico, keeping each frame exactly as rendered.

    Pillow always rebuilds every size from a single base image, which would
    throw away the simplified small-size drawings, so the container is written
    by hand: one PNG-compressed entry per frame (supported since Vista).
    """
    payloads = [png_bytes(frame) for frame in frames]

    header = struct.pack("<HHH", 0, 1, len(frames))
    offset = len(header) + 16 * len(frames)
    directory = bytearray()
    for frame, payload in zip(frames, payloads):
        size = frame.width
        directory += struct.pack(
            "<BBBBHHII",
            0 if size >= 256 else size,
            0 if size >= 256 else size,
            0,
            0,
            1,
            32,
            len(payload),
            offset,
        )
        offset += len(payload)

    path.write_bytes(header + bytes(directory) + b"".join(payloads))


def write_icns(path: Path, master: Image.Image, simple: Image.Image) -> None:
    """Write an .icns: a header, then one PNG block per icon type.

    The format is `icns`, the total length, then `type` + `length` + payload
    for every image, all big-endian. Modern macOS reads PNG in every slot.
    """
    body = bytearray()
    by_size: dict[int, bytes] = {}
    for kind, size in ICNS_TYPES:
        if size not in by_size:
            by_size[size] = png_bytes(draw(master, simple, size))
        payload = by_size[size]
        body += kind + struct.pack(">I", len(payload) + 8) + payload

    path.write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + bytes(body))


def write_linux_icons(directory: Path, master: Image.Image, simple: Image.Image) -> list[Path]:
    """The hicolor theme tree a Linux desktop looks the app up in."""
    written = []
    for size in LINUX_SIZES:
        target = directory / f"{size}x{size}" / "apps" / "disk-scanner.png"
        target.parent.mkdir(parents=True, exist_ok=True)
        draw(master, simple, size).save(target)
        written.append(target)
    return written


def main() -> None:
    ASSETS.mkdir(parents=True, exist_ok=True)
    master = make_master()
    simple = make_master(RINGS_SIMPLE)

    write_ico(ASSETS / "icon.ico", [draw(master, simple, size) for size in ICO_SIZES])

    # One square PNG, big enough for a Retina Dock icon when the binary is run
    # on its own rather than from a bundle.
    draw(master, simple, 512).save(ASSETS / "icon.png")

    write_icns(ASSETS / "AppIcon.icns", master, simple)
    linux = write_linux_icons(ASSETS / "linux" / "hicolor", master, simple)

    print("wrote", ASSETS / "icon.ico")
    print("wrote", ASSETS / "icon.png")
    print("wrote", ASSETS / "AppIcon.icns")
    print(f"wrote {len(linux)} PNGs under {ASSETS / 'linux' / 'hicolor'}")


if __name__ == "__main__":
    main()
