"""Draws the letters of the leader cards into crates/pellicula/assets/card-font.bin.

    python make_font.py DejaVuSansMono-Bold.ttf OUTPUT.bin

The font is DejaVu Sans Mono Bold 2.37 (Bitstream Vera licence, see
crates/pellicula/assets/LICENSE-DejaVu.txt). Only the letters the cards use are drawn, at the two
sizes the cards use, as grey levels cut to their own size. The program draws the cards from this file
and needs no font on the computer.

File: LZ4 block with its size in front (4 bytes, little-endian) of
    count u16, then per glyph: size u8, character u8, x i16, y i16, width u16, height u16,
    then width*height grey levels (0 to 255, 255 = full ink),
    advance of each size as u16 in hundredths of a pixel: first for 64, then for 130.
"""

import struct
import sys

import lz4.block
from PIL import Image, ImageDraw, ImageFont

SIZES = (64, 130)
BIG = "PELICUAHOWTRD"
SMALL = (
    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 "
    "Encrypted files are stored in this film. It is data, not a film to watch. Format 2. Do not edit "
    "or re-compress it. To get the files back you need Pellicula 0123456789 or newer and your key: "
    "pellicula decode FILE.mp4 FOLDER pellicula.nhaajt.com github.com/nhxzjt/pellicula "
    "Next: how to read it. How to read it The next pictures carry a text. Skip 24 pixels at the top "
    "and bottom. The rest: squares of 16x16 pixels. Bright = 1, dark = 0. Read by rows, left to right. "
    "8 squares = 1 byte, the first is the high bit. Lay bytes in rows of 3. Down each of the 3 "
    "columns, take the first 223: join them: 669 bytes. Drop the last 4. Text ends at the line END; "
    "later pictures are spare. , ; : ( ) / - = _ ' \" ! ? + * % # & < > [ ] { } @ ^ ~ | \\ ` $"
)


def main(font_path, out_path):
    glyphs = []
    advances = []
    for size in SIZES:
        font = ImageFont.truetype(font_path, size)
        advances.append(round(font.getlength("M") * 100))
        for ch in sorted(set(BIG if size == 130 else SMALL) - {" "}):
            box = font.getbbox(ch)
            canvas = Image.new("L", (size * 2, size * 2), 0)
            ImageDraw.Draw(canvas).text((size // 2, size // 2), ch, fill=255, font=font)
            ink = canvas.getbbox()
            if ink is None:
                continue
            crop = canvas.crop(ink)
            glyphs.append(
                struct.pack("<BBhhHH", size, ord(ch), ink[0] - size // 2, ink[1] - size // 2, *crop.size) + crop.tobytes()
            )
    raw = struct.pack("<H", len(glyphs)) + b"".join(glyphs) + struct.pack("<HH", *advances)
    open(out_path, "wb").write(lz4.block.compress(raw, store_size=True))
    print(len(glyphs), "glyphs", len(raw), "bytes raw")


main(sys.argv[1], sys.argv[2])
