"""Draws the app's icons in src-tauri/icons from the pixel mark (src/assets/mark-pixel.svg).

The sprout sits on night moss. Windows gets the tile edge to edge; a Mac leaves a margin around it
(Apple's grid: 824 of 1024). The Mac's menu bar gets the silhouette alone, which macOS colours.
Needs Pillow. Run from desktop/: python scripts/make-icons.py
"""
import re
from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent.parent
ICONS = HERE / 'src-tauri' / 'icons'
NIGHT = (14, 18, 13, 255)
SVG = (HERE / 'src' / 'assets' / 'mark-pixel.svg').read_text(encoding='utf8')
W, H = 20, 22


def cells():
    for path in re.finditer(r'<path fill="#(\w{6})" d="([^"]+)"', SVG):
        colour = tuple(int(path[1][i:i + 2], 16) for i in (0, 2, 4)) + (255,)
        for run in re.finditer(r'M(\d+) (\d+)h(\d+)v1', path[2]):
            for x in range(int(run[1]), int(run[1]) + int(run[3])):
                yield x, int(run[2]), colour


MARK = Image.new('RGBA', (W, H))
for x, y, colour in cells():
    MARK.putpixel((x, y), colour)


def mark(height, silhouette=False):
    """The sprout about `height` tall: whole pixels when that comes close, else scaled smoothly."""
    art = MARK
    if silhouette:
        art = Image.new('RGBA', (W, H))
        art.paste((0, 0, 0, 255), mask=MARK.getchannel('A'))
    cell = max(1, round(height / H))
    if 0.8 < cell * H / height < 1.2:
        return art.resize((W * cell, H * cell), Image.NEAREST)
    big = art.resize((W * 40, H * 40), Image.NEAREST)
    return big.resize((round(height * W / H), round(height)), Image.LANCZOS)


def tile(size, margin=0.0):
    body = round(size * (1 - 2 * margin))
    scale = 4
    mask = Image.new('L', (body * scale,) * 2)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, body * scale - 1, body * scale - 1), body * scale * 0.225, 255)
    plate = Image.new('RGBA', (body, body), NIGHT)
    plate.putalpha(mask.resize((body, body), Image.LANCZOS))
    sprout = mark(body * 0.68)
    plate.alpha_composite(sprout, ((body - sprout.width) // 2, (body - sprout.height) // 2))
    out = Image.new('RGBA', (size, size))
    out.paste(plate, ((size - body) // 2,) * 2)
    return out


def main():
    for file in ICONS.glob('*.png'):
        if file.name == 'tray-mac.png':
            continue
        tile(Image.open(file).width).save(file)
    sizes = [16, 24, 32, 48, 64, 128, 256]
    tile(256).save(ICONS / 'icon.ico', sizes=[(s, s) for s in sizes], append_images=[tile(s) for s in sizes[:-1]])
    mac = [16, 32, 64, 128, 256, 512, 1024]
    tile(1024, 100 / 1024).save(ICONS / 'icon.icns', append_images=[tile(s, 100 / 1024) for s in mac[:-1]])
    tray = Image.new('RGBA', (44, 44))
    sprout = mark(38, silhouette=True)
    tray.alpha_composite(sprout, ((44 - sprout.width) // 2, (44 - sprout.height) // 2))
    tray.save(ICONS / 'tray-mac.png')


if __name__ == '__main__':
    main()
