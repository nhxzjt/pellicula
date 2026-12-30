# Changelog

## 1.0.0

Files can now lie in several places at once, so that some of them may be lost. Everything
made by earlier versions still opens, and videos are written as before.

**Many places**

- `pellicula scatter album E: F: G: -n 2` locks files and cuts them over folders: USB
  drives, disks, another computer, a folder that a cloud program copies away. Here any two
  of the three bring everything back, byte for byte. Each holds half of the size, not all.
- `gather` brings the files back, all or only the ones you name, from any places that are
  enough. Damage in different spots of every share is repaired on the way.
- `check` reads every byte and says which place is damaged, which is missing and how many
  more may be lost. It needs no password, so it can run anywhere.
- `mend` writes damaged and lost shares again, the same byte for byte, also without the
  password.
- `scatter -k` uses no password at all: the key is cut into the shares too, and the places
  together are the key. Fewer than you chose show nothing.
- Every share begins with a page that opens in a text editor and says what the file is, how
  many are needed and how the format works, for a day when this program is gone.
- The app has a page for it, *Many places*, with a bar for each place: light is whole,
  yellow is damaged, crossed out is missing. The guided mode has three new choices.
- The format is in docs/FORMAT-SHARES.md. A second reader in Python, written without the
  program's code, brings the same files back.

**Promise of 1.0**

- Videos of format 1 and 2, shares of version 1 and keys will be read by every later version.

## 0.7.2

Videos, keys and commands stay as they are; these faults are gone:

- The guided mode (`pellicula` without a command) could replace the parts of an earlier
  split video, `name.001.mp4` and so on, without asking. It now asks for another name, and
  both it and the desktop app suggest a name of which no part is there.
- Taking files out of a damaged video in the guided mode names every file that could not
  be saved, as the command and the desktop app already did, instead of only saying "Done".
  It also stops before the disk is full.
- Ctrl+C, or closing the terminal, stops a job cleanly: the half-made video, the folder
  with files already unlocked and the folder of a download are removed. Before, they stayed
  on the disk. A second Ctrl+C ends the program at once.

## 0.7.1

Every library Pellicula is built from is at its newest compatible version. Nothing else
changed: videos, keys and commands work as in 0.7.0.

## 0.7.0

Everything written by 0.6 still opens. Videos are written in format 1 as before; format 2
is new and has to be asked for, because 0.6.1 and older cannot read it.

**Your files are better protected**

- Windows: FFmpeg runs in an AppContainer. It can read the one video it is given and write
  the one file it is asked to create; it cannot read your other files, use the network or
  start another program. Linux and macOS had this already. FFmpeg from Chocolatey or Scoop
  works too, although both put a launcher in front of the real program.
- yt-dlp, and the Deno it starts, run confined on all three systems. They may use the
  network, write only into a folder made for the download, and read the system, not your
  files.
- `keygen` makes a post-quantum hybrid key (ML-KEM-768 with X25519). Old keys and videos
  open as before, and `keygen --classic` makes the short key that older programs read. A
  video is locked to hybrid keys or to classic keys, not to a mix of both.
- `keygen` writes the key and its public file together or not at all, readable only by you
  also while they are being written. `keygen -p` locks the key file with a passphrase, and
  `keygen --qr` writes the public key as a QR code picture too.

**Format 2** (`encode --format 2`)

- `list` and `decode --only PATH` read only the part of the video they need, also after a
  host has re-encoded it. Listing a 200 MB file took 4 seconds instead of 104 on one PC.
- Damage costs only what it hits: every file that is whole comes back, each damaged one is
  named with the time of the loss and not written, and the exit status is 1. That also holds
  for a video whose end is missing and for a set with a lost volume (`--volume-minutes`).
- `verify --map` shows where in the video frames are lost and which files that touches.
- The video begins with about half a minute for people: what it is, how to get the files
  back, and a plain-text description of the format drawn as pictures. `--no-leader` leaves
  it out.
- It costs space and time: 1 MB became a video of 9.5 MB instead of 5.2 MB, 200 MB one of
  1,012 MB instead of 977 MB, and decoding all of it took 1.8 times as long.
  `docs/PROOFS.md` has the numbers and the cases where format 1 survives more.

**Downloading and reading**

- Videos in an MPEG transport stream are read. Some hosts, YouTube among them, may send one
  in a file named `.mp4`, and Pellicula refused it with a sentence about the codec. `fetch`
  asks for the plain file first and packs a stream as MP4 without touching the picture.
- `fetch` takes the address of a plain video file too, and prefers any stream to AV1.
- A container that Pellicula does not read is named as the reason.

**A new app window**

- It shows the real frame that is being written or read, and the whole video as a strip of
  film: what was read, what was damaged and rebuilt, and what is lost. Pointing at the strip
  or moving with the arrow keys tells the time in the video and the files that lie there.
- *Get files back* shows the list of files and gives back all or only the ticked ones. For a
  video of format 2 it reads only the part it needs. A result that is not everything says so
  and names the damaged files.
- *Make a video* says before it starts how long the video will be at most and about how
  large, and can write format 2 (*Single files can be taken out later*).
- *Keys* makes keys, copies the public half and shows it as a QR code.
- A download can be stopped, and appears under its name only after it was checked.
- Everything works from the keyboard and has a name for screen readers. A name in another
  script, Japanese for example, is drawn with a font of the system.
- If FFmpeg or yt-dlp is missing, the window says which task cannot work and shows the
  command that installs it.

**Less that can go wrong**

- `decode` stops at the free space of the output folder unless `--max-size` says otherwise,
  and refuses archives with more than 500,000 entries and names that Windows cannot open.
- A full disk is called a full disk, by `encode` and by `decode`.
- If one of several volumes cannot be put in place, none is, and files that were there come
  back.
- A passphrase file written by Notepad or PowerShell (byte order mark, Windows line ending)
  means the passphrase you typed. Videos locked under the old reading still open.
- The installer commands take the installer from the release, not from the main branch, and
  the release lists it in SHA256SUMS.
- Linux: where the system has no fitting FFmpeg, the installer takes one fixed build whose
  checksum it knows. Before, it asked for "the latest", which is missing for a while each day.
- Stopping a job removes the half-made video also when FFmpeg is slow to let go of it.
- `docs/HOSTS.md` has a survival matrix: every preset through H.264, VP9, AV1 and HEVC at
  1080p and 720p, and once more after a second re-encode. `fast` needs about 21 Mbit/s at
  720p, not 11 as at 1080p.
- `docs/PROOFS.md` says how format 2, hostile files, kills and full disks were tested, and
  what was not.
- Building needs Rust 1.87 (before: 1.85).

## 0.6.1

- Videos in AV1 can be read. Pellicula allowed FFmpeg only the codec name
  `av1`, while the decoder FFmpeg uses for it is called `libdav1d`, so every
  AV1 video was refused with "Error while opening decoder", whatever its
  quality. If an earlier version refused your video, try it again.
- When FFmpeg refuses a codec, the message names the cause, and `doctor` says
  whether this FFmpeg can read AV1.
- A test re-encodes a video as H.264, HEVC, VP9 and AV1 and reads each back.

## 0.6.0

- One command installs everything: Pellicula, FFmpeg, yt-dlp and Deno, which
  yt-dlp needs for YouTube. `install.ps1` for Windows, `install.sh` for Linux
  and macOS. Downloads are compared with published checksums.
- The Windows installer downloads the missing programs itself instead of
  offering winget, which not every computer has.
- `pellicula doctor` checks every part and stores and recovers a small file.
- When FFmpeg fails, its own message is shown instead of "no pellicula data
  found". FFmpeg 5.1 or newer is needed, and `doctor` says so.
- The Windows programs start without the Visual C++ redistributable, and the
  Linux ones on older systems (glibc 2.35).

## 0.5.0

- Windows installer: puts `pellicula` on the PATH and the app in the Start
  menu, without administrator rights, and offers to install FFmpeg and
  yt-dlp. `install.sh` does the same on Linux and macOS.
- `pellicula -i` (`--interface`) opens the desktop app.
- A logo, a snail with a film reel for a shell, when `pellicula` starts
  asking and above `pellicula -h`.
- Short options for everyday use: `-s` preset, `-m` volume minutes, `-f`
  force, `-p` passphrase, `-P` passphrase file, `-M` size limit, `-H`
  height. The long names still work.
- `-h` groups key and advanced options, wraps to the terminal and ends with
  examples for each command.

## 0.4.0

- Desktop app, `pellicula-gui`: drag and drop, password or key file, a
  progress bar with time left, cancel at any point, and tabs to make a
  video, get files back, check a video and download one. FFmpeg and yt-dlp
  are found next to the app or on the path.
- `pellicula` without arguments asks what to do, step by step, with a
  progress bar.
- English and Vietnamese, from the system language or `PELLICULA_LANG`.
- The jobs are now a library (`pellicula::ops`) with progress and
  cancellation; a cancelled or failed job leaves no partial files.
- A video abandoned half way stops FFmpeg at once.
- First real-host result for a Pellicula video: YouTube served it at
  11.5 Mbit/s and it decoded with no damaged frame.

## 0.3.0

- `calibrate make` and `calibrate read`: a probe video that shows which
  settings a host leaves readable, and recommends the fastest safe one.
- FFmpeg runs confined on Linux (Landlock) and macOS (`sandbox-exec`);
  `--sandbox require` refuses to run without it.
- The stored length is padded, hiding the exact size. Videos written by
  this version cannot be read by 0.2 and older; older videos still decode.
- `encode --volume-minutes` splits the output into numbered files;
  `decode`, `verify` and `list` accept all volumes in order.
- `list` shows what a video stores without extracting it.
- Frames are drawn and read on all cores: verifying is about three times
  faster.
- A codeword that fails repair is retried with its least clearly read bytes
  as erasures.
- A reference decoder in Python, written from the format document, checked
  in CI; coverage enforced in CI; weekly mutation tests.

## 0.2.0

- `--preset safe|balanced|fast|max` and `--fps`. The default is now `fast`
  (4-pixel cells, every frame new), twelve times the previous default rate.
  Use `--preset safe` for the old behaviour.
- `fetch` downloads a video from a host with yt-dlp.
- `keygen` also writes a `.pub` file; `encode -R` reads public keys from it.
- With no key options, `encode` and `decode` ask for a passphrase.
- A failed decode no longer shows FFmpeg's complaints about a closed pipe,
  and a lost group reports its cause once.
- The format is unchanged: version 1.

## 0.1.0

First release.

- `keygen`, `encode`, `decode` and `verify` commands.
- Files and directories are archived, compressed with LZ4 and encrypted with
  the age format, to public keys or a passphrase.
- 1080p frames of 4, 8 or 16 pixel cells with a self-correcting header,
  Reed-Solomon parity inside every frame and across groups of frames.
- Decoding reads MP4, MOV, Matroska and WebM with H.264, HEVC, VP8, VP9 or
  AV1 video at any resolution.
- Format version 1, described in `docs/FORMAT.md`.
