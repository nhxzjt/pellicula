from PIL import Image, ImageDraw, ImageFont
LINES = [
 ("PELLICULA", 130),
 ("Encrypted files are stored in this film.", 64),
 ("It is data, not a film to watch.", 64),
 ("Format 2. Do not edit or re-compress it.", 64),
 ("", 18),
 ("To get the files back you need", 64),
 ("Pellicula 0.7 or newer and your key:", 64),
 ("  pellicula decode FILE.mp4 FOLDER", 64),
 ("", 18),
 ("pellicula.nhaajt.com", 64),
 ("github.com/nhxzjt/pellicula", 64),
 ("", 18),
 ("Next: a plain-text copy of the format.", 64),
]
def card(path, font="consolab.ttf"):
    im = Image.new("L", (1920, 1080), 235)
    d = ImageDraw.Draw(im)
    y = 60
    for text, size in LINES:
        f = ImageFont.truetype("C:/Windows/Fonts/" + font, size)
        d.text((110, y), text, fill=16, font=f)
        y += int(size * 1.32)
    im.save(path)
    return im
if __name__ == "__main__":
    card("card.png")
