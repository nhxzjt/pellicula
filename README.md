# Pellicula

[![CI](https://github.com/nhxzjt/pellicula/actions/workflows/ci.yml/badge.svg)](https://github.com/nhxzjt/pellicula/actions/workflows/ci.yml)

Store files as video that survives lossy re-encoding, and get them back
byte for byte. Encrypted, error-corrected, written in Rust.

**Website:** [pellicula.nhaajt.com](https://pellicula.nhaajt.com), where you can scratch
a frame and watch it repair itself.

![Demo: encode a folder, re-encode the video, decode it back](docs/demo/demo.gif)

Every command in the demo is really run by [the script that renders it](docs/demo/make_demo.py).

- **Private.** Contents, names and sizes are encrypted with the
  [age](https://age-encryption.org) format before anything is drawn.
- **Durable.** Three layers of error correction repair damaged frames and
  rebuild lost ones after a host re-encodes or rescales the video.
- **All or nothing.** A video that was modified, cut short or made for
  another key fails with an error and writes nothing.

## Install

One command installs Pellicula and everything it uses (FFmpeg, yt-dlp, Deno),
puts it on your PATH and tries it out. On Windows, in PowerShell:

    irm https://raw.githubusercontent.com/nhxzjt/pellicula/main/installer/install.ps1 | iex

On Linux (x86-64) and macOS (Apple silicon, needs [Homebrew](https://brew.sh)):

    curl -fsSL https://raw.githubusercontent.com/nhxzjt/pellicula/main/installer/install.sh | sh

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

    cargo install --locked --path crates/pellicula       # Rust 1.85 or newer
    cargo install --locked --path crates/pellicula-gui   # Rust 1.95 or newer

A build of your own needs `ffmpeg` 5.1 or newer (and `yt-dlp` with `deno`, for downloads) on
the PATH or, for the app, in its folder. The command line also takes
`--ffmpeg <path>`.

## Use

**The app.** Drop a file or folder on it, type a password, and press *Make
the video*. The other tabs get files back, check a video and download one
from YouTube. Every job shows its progress and can be cancelled; nothing
half-written is left behind.

![The app, making a video](docs/app.png)

**Step by step in a terminal.** Run `pellicula` with no arguments (or
double-click it) and it asks what to do, one question at a time.

Both speak English and Vietnamese, following the system language;
`PELLICULA_LANG=vi` or `en` chooses.

**The commands.**

    pellicula keygen my.key                             # also writes my.key.pub
    pellicula encode album album.mp4 -R my.key.pub      # file or directory in
    pellicula fetch https://youtu.be/... back.mp4       # download it again (needs yt-dlp)
    pellicula verify back.mp4                           # still decodable? no key needed
    pellicula list back.mp4 -i my.key                   # what is inside
    pellicula decode back.mp4 restored -i my.key        # into a new directory

With no key options, `encode`, `list` and `decode` ask for a passphrase;
`-P` (`--passphrase-file`) reads one from a file. There is no unencrypted
mode.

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
| `-M`, `--max-size` | `decode` | refuse to extract more megabytes |
| `-H`, `--height` | `fetch` | picture height to ask for |

**Pick settings for a host.** `pellicula calibrate make probe.mp4` writes a
short test video. Upload it, download it, and `pellicula calibrate read`
tells you the fastest settings that host leaves readable:

    --preset balanced        87 kB/s  ok (worst group missing 0 of 32)
    --cell 4 --hold 2       175 kB/s  FAILS (group 0 is lost: ...)
    use: pellicula encode ... --preset balanced --fps 30   (87 kB/s)

**Large inputs.** `-m 600` splits the video into
`album.001.mp4`, `album.002.mp4`, ...; give all of them, in order, to
`verify`, `list` and `decode`.

Run `verify` on what a host gives back before deleting an original; see
[checking a video host](docs/HOSTS.md).

## How it works

```
files -> archive -> LZ4 -> age encryption -> groups of frames -> 1080p video
```

Each frame carries a header, drawn at the top and again at the bottom, and a
grid of dark and bright cells.

1. Reed-Solomon parity inside every frame fixes scattered wrong bytes.
2. A checksum per frame turns anything worse into a known-missing frame.
3. Reed-Solomon parity across each group of frames rebuilds missing frames:
   by default any 32 of every 255.

The format is specified in [docs/FORMAT.md](docs/FORMAT.md); the choices
behind it come from [measurements](research/channel-sim/README.md).

## Capacity

A video channel carries roughly 0.3 bits of data per bit of video, so the
host's bitrate decides the speed.

| `--preset` | Data rate | Video bitrate needed | 1 GB takes |
|---|---|---|---|
| `safe` | about 29 kB/s | about 1.1 Mbit/s | about 10 hours |
| `balanced` | about 88 kB/s | about 2.7 Mbit/s | about 3 hours |
| `fast` (default) | about 350 kB/s | about 10.5 Mbit/s | about 50 minutes |
| `max` (60 frames per second) | about 700 kB/s | about 21 Mbit/s | about 25 minutes |

The needed bitrates come from local x264 re-encodes. Two real samples back
the default: a 1080p video of 4-pixel cells downloaded from YouTube was
served at 10.7 Mbit/s with every one of its 8.4 million cells still clearly
dark or bright, and a short video made by Pellicula with the `fast` preset
came back from YouTube at 11.5 Mbit/s and decoded with no damaged frame.
Long videos and `max` have not been tried on a real host.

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
| Memory | grows with the file (tens of GB for 100 MB) | constant |
| Check a download | no | `verify`, without a key |
| Choose settings for a host | trial and error | `calibrate` |
| Video decoder | runs with all your rights | confined on Linux and macOS |
| Download from a host | built in (pytube) | `fetch` (yt-dlp) |

## Security

- No home-made cryptography; the stored stream opens with any age
  implementation.
- Secrets come from key files, a passphrase file or the terminal, never from
  arguments or the environment.
- The stored length is padded, so the exact size of your data is hidden.
- Extraction refuses unsafe paths, never overwrites and never leaves the
  destination directory.
- FFmpeg is limited to local files, MP4/MOV and Matroska/WebM, and H.264,
  HEVC, VP8, VP9 and AV1. On Linux (Landlock) and macOS (`sandbox-exec`) it
  also runs confined: it can read the one video it is given, write the one
  file it is asked to create, and use no network. `--sandbox require`
  refuses to run without that.
- No `unsafe` code. Parsers are fuzzed and dependencies are checked for
  advisories on every push and daily.

The [threat model](docs/THREAT_MODEL.md) lists what is covered and the known
gaps: there is no sandbox on Windows, and the approximate size of what is
stored stays visible. Report problems as described in
[SECURITY.md](SECURITY.md).

## Limits

- A host can delete a video or change its encoder. Never keep the only copy
  of something on one, and check that its terms allow this use.
- Timestamps, permissions and links are not stored.
- The format is at version 1 and the program is before 1.0.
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
| `pellicula` | The jobs as a library, and the command-line program; runs FFmpeg |
| `pellicula-gui` | Desktop app (egui) |

End-to-end tests need `ffmpeg`. Fuzz targets are in `fuzz/` and run with
`cargo fuzz run <target>` on a nightly toolchain.

[`reference/decode.py`](reference/decode.py) is a second decoder, written
from the format document alone; CI checks that it recovers what the program
writes. CI also enforces test coverage, and mutation tests run weekly.

## Licence

[Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
