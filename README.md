# Pellicula

[![CI](https://github.com/nhxzjt/pellicula/actions/workflows/ci.yml/badge.svg)](https://github.com/nhxzjt/pellicula/actions/workflows/ci.yml)

Keep files so that they outlive the places they lie in, and get them back byte
for byte. Encrypted, self-repairing, written in Rust. Two ways:

- **Many places.** Cut files over USB drives, disks and cloud folders. You say how
  many of them must be enough. Lose the others, and nothing is lost.
- **A video.** Turn files into a video that survives being compressed again by a
  host, and read them back out of it.

**Website:** [pellicula.nhaajt.com](https://pellicula.nhaajt.com), where you can scratch
a frame and watch it repair itself.

![Demo: encode a folder, re-encode the video, decode it back](docs/demo/demo.gif)

Every command in the demo is really run by [the script that renders it](docs/demo/make_demo.py).

- **Private.** Contents, names and sizes are encrypted with the
  [age](https://age-encryption.org) format before anything is drawn or cut.
  Fewer places than you chose show nothing at all.
- **It can be looked after without the password.** `pellicula check` reads every
  byte in every place and says what is damaged; `pellicula mend` writes a lost
  part again, the same byte for byte. When a password or key locks the files,
  neither can read them, so both can run on a computer you do not trust with them.
- **It explains itself.** Every part begins with a page that opens in any text
  editor and says what it is, how many are needed and how the format works, for a
  day when this program is gone. [A second reader](reference/gather.py) in Python,
  which shares no code with the program, gives the same files.
- **A video takes a beating.** Three layers of error correction repair damaged
  frames and rebuild lost ones after a host re-encodes or rescales it.
- **Never a wrong file.** A video that was modified or made for another key
  fails with an error and writes nothing. So does one that was cut short; in
  format 2 the files that are whole still come back, and the others are named.
  Pellicula does not prove who made a video: with a public-key recipient,
  everybody who knows the public key can make a new video that opens.

## Install

One command installs Pellicula and everything it uses (FFmpeg, yt-dlp, Deno),
puts it on your PATH and tries it out. On Windows, in PowerShell:

    irm https://github.com/nhxzjt/pellicula/releases/latest/download/install.ps1 | iex

On Linux (x86-64) and macOS (Apple silicon, needs [Homebrew](https://brew.sh)):

    curl -fsSL https://github.com/nhxzjt/pellicula/releases/latest/download/install.sh | sh

Then type `pellicula`. Run the same command again to update, and
`pellicula doctor` to see whether every part works.

**What it does.** Programs you already have are left alone. The rest comes
from the projects themselves and is compared with the checksums they publish:

| | Windows | Linux | macOS |
|---|---|---|---|
| Programs go to | `%LOCALAPPDATA%\Programs\Pellicula` | `~/.local/bin` | `~/.local/bin` |
| FFmpeg | gyan.dev | apt, else BtbN's build | Homebrew |
| yt-dlp, Deno | their GitHub releases | their GitHub releases | Homebrew |
| Administrator | no | only for apt | no |
| Uninstall | Settings, Apps | delete the files | delete the files |

**By hand.** [Releases](https://github.com/nhxzjt/pellicula/releases) have the
Windows installer (`...-windows-setup.exe`), which does the same with a few
clicks, and archives with the two programs: `pellicula`, for the terminal, and
`pellicula-gui`, the desktop app. They are not signed, so Windows asks before
running them. Or build them:

    cargo install --locked --path crates/pellicula       # Rust 1.87 or newer
    cargo install --locked --path crates/pellicula-gui   # Rust 1.95 or newer

A build of your own needs `ffmpeg` 5.1 or newer (and `yt-dlp` with `deno`, for downloads) on
the PATH or, for the app, in its folder. The command line also takes
`--ffmpeg <path>`.

## Many places

    pellicula scatter album E: F: G: -n 2        # any two of the three bring it back
    pellicula check E: F: G:                     # reads every byte; no password needed
    pellicula gather E: G: restored              # F: is gone; into a new directory
    pellicula mend E: G: H:                      # H: is a new drive: it gets the lost part

A place is any folder: a USB drive, another disk, a network share, or a folder that
a cloud program copies away. With `-n 2` of three, each holds half of the size, so
the three together need 1.5 times the space, where three copies need 3 times. Up to
32 places.

| | What is needed to open it |
|---|---|
| `scatter ...` | enough places and the password |
| `scatter ... -R my.key.pub` | enough places and the key file |
| `scatter ... -k` | enough places, nothing else: the key is cut into them too |

With `-k` there is no password that can be forgotten; whoever holds enough of the
places can open it, and fewer show nothing. That is a mathematical property
(Shamir's scheme), not a matter of computing power.

`gather --only album/photo.jpg` takes out one file and reads little more than that.
If more is damaged than can be repaired, the files beside the damage still come back
and the others are named. Two places on one drive are pointed out, because they fail
together.

Measured on a desktop with one NVMe disk: 1 GB that cannot be compressed, five places,
three needed. Cutting took 4.2 s, checking every byte 0.4 s, bringing back 3.6 s with two
places gone, and mending those two 1.9 s ([all numbers](docs/PROOFS.md)). USB drives and
networks are slower than that and decide the time.

A part is an ordinary file. It can be put into a video with `encode` like any other, so a
video host can be one of the places. [The format](docs/FORMAT-SHARES.md) is written down.

[Horcrux](https://github.com/jesseduffield/horcrux) had the idea of cutting a file so that
some of the parts are enough and no password is needed, and is a smaller program. Pellicula
adds folders, passwords and keys as a choice, checking and mending without being able to
read, repair of damage inside the parts, and taking out single files.

## Use

**The app.** Drop a file or folder on it, type a password, and press *Make
the video*. The other words at the top get files back (all of them, or the
ones you tick), check a video, download one from YouTube, and make and keep
keys. *Many places* cuts files over folders, brings them back, checks and mends them,
and shows each place as a bar. The large frame shows what is being written or read right now, and the
strip of film below shows the whole video: light is read, yellow with a notch
was damaged and rebuilt, cut through is lost. Point at the strip, or use the
arrow keys, to see the time and the files that lie there. Every job can be
stopped; nothing half-written is left behind.

![The app, making a video](docs/app.png)

![The app after a check: one place is damaged, one is gone, nothing is lost](docs/places.png)

**Step by step in a terminal.** Run `pellicula` with no arguments (or
double-click it) and it asks what to do, one question at a time.

Both speak English and Vietnamese, following the system language;
`PELLICULA_LANG=vi` or `en` chooses.

**The commands for videos.** Those for many places are above.

    pellicula keygen my.key                             # also writes my.key.pub; -p locks the key file with a passphrase; --classic for a short key; --qr also writes my.key.svg, a QR code of the public key
    pellicula encode album album.mp4 -R my.key.pub      # file or directory in
    pellicula fetch https://youtu.be/... back.mp4       # download it again (needs yt-dlp)
    pellicula verify back.mp4                           # still decodable? no key needed
    pellicula list back.mp4 -i my.key                   # what is inside
    pellicula decode back.mp4 restored -i my.key        # into a new directory

With `encode --format 2` (new, not yet the default) `list` and
`decode back.mp4 one --only album/photo.jpg` read only the part of the video
that holds the table or that file, which matters for long videos. A format 2
video begins with about half a minute that a person can read on screen: what the
video is, how to get the files back, and a plain-text description of the format
drawn as pictures, so that it can be read without the program (`--no-leader`
leaves it out).

With no key options, `encode`, `list` and `decode` ask for a passphrase;
`-P` (`--passphrase-file`) reads one from a file. There is no unencrypted
mode.

**Keys are post-quantum by default.** `keygen` makes a hybrid age key
(ML-KEM-768 together with X25519, `age1pq1...`). A video collected today by
anyone who can download it stays closed if a quantum computer is built later,
and also if ML-KEM turns out to be weak, because the hybrid is only as weak as
the stronger of the two. The public key is about 1,950 characters, so give it
as a file (`-R my.key.pub`) or paste it from the clipboard, not by typing.
`keygen --qr` also writes it as a QR code picture (137 x 137 modules, in
capitals). Tested: the ZXing decoder read it down to about 2.6 pixels per
module after blur, rotation, noise and JPEG, and a Rust decoder reads it back
in the test suite; OpenCV's detector failed at every size, and no phone was
tried.
Keys and videos made by version 0.6 (`age1...`, 62 characters) still open, and
`keygen --classic` still makes one when a tool cannot take the long key. One
video cannot be locked to both kinds of key at once: age refuses, so that a
classic key cannot be used to bypass the quantum protection. The `age`
program (1.3 or later) opens the key files and the encrypted stream. The
ML-KEM library under age has not been independently audited; the passphrase
mode (scrypt, a symmetric method) is not affected by quantum computers beyond
a halving of its strength, and stays a good choice for a strong passphrase.

`pellicula -i` opens the desktop app, when it is beside `pellicula` as in
the release archives.

`pellicula -h` lists the commands, and `pellicula encode -h` the options of
one with examples. The everyday options have a short form:

| Option | Command | Meaning |
|---|---|---|
| `-s`, `--preset` | `encode` | `safe`, `balanced`, `fast` or `max` |
| `-m`, `--volume-minutes` | `encode` | split into parts this long |
| `-f`, `--force` | `encode` | replace the output |
| `-r`, `--recipient` | `encode` | public key that may decrypt |
| `-R`, `--recipients-file` | `encode` | file of public keys |
| `-i`, `--identity` | `list`, `decode` | key file |
| `-p`, `--passphrase` | `encode`, `list`, `decode` | ask for a passphrase (default) |
| `-P`, `--passphrase-file` | `encode`, `list`, `decode` | read it from a file |
| `-M`, `--max-size` | `decode` | refuse to extract more megabytes (the default is the free space of the folder) |
| `-H`, `--height` | `fetch` | picture height to ask for |

**Pick settings for a host.** `pellicula calibrate make probe.mp4` writes a
short test video. Upload it, download it, and `pellicula calibrate read`
tells you the fastest settings that host leaves readable:

    --preset balanced        87 kB/s  ok (worst group missing 0 of 32)
    --cell 4 --hold 2       175 kB/s  FAILS (group 0 is lost: ...)
    use: pellicula encode ... --preset balanced --fps 30   (87 kB/s)

**Large inputs.** `-m 600` splits the video into
`album.001.mp4`, `album.002.mp4`, ...; give all of them, in any order, to
`verify`, `list` and `decode`. With `--format 2`, a volume that is lost costs only
the files that lie in it: the others come back and the lost ones are named.

Run `verify` on what a host gives back before deleting an original; see
[checking a video host](docs/HOSTS.md).

## Before you upload

Putting data in videos on a public host may go against that host's terms of
service, and `pellicula fetch` automates downloading them with yt-dlp. Whether
to use either, and where, is your decision and your responsibility. Read the
host's terms first.

One copy on one host is not a backup. A host can re-encode a video again,
hide it or delete it at any time, for any reason. Keep the originals, and run
`pellicula verify` on what a host gives back before you trust it.

## How it works

```
files -> archive -> LZ4 -> age encryption -> groups of frames -> 1080p video
                                         \-> K blocks + parity -> N places
```

In a video, each frame carries a header, drawn at the top and again at the bottom, and a
grid of dark and bright cells.

1. Reed-Solomon parity inside every frame fixes scattered wrong bytes.
2. A checksum per frame turns anything worse into a known-missing frame.
3. Reed-Solomon parity across each group of frames rebuilds missing frames:
   by default any 32 of every 255.

The formats are specified in [docs/FORMAT.md](docs/FORMAT.md),
[docs/FORMAT-2.md](docs/FORMAT-2.md) and [docs/FORMAT-SHARES.md](docs/FORMAT-SHARES.md); the choices
behind the video come from [measurements](research/channel-sim/README.md).

## Capacity

A video channel carries roughly 0.3 bits of data per bit of video, so the
host's bitrate decides the speed.

| `--preset` | Data rate | H.264 1080p needs | H.264 720p needs | 1 GB takes |
|---|---|---|---|---|
| `safe` | about 29 kB/s | about 1.2 Mbit/s | about 2.7 Mbit/s | about 10 hours |
| `balanced` | about 88 kB/s | about 2.7 Mbit/s | about 6.5 Mbit/s | about 3 hours |
| `fast` (default) | about 350 kB/s | about 11 Mbit/s | about 21 Mbit/s | about 50 minutes |
| `max` (60 frames per second) | about 700 kB/s | about 24 Mbit/s | not even at 30 Mbit/s | about 25 minutes |

The bitrates are the lowest that decoded cleanly after a re-encode with x264
(two-pass), measured on ten-second samples with FFmpeg 9.0.1 on 2026-12-13;
the cliff is abrupt, and it depends on the picture size, so a host that
serves a small copy of your video can break a `fast` upload that its large
copy keeps. [docs/HOSTS.md](docs/HOSTS.md) has the whole table: VP9, HEVC and
AV1, a second re-encode in a row, and the settings behind each number. VP9
and AV1 could not be pushed to a limit at 1080p (the lowest quality the
encoders accept still decoded), so there the table says "no limit found in
the tested range"; AV1 results differ between encoders by a factor of two or
more, so `fetch` asks for anything but AV1 first.

Two real samples agree with the default: a 1080p video of 4-pixel cells
downloaded from YouTube was served at 10.7 Mbit/s with every one of its 8.4
million cells still clearly dark or bright, and a short video made by
Pellicula with the `fast` preset came back from YouTube at 11.5 Mbit/s and
decoded with no damaged frame. Long videos and `max` have not been tried on
a real host.

Frames are drawn and read on all processor cores. On a 32-thread desktop
the default preset encodes about 1.4 MB and verifies about 4.5 MB of data
per second.

## Compared with Infinite Storage Glitch

Pellicula started as a study of
[KKarmugil/Infinite_Storage_Glitch](https://github.com/KKarmugil/Infinite_Storage_Glitch),
a Python version of DvorakDwarf's idea.

| | Infinite Storage Glitch (Python) | Pellicula |
|---|---|---|
| Data rate | 389 kB/s | 350 kB/s by default, 700 kB/s with `max` |
| Damaged or lost frames | file silently corrupt | repaired, or a clear error |
| Output equals input | trailing zero bytes added | byte for byte |
| Encryption | none | age, always on |
| What is stored | one file found in the folder | any file or directory, with names |
| Memory | grows with the file (tens of GB for 100 MB) | constant (a passphrase takes about 1 GB for a moment, on purpose) |
| Check a download | no | `verify`, without a key |
| Choose settings for a host | trial and error | `calibrate` |
| Video decoder | runs with all your rights | confined on Windows, Linux and macOS |
| Download from a host | built in (pytube) | `fetch` (yt-dlp) |

## Security

- No home-made cryptography; the stored stream opens with any age
  implementation.
- Secrets come from key files, a passphrase file or the terminal, never from
  arguments or the environment.
- The length stored in a video is padded, so the exact size of your data is hidden. Parts
  over several places are not padded.
- Extraction refuses unsafe paths, never overwrites and never leaves the
  destination directory.
- FFmpeg is limited to local files, MP4/MOV, Matroska/WebM and MPEG-TS, and H.264,
  HEVC, VP8, VP9 and AV1. On Windows (AppContainer), Linux (Landlock) and
  macOS (`sandbox-exec`) it also runs confined: it can read the one video it
  is given, write the one file it is asked to create, and use no network.
  `--sandbox require` refuses to run without that.
- No `unsafe` code outside `pellicula-winbox`, the small crate that starts a
  confined program on Windows. Parsers are fuzzed and dependencies are checked
  for advisories on every push and daily.

The [threat model](docs/THREAT_MODEL.md) lists what is covered and the known
gaps, among them that the confinement of the downloader is tested less than
that of FFmpeg, and that the approximate size of what is stored stays visible.
Report problems as described in
[SECURITY.md](SECURITY.md).

## Limits

- A host can delete a video or change its encoder. Never keep the only copy
  of something on one, and check that its terms allow this use.
- Links are not stored, and of the permissions only the executable bit (format 2 and
  many places). Times of files are kept in format 2 and in
  many places, not in format 1.
- Videos are written in format 1 unless you ask for format 2; version 0.6.1 and
  older cannot read format 2. From 1.0 on, every later version reads what an earlier
  one wrote.
- Parts over several places protect against loss, not against yourself: files that are
  changed or deleted later have to be cut again.
- The builds are not signed: Windows SmartScreen and macOS Gatekeeper warn
  before the first run. On macOS the app is a plain program, not an `.app`.

## Development

    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    cargo deny check

| Crate | Purpose |
|---|---|
| `pellicula-fec` | Reed-Solomon error and erasure correction over GF(2^8) |
| `pellicula-format` | Frame header, frame body and group protection, as bytes |
| `pellicula-codec` | Bytes to luma frames and back |
| `pellicula-archive` | Files and directories, safe to extract |
| `pellicula-winbox` | Starts a program confined on Windows |
| `pellicula` | The jobs as a library, and the command-line program; runs FFmpeg |
| `pellicula-gui` | Desktop app (egui) |

End-to-end tests need `ffmpeg`. Fuzz targets are in `fuzz/` and run with
`cargo fuzz run <target>` on a nightly toolchain.

[`reference/decode.py`](reference/decode.py) is a second decoder for videos, written
from the format document alone; CI checks that it recovers what the program
writes. CI also enforces test coverage, and mutation tests run weekly.

## Licence

[Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
