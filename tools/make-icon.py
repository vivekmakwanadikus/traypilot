# Regenerates assets/traypilot.{ico,res,rgba}. Run only when the artwork changes; needs Pillow.
import io
import struct
from pathlib import Path

from PIL import Image, ImageDraw

ASSETS = Path(__file__).resolve().parent.parent / "assets"
SIZES = [16, 20, 24, 32, 48, 64, 256]
TILE, MARK = (22, 79, 99, 255), (235, 245, 255, 255)


def draw(size):
    s = 1024  # Supersample, then shrink.
    image = Image.new("RGBA", (s, s), TILE[:3] + (0,))
    d = ImageDraw.Draw(image)
    d.rounded_rectangle((0, 0, s - 1, s - 1), radius=s * 0.2, fill=TILE)
    width = s * (0.125 if size <= 24 else 0.1)
    r = width / 2
    for points in (((0.24, 0.28), (0.47, 0.50), (0.24, 0.72)), ((0.54, 0.72), (0.77, 0.72))):
        points = [(x * s, y * s) for x, y in points]
        d.line(points, fill=MARK, width=round(width))
        for x, y in points:
            d.ellipse((x - r, y - r, x + r, y + r), fill=MARK)
    return image.resize((size, size), Image.Resampling.LANCZOS)


def frame(size):
    image = draw(size)
    if size == 256:
        png = io.BytesIO()
        image.save(png, "PNG")
        return png.getvalue()
    pixels = image.transpose(Image.Transpose.FLIP_TOP_BOTTOM).tobytes("raw", "BGRA")
    mask = bytes((size + 31) // 32 * 4 * size)
    header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, len(pixels), 0, 0, 0, 0)
    return header + pixels + mask


def resource(kind, ident, data):
    header = struct.pack("<IIHHHHIHHII", len(data), 32, 0xFFFF, kind, 0xFFFF, ident, 0, 0x1030, 0x409, 0, 0)
    return header + data + bytes(-len(data) % 4)


frames = [frame(size) for size in SIZES]
ico = group = struct.pack("<HHH", 0, 1, len(SIZES))
offset = 6 + 16 * len(SIZES)
res = struct.pack("<IIHHHH", 0, 32, 0xFFFF, 0, 0xFFFF, 0) + bytes(16)
for ident, (size, data) in enumerate(zip(SIZES, frames), 1):
    entry = struct.pack("<BBBBHHI", size % 256, size % 256, 0, 0, 1, 32, len(data))
    ico += entry + struct.pack("<I", offset)
    group += entry + struct.pack("<H", ident)
    res += resource(3, ident, data)
    offset += len(data)
ico += b"".join(frames)
res += resource(14, 1, group)
assert len(ico) == offset
assert Image.open(io.BytesIO(ico)).info["sizes"] == {(s, s) for s in SIZES}

(ASSETS / "traypilot.ico").write_bytes(ico)
(ASSETS / "traypilot.res").write_bytes(res)
(ASSETS / "traypilot.rgba").write_bytes(draw(32).tobytes())
