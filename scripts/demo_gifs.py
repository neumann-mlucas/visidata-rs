# /// script
# requires-python = ">=3.11"
# dependencies = ["pillow==12.0.0", "pyte==0.8.2"]
# ///
"""Record the README GIFs: type each demo into vdrs on a pty and draw its screens.

Usage: demo_gifs.py VDRS OUT_DIR [NAME...]

VDRS is an optimized vdrs binary. Each demo writes OUT_DIR/NAME.gif. The GIF
plays in real time: a frame lasts as long as its screen stayed on the pty. The
strip below the screen shows the keys as they are typed. The demos open
`docs/fixtures`.
"""

import fcntl
import os
import pty
import re
import select
import struct
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path

import pyte
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "docs/fixtures"

COLS, ROWS = 100, 20
BG, FG, STRIP, DIM, KEY = "#1a1b26", "#c0caf5", "#16161e", "#8b93b8", "#e0af68"
FONT_SIZE = 16
MONO = ("Hack Nerd Font Mono", "Hack", "DejaVu Sans Mono")

# Seconds: between typed characters, between keys, and after a step.
TYPE, PRESS, HOLD = 0.035, 0.3, 1.7
NEXT = 0.3  # after a step without a caption: the next one belongs to it
END = 3.0  # the last screen, before the GIF starts again

NAMED = {"<CR>": "\r", "<Esc>": "\x1b", "<C-f>": "\x06", "<Tab>": "\t", "<Down>": "\x1b[B"}
LABEL = {"<CR>": "Enter", "<Esc>": "Esc", "<C-f>": "Ctrl-f", "<Tab>": "Tab", "<Down>": "↓"}

# Per demo: the folder, the arguments, and steps of (what the step does, keys).
# Keys are split at spaces; a key that starts with `:` is an ex line, typed
# letter by letter, and takes the rest of the string. `<CR>` runs it.
DEMOS = {
    "quakes": (FIXTURES, ["quakes.csv"], [
        ("The 1,507 strong earthquakes of 2024", ""),
        ("", ":derive layer = case when depth<70 then 'shallow' "
             "when depth<300 then 'middle' else 'deep' end"),
        ("Name the depth layers with SQL", "<CR>"),
        ("The map draws while you type", ":map longitude latitude by=layer"),
        ("The quakes trace the tectonic plates", "<CR>"),
        ("Move the box over Japan and Taiwan", "l l k"),
        ("Open the quakes inside it", "<CR>"),
        ("Strongest first", "l l l ]"),
        ("", ":scale mag"),
        ("Color the magnitudes", "<CR>"),
        ("", ":databar depth"),
        ("Draw the depths as bars", "<CR>"),
    ]),
    "iris": (FIXTURES, ["iris.csv"], [
        ("150 irises of three species", ""),
        ("", ":set numeric_binning true"),
        ("", "<CR>"),
        ("Count petal lengths in ranges: two groups?", "l l F"),
        ("", "q"),
        ("Plot them by species, live", ":plot petal_length petal_width by=species"),
        ("One species stands apart, two touch", "<CR>"),
        ("Move the box to where they touch", "l k"),
        ("Open the flowers inside it", "<CR>"),
        ("Which species? Both", "l l l l F"),
        ("", "q q q"),
        ("", ":corr"),
        ("How do the measures move together?", "<CR>"),
        ("", ":set disp_float_fmt %.2f"),
        ("", "<CR>"),
        *[step for col in ("sepal_length", "sepal_width", "petal_length", "petal_width")
          for step in (("", f":scale {col}"), ("", "<CR>"))],
        ("Two decimals and a color scale: a heatmap", ""),
    ]),
    "curve": (FIXTURES, ["treasury.csv"], [
        ("US Treasury yields, 2023 and 2024", "@"),
        ("Compare two maturities, live", ':line Date "2 Yr","10 Yr"'),
        ("Short pays more than long: an inverted curve", "<CR>"),
        ("", "q"),
        ("Subtract them with SQL", ':derive spread = round("10 Yr" - "2 Yr", 2)'),
        ("", "<CR>"),
        ("", ":line Date spread"),
        ("The spread climbs back above zero", "<CR>"),
        ("", "q"),
        ("", ":select spread > 0"),
        ("Select the normal days", "<CR>"),
        ("", '"'),
        ("The first one: August 28, 2024", "["),
    ]),
}


def font(bold: bool) -> ImageFont.FreeTypeFont:
    for name in MONO:
        style = "Bold" if bold else "Regular"
        found = subprocess.run(["fc-match", "-f", "%{family}|%{file}", f"{name}:style={style}"],
                               capture_output=True, text=True, check=True).stdout
        family, path = found.split("|")
        if name in family:
            return ImageFont.truetype(path, FONT_SIZE)
    sys.exit(f"demo_gifs: install one of these fonts: {', '.join(MONO)}")


class Painter:
    def __init__(self):
        self.fonts = {bold: font(bold) for bold in (False, True)}
        self.missing = {}  # fonts for the characters that `fonts` lack
        self.cw = round(self.fonts[False].getlength("M"))
        ascent, descent = self.fonts[False].getmetrics()
        self.lh = ascent + descent
        self.pad = 12

    def font_for(self, char: str, bold: bool) -> ImageFont.FreeTypeFont:
        """The font for `char`: ✓ and ✗ are not in every monospace font."""
        if char.isascii():
            return self.fonts[bold]
        if char not in self.missing:
            path = subprocess.run(
                ["fc-match", "-f", "%{file}", f"{MONO[0]}:spacing=mono:charset={ord(char):x}"],
                capture_output=True, text=True, check=True).stdout
            self.missing[char] = ImageFont.truetype(path, FONT_SIZE)
        return self.missing[char]

    def paint(self, rows: list[tuple], keys: str, caption: str) -> Image.Image:
        cw, lh, pad = self.cw, self.lh, self.pad
        strip = lh + 20
        size = (COLS * cw + 2 * pad, ROWS * lh + 2 * pad + strip)
        img = Image.new("RGB", size, BG)
        draw = ImageDraw.Draw(img)
        texts = []  # drawn last: a glyph can be wider than its cell
        for y in range(ROWS):
            for x in range(COLS):
                c = rows[y][x]
                fg, bg = color(c.fg, FG), color(c.bg, BG)
                if c.reverse:
                    fg, bg = bg, fg
                at = (pad + x * cw, pad + y * lh)
                if bg != BG:
                    draw.rectangle((*at, at[0] + cw - 1, at[1] + lh - 1), fill=bg)
                if c.data.strip():
                    texts.append((at, c.data, fg, self.font_for(c.data, c.bold)))
        for at, char, fg, face in texts:
            draw.text(at, char, font=face, fill=fg)
        top = size[1] - strip
        draw.rectangle((0, top, *size), fill=STRIP)
        draw.text((pad, top + 10), caption, font=self.fonts[False], fill=DIM)
        width = self.fonts[True].getlength(keys)
        draw.text((size[0] - pad - width, top + 10), keys, font=self.fonts[True], fill=KEY)
        return img


def color(name: str, default: str) -> str:
    if name == "default":
        return default
    if re.fullmatch(r"[0-9a-f]{6}", name):
        return f"#{name}"
    sys.exit(f"demo_gifs: the screen has a color that is not RGB: {name}")


class Recorder:
    """vdrs on a pty, and a frame per screen that it showed."""

    def __init__(self, exe: str, args: list[str], cwd: Path, home: str):
        self.screen = pyte.Screen(COLS, ROWS)
        self.stream = pyte.ByteStream(self.screen)
        self.keys = self.caption = ""
        self.frames: list[tuple[float, tuple]] = []  # (time, what `paint` takes)
        self.fd, child = pty.openpty()
        fcntl.ioctl(child, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
        env = {"PATH": os.environ["PATH"], "HOME": home, "TERM": "xterm-256color",
               "COLORTERM": "truecolor", "LANG": "C.UTF-8",
               "XDG_CONFIG_HOME": f"{home}/config", "XDG_STATE_HOME": f"{home}/state",
               "SSH_TTY": "/dev/null"}  # OSC 52, never the desktop clipboard
        self.vdrs = subprocess.Popen([exe, "-N", *args], stdin=child, stdout=child,
                                     stderr=child, cwd=cwd, env=env, start_new_session=True)
        os.close(child)

    def watch(self, secs: float) -> None:
        """Record what the screen shows in the next `secs`."""
        end = time.monotonic() + secs
        while (left := end - time.monotonic()) > 0:
            if select.select([self.fd], [], [], min(left, 0.04))[0]:
                data = os.read(self.fd, 65536)
                # pyte prints private CSI sequences that it does not know
                self.stream.feed(re.sub(rb"\x1b\[[<>=][0-9;]*[a-zA-Z]", b"", data))
                continue
            self.shoot()
        self.shoot()

    def shoot(self) -> None:
        rows = [tuple(self.screen.buffer[y][x] for x in range(COLS)) for y in range(ROWS)]
        now = (rows, self.keys, self.caption)
        drawn = any(line.strip() for line in self.screen.display)
        if drawn and (not self.frames or now != self.frames[-1][1]):
            self.frames.append((time.monotonic(), now))

    def send(self, keys: str, wait: float) -> None:
        os.write(self.fd, keys.encode())
        self.watch(wait)

    def step(self, caption: str, keys: str) -> None:
        hold = HOLD if caption else NEXT
        if caption:
            self.caption = caption
            self.keys = ""
        while not self.loaded():
            self.watch(0.1)
        if keys.startswith(":"):
            for c in keys:
                self.send(c, TYPE)
            self.watch(hold)
            return
        for k in keys.split():
            self.keys = f"{self.keys} {LABEL.get(k, k)}".strip()
            self.send(NAMED.get(k, k), PRESS)
        self.watch(hold)

    def loaded(self) -> bool:
        return bool(re.search(r"row \d+/\d*[1-9]", self.screen.display[0]))

    def close(self) -> list[tuple[float, tuple]]:
        self.vdrs.kill()
        self.vdrs.wait()
        os.close(self.fd)
        return self.frames


def save(frames: list[tuple[float, tuple]], painter: Painter, out: Path) -> None:
    times = [t for t, _ in frames]
    lasts = [max(20, round((b - a) * 1000)) for a, b in zip(times, times[1:])]
    lasts.append(round(END * 1000))
    drawn = [painter.paint(*what) for _, what in frames]
    # one palette for all: each frame then stores only what changed
    sample = Image.new("RGB", (drawn[0].width, drawn[0].height * 8))
    for i in range(8):
        sample.paste(drawn[i * (len(drawn) - 1) // 7], (0, i * drawn[0].height))
    # The main colors of every frame stay exact: the sample can miss a plot's colors.
    most: dict[tuple[int, int, int], int] = {}
    for f in drawn:
        for n, color in f.getcolors(f.width * f.height):
            most[color] = max(n, most.get(color, 0))
    exact = [v for color in sorted(most, key=most.get, reverse=True)[:128] for v in color]
    blends = sample.quantize(128, method=Image.Quantize.MAXCOVERAGE).getpalette()
    palette = Image.new("P", (1, 1))
    palette.putpalette(exact + blends)
    images = [f.quantize(palette=palette, dither=Image.Dither.NONE) for f in drawn]
    images[0].save(out, save_all=True, append_images=images[1:], duration=lasts, loop=0,
                   optimize=False, disposal=1)
    print(f"{out}: {len(images)} frames, {sum(lasts) / 1000:.0f} s, {out.stat().st_size // 1024} KiB")


def main() -> None:
    exe, out, *names = sys.argv[1:]
    Path(out).mkdir(parents=True, exist_ok=True)
    painter = Painter()
    for name in names or DEMOS:
        cwd, args, steps = DEMOS[name]
        with tempfile.TemporaryDirectory() as home:
            # a demo may save a file, so it works on copies
            work = Path(home) / "work"
            work.mkdir()
            for a in args:
                (work / a).symlink_to(cwd / a)
            rec = Recorder(os.path.abspath(exe), args, work, home)
            for caption, keys in steps:
                rec.step(caption, keys)
            save(rec.close(), painter, Path(out) / f"{name}.gif")


main()
