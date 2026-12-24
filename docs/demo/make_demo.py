"""Build the demo video shown in the README.

Every command on screen is really run, in a scratch directory, and what is
shown is what it printed. Needs Python with Pillow, `ffmpeg`, a POSIX
`bash` with `diff` (set DEMO_BASH to choose one, for example Git Bash on
Windows), and a built `pellicula` binary.

    python docs/demo/make_demo.py target/release/pellicula docs/demo

writes demo.mp4 and demo.gif into the given directory.
"""

from __future__ import annotations

import os
import random
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

W, H, FPS = 1280, 720, 30
BG, PANEL, BAR = (11, 14, 20), (18, 22, 31), (27, 32, 44)
TEXT, DIM, ACCENT, GOOD, BAD = (226, 230, 238), (139, 148, 165), (255, 184, 76), (126, 211, 134), (255, 123, 114)

FONT_DIR = Path(os.environ.get("DEMO_FONT_DIR", "C:/Windows/Fonts"))
BASH = os.environ.get("DEMO_BASH", "bash")


def font(name: str, size: int) -> ImageFont.FreeTypeFont:
    try:
        return ImageFont.truetype(str(FONT_DIR / name), size)
    except OSError:
        return ImageFont.load_default(size)


MONO = font("CascadiaMono.ttf", 22)
TITLE = font("segoeuib.ttf", 84)
LEAD = font("segoeui.ttf", 34)
CAPTION = font("segoeuib.ttf", 30)
SMALL = font("segoeui.ttf", 24)

LINE_H, TERM_X, TERM_Y, TERM_ROWS = 32, 96, 138, 14


class Film:
    """Collects frames and pipes them to FFmpeg."""

    def __init__(self, path: Path) -> None:
        self.proc = subprocess.Popen(
            ["ffmpeg", "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}",
             "-r", str(FPS), "-i", "pipe:0", "-c:v", "libx264", "-preset", "slow", "-crf", "20",
             "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(path)],
            stdin=subprocess.PIPE)

    def add(self, image: Image.Image, frames: int = 1) -> None:
        data = image.tobytes()
        for _ in range(frames):
            self.proc.stdin.write(data)

    def close(self) -> None:
        self.proc.stdin.close()
        if self.proc.wait() != 0:
            raise SystemExit("ffmpeg failed while writing the demo")


def canvas(caption: str = "", step: str = "") -> tuple[Image.Image, ImageDraw.ImageDraw]:
    image = Image.new("RGB", (W, H), BG)
    draw = ImageDraw.Draw(image)
    if caption:
        if step:
            draw.rounded_rectangle((60, 646, 104, 690), 10, fill=ACCENT)
            draw.text((82, 668), step, font=CAPTION, fill=BG, anchor="mm")
        draw.text((124 if step else 60, 668), caption, font=CAPTION, fill=TEXT, anchor="lm")
    return image, draw


def terminal(lines: list[tuple[str, str]], caption: str, step: str) -> Image.Image:
    image, draw = canvas(caption, step)
    draw.rounded_rectangle((60, 56, W - 60, 620), 14, fill=PANEL)
    draw.rounded_rectangle((60, 56, W - 60, 104), 14, fill=BAR)
    draw.rectangle((60, 90, W - 60, 104), fill=BAR)
    for i, colour in enumerate(((255, 95, 86), (255, 189, 46), (39, 201, 63))):
        draw.ellipse((84 + i * 26, 72, 100 + i * 26, 88), fill=colour)
    draw.text((W // 2, 80), "pellicula", font=SMALL, fill=DIM, anchor="mm")
    for row, (kind, text) in enumerate(lines[-TERM_ROWS:]):
        y = TERM_Y + row * LINE_H
        if kind == "cmd":
            draw.text((TERM_X, y), "$", font=MONO, fill=GOOD)
            draw.text((TERM_X + 28, y), text, font=MONO, fill=TEXT)
        else:
            colour = BAD if text.startswith("error") else GOOD if kind == "good" else DIM
            draw.text((TERM_X, y), text, font=MONO, fill=colour)
    return image


class Session:
    """A terminal whose commands are typed out and really executed."""

    def __init__(self, film: Film, cwd: Path, binary: Path) -> None:
        self.film, self.cwd, self.lines = film, cwd, []
        self.env = dict(os.environ, PATH=f"{binary.parent}{os.pathsep}{os.environ['PATH']}")
        self.caption, self.step = "", ""

    def scene(self, step: str, caption: str) -> None:
        self.step, self.caption = step, caption
        self.film.add(terminal(self.lines, caption, step), FPS // 2)

    def run(self, shown: str, argv: list[str] | None = None, expect_failure: bool = False,
            good: bool = False, hold: float = 1.6) -> str:
        """Type `shown`, run it (or `argv` when the shown form needs a shell), print the output."""
        self.lines.append(("cmd", ""))
        for end in range(2, len(shown) + 2, 2):
            self.lines[-1] = ("cmd", shown[:end] + "\u2588")
            self.film.add(terminal(self.lines, self.caption, self.step))
        self.lines[-1] = ("cmd", shown)
        self.film.add(terminal(self.lines, self.caption, self.step), FPS // 3)
        done = subprocess.run(argv or [BASH, "-c", shown], cwd=self.cwd, env=self.env,
                              capture_output=True, text=True)
        if (done.returncode != 0) != expect_failure:
            raise SystemExit(f"{shown!r} exited with {done.returncode}:\n{done.stderr}")
        output = (done.stdout + done.stderr).strip()
        for line in output.splitlines():
            while len(line) > 84:
                self.lines.append(("good" if good else "out", line[:84]))
                line = "  " + line[84:]
            self.lines.append(("good" if good else "out", line))
        self.film.add(terminal(self.lines, self.caption, self.step), int(FPS * hold))
        return output


def title_card(film: Film) -> None:
    image, draw = canvas()
    draw.text((W // 2, 270), "Pellicula", font=TITLE, fill=TEXT, anchor="mm")
    draw.text((W // 2, 360), "Files in. Video out. Files back, byte for byte.", font=LEAD, fill=ACCENT, anchor="mm")
    draw.text((W // 2, 430), "Encrypted  \u00b7  survives re-encoding  \u00b7  written in Rust", font=SMALL, fill=DIM, anchor="mm")
    film.add(image, int(FPS * 2.8))


def data_frames(film: Film, video: Path) -> None:
    """Show real frames of the encoded video at their true pixel size."""
    crop_w, crop_h = 1160, 500
    raw = subprocess.run(
        ["ffmpeg", "-v", "error", "-i", str(video), "-vf", f"select='not(mod(n,9))',crop={crop_w}:{crop_h}:0:0",
         "-fps_mode", "passthrough", "-frames:v", "14", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"],
        capture_output=True, check=True).stdout
    size = crop_w * crop_h * 3
    for i in range(len(raw) // size):
        image, draw = canvas("This is the video: dark and bright cells, 1080p", "2")
        shot = Image.frombytes("RGB", (crop_w, crop_h), raw[i * size:(i + 1) * size])
        image.paste(shot, (60, 56))
        draw.rectangle((60, 56, 60 + crop_w, 56 + crop_h), outline=BAR, width=2)
        draw.text((60, 588), "Top rows: a self-correcting header.  Below: data and parity, 8-pixel cells shown at true size.",
                  font=SMALL, fill=DIM, anchor="lm")
        film.add(image, FPS // 4)


def end_card(film: Film) -> None:
    image, draw = canvas()
    draw.text((W // 2, 200), "Pellicula", font=TITLE, fill=TEXT, anchor="mm")
    points = ["age encryption: without the key there is nothing to read",
              "three layers of error correction rebuild lost frames",
              "a modified or truncated video fails and writes nothing"]
    for i, point in enumerate(points):
        draw.ellipse((330, 318 + i * 56, 342, 330 + i * 56), fill=ACCENT)
        draw.text((362, 324 + i * 56), point, font=SMALL, fill=TEXT, anchor="lm")
    draw.text((W // 2, 560), "github.com/nhxzjt/pellicula", font=LEAD, fill=ACCENT, anchor="mm")
    film.add(image, int(FPS * 3.5))


def sample_album(root: Path) -> None:
    rng = random.Random(2026)
    (root / "album" / "trip").mkdir(parents=True)
    (root / "album" / "notes.md").write_text("# Trip notes\n\n" + "- a line worth keeping\n" * 400, encoding="utf-8")
    for i in range(1, 4):
        (root / "album" / "trip" / f"photo-{i:02}.raw").write_bytes(rng.randbytes(90_000))


def main() -> None:
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    binary, out_dir = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    with tempfile.TemporaryDirectory(prefix="pellicula-demo-", ignore_cleanup_errors=True) as tmp:
        cwd = Path(tmp)
        sample_album(cwd)
        film = Film(out_dir / "demo.mp4")
        term = Session(film, cwd, binary)

        title_card(film)

        term.scene("1", "Make a key, then store a folder as a video")
        term.run("pellicula keygen my.key")
        term.run("pellicula encode album album.mp4 -R my.key.pub --preset safe", hold=2.6)

        data_frames(film, cwd / "album.mp4")

        term.lines.clear()
        term.scene("3", "A host re-encodes it. Some frames do not survive")
        term.run("ffmpeg -v error -i album.mp4 -c:v libx264 -b:v 900k hosted.mp4", hold=1.0)
        term.run("pellicula verify hosted.mp4", hold=3.6)

        term.lines.clear()
        term.scene("4", "Decode what came back: lost frames rebuilt, files identical")
        term.run("pellicula decode hosted.mp4 restored -i my.key", hold=1.6)
        term.run("diff -r album restored/album && echo identical", good=True, hold=2.6)

        term.lines.clear()
        term.scene("5", "Someone else's key opens nothing")
        term.run("pellicula keygen other.key", hold=0.8)
        term.run("pellicula decode hosted.mp4 stolen -i other.key", expect_failure=True, hold=1.6)
        term.run("ls stolen 2>&1 | head -1", hold=2.6)

        end_card(film)
        film.close()

    subprocess.run(
        ["ffmpeg", "-v", "error", "-y", "-i", str(out_dir / "demo.mp4"), "-vf",
         "fps=10,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=96:stats_mode=diff[p];"
         "[b][p]paletteuse=dither=none:diff_mode=rectangle", str(out_dir / "demo.gif")],
        check=True)
    for name in ("demo.mp4", "demo.gif"):
        print(name, (out_dir / name).stat().st_size, "bytes")


if __name__ == "__main__":
    main()
