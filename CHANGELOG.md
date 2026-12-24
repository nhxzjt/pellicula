# Changelog

## Unreleased

- Windows: FFmpeg installed with Chocolatey or Scoop works. Both put a small launcher on
  the PATH that starts the real program, and the confined FFmpeg may not start another
  one; Pellicula now reads from the launcher where the real program is and confines that.
- Windows: the confined FFmpeg starts faster and leaves nothing behind. Every start used
  to make a container of its own, and one that was stopped early stayed on the PC with its
  right on FFmpeg's folder. One container now serves a whole run and is removed after it,
  also when Pellicula is stopped from outside.
- Format 2: `list`, `verify` and `decode` find the first data frame in one read instead of
  in steps of four frames. `list` of a 300 KB album on one PC: 6.4 s, before both changes
  31.5 s.
- Format 2: a video whose table claims an impossible size for a file is refused with a
  sentence. It ended the program at once; nothing wrong was written. Found by fuzzing.
- `fetch` takes the address of a plain video file too, for a video kept on a file host. It used
  to answer that no format fits, because such an address says nothing about the height.
- Videos in an MPEG transport stream are read. Some hosts, YouTube among them, may send one in
  a file named `.mp4`, and Pellicula refused it with a sentence about the codec. `fetch` now asks
  for the plain file first and packs a stream as MP4 without touching the picture; `decode`
  reads one that was downloaded another way, from start to end, as it has no index to jump by.
  A container that is not read is named as the reason.
- A full disk is called a full disk: `encode` said that FFmpeg stopped accepting frames,
  and `decode` advised to raise a limit where only free space helps.
- macOS: folders left behind by a run that was stopped are cleared again. Whether that run
  still exists is asked of `ps`.
- Format 2: `encode --format 2 --volume-minutes N` now writes numbered volumes
  (`name.001.mp4`, ...). `decode`, `list`, `verify` and `decode --only` take the
  volumes in any order and under any name: the numbers inside decide. A missing
  volume costs only the files that lie in it; they are named ("in volume 2, which
  is missing"), all other files come back whole, the list still names every file,
  the last line says it is not everything and the exit status is 1. A volume given
  twice is read once, except for the frames that are lost in the first copy: those
  are taken from the second, so two damaged copies together can make a good one.
  A stray video is set aside, and volumes of two different
  encodes (even of the same files) are refused with a sentence that names which
  files belong to which set. One case is different: when the volume before the last
  is missing and the encrypted piece that holds the table begins in it, the names of
  the files in it are gone as well; the program says so, and `list` no longer calls
  that a writing error.

- Format 2: every video (and every volume) now begins with three still pictures
  that tell a person what the video is, how to get the files back and how to read
  the next pictures, followed by a plain-text description of the format drawn as
  pictures (`encode --no-leader` leaves them out). Together they last 25 seconds
  and a few seconds more. Measured with the safe setting on a 460 KB album (3 files):
  the video grew from 3.80 MB to 4.94 MB and encoding took 1.7 s longer; the leader adds about 1.2 MB
  whatever the size (a random 20 MB file at `safe`: 114.9 MB without the leader, 116.1 MB with the
  25 seconds of cards and the description; `encode --no-leader` against the default).
  `list` and `decode --only` jump over the pictures and read the description through once, 195
  video frames more than without the leader (309 against 114 for the small album of the tests);
  a full decode reads the whole leader.
  A cut that removes the leader, part of it, or ends inside it loses nothing else.
  The description says in plain words how many groups a stream shorter than one superblock has and what the
  length of an `extra` field counts (still revision 1: no video has been released with the text).

- Format 2: a program that is killed while it writes leaves nothing under a real
  name that is not whole, and the next run for the same output removes the
  scratch folder the killed one left (only one that names a process that is gone).
  A video whose table is lost together with data frames now gives back the files
  that are whole instead of stopping with an error.

- Format 2: the number of groups of a superblock is now 1, a number below 7, or 7, 11 or 13, and the
  depth `D` is 1, 7, 11 or 13 (before: any odd number, and 5 or 9 for short streams). A site that
  changes the frame rate drops every 10th or 15th frame; with 5 groups all of them fell into one group
  (a 3 MB album at `balanced` came back whole in format 1 and not at all in format 2 at 30 to 28 and
  30 to 27 fps). A model of the layout finds no change of 24, 25, 30, 48, 50 or 60 fps to any rate above
  the spare that loses a group, at 200 to 6,000 data frames. The price: a stream of 224 to a few thousand
  data frames has 7 groups of parity where it had 3 to 5 (1 MB at `balanced`: 17.8 s of video instead of
  13.5 s). Videos made by the build before this one are not read: format 2 has not been released.

- Format 2: reading a video by jumping no longer gives up when the last body frames of the video are
  lost but the header copy after them is whole (the program took the last frame it could read at the
  very end for the last frame of the stream and called every frame after the first lost). When jumping
  does not work at all (no `ffprobe`, no usable timing) `decode` and `decode --only` read the whole video once,
  keep the frames in a scratch file and read the table and the files from that, so that the files that
  are whole come back instead of nothing.

- Format 2: the description in the leader now lasts 250 video frames (the last picture is held on),
  so that the body begins where x264, with its default key frame distance, puts a key frame. A body
  that begins between two key frames came out of a 720p re-encode at 7 Mbit/s with 413 of 906 frames
  lost; with the longer description that cell is whole, and in 23 x264 cells (1080p and 720p, 1.6 to
  21 Mbit/s, `balanced`) the video with the leader is not worse than the one without. A re-encode with
  a key frame every 60 frames still loses more frames with the leader (175 of 970) than without (9).
  The leader is 4.3 seconds longer (130 frames).

- Format 2: when the last volume of a set is missing, the message says what to
  look for (the next video is not here, or the end of this one is cut off).

- Format 2: `decode --only` on a video that cannot be read by jumping (no usable
  index or length in its container) no longer refuses: it says so, reads the
  video once from the start and writes only the files asked for.

- Format 2: when frames of a video are lost beyond repair, `decode` (and
  `decode --only`) now writes every file that is whole, names each damaged file
  with the time of the loss, does not write any part of a damaged file, ends
  with a line that says it is not everything, and exits with status 1. If the
  table of contents is in the lost part, it walks the records and steps over the
  lost files. Files are written beside the output first, so a file named like
  another file's temporary name is no longer deleted by mistake.

- Format 2 videos are written with a key frame at least every 60 video frames
  (120 at `safe`) instead of FFmpeg's 250, so reading a part of a video starts
  nearer to what it needs. Measured with the real writer: -0.1 % size at `fast`,
  +2.8 % at `balanced`, +1.7 % at `safe`.

- Format 2 (only with `encode --format 2`; format 1 stays the default):
  `list` and `decode --only PATH...` now read only the part of the video they
  need. `list` reads the table at the end of the video, and `--only` takes the
  named files, or every file below a named folder, out of the frames they lie
  in, also from a video that was re-encoded at another frame rate, cut at the
  start or cut in the middle. On a test video of 1,881 frames, `list` and a
  1-byte file read 297, a 64 KB file 440 and a 400 KB file 1,017 (all of it:
  1,881); each result is byte for byte what `decode` gives. A file is written
  only when all of its bytes came out of the video intact. A file that cannot
  be read is not written and the message says so. A video that cannot be read
  at all ends in one line, not a crash.
- Format 2: a video whose end is missing (cut off, or the last part never
  downloaded) used to be refused. Now `decode` writes every file that is whole
  into the output folder, `list` names them, and the message says where in
  the video the data can still be read, which file the data stops in (it is
  not written) and that what follows cannot be named. The exit status is 1,
  because the result is not complete.
- Format 2: `verify --map VIDEO` says where frames are lost, as times in the
  video, and whether each hole was rebuilt from the other frames or cannot be;
  with a key (`-i`, `-p`, `-P`) it also names the files whose data lies in
  the part that cannot be rebuilt. `decode --only` refuses exactly those files
  and gives every other one exactly.
- Tests: a new test gives `verify` and `decode` hundreds of damaged, truncated
  and hostile versions of a real video (flipped bytes, zeroed ranges, huge box
  sizes, cut ends, inserted and swapped pieces) and requires an exit within a
  minute without a panic, and either the exact data or nothing left behind.
  A run of 300 under Linux with the address space capped at 8 GB: 242 came
  back exactly, 58 were refused, none panicked or hung. The `stream` fuzz
  target draws its frames once instead of on every run (6 to 15 runs a
  second). A test checks the macOS sandbox on macOS.
- `keygen` now makes a post-quantum hybrid key by default (age 0.13: ML-KEM-768
  with X25519). Its public key is a long line of about 1,950 characters, so
  `keygen` also writes it to the `.pub` file, which `-R` reads. Old keys and
  videos open as before; `keygen --classic` makes the short key that older
  `age` programs and older Pellicula read. A video is locked to hybrid keys or
  to classic keys, not to a mix of both. Tested in both directions with the
  official `age` 1.4.0 (checked by its SHA-256 in CI). The Rust version needed
  to build rises from 1.85 to 1.87.
- `keygen --qr` also writes the public key as a QR code picture. A hybrid key
  needs a version 30 code (137 modules a side), written in capitals so that it
  uses the compact mode; a test reads it back with an independent decoder. A
  public key written in capitals is read.
- Windows: FFmpeg now runs in an AppContainer. It cannot read your other
  files, open a network connection or start another program.
- `decode` no longer writes without a limit: by default it stops at the free
  space of the output folder and says so before it starts. It also refuses
  archives with more than 500,000 entries, and names Windows treats as
  devices (including `COM1` written with a superscript digit) or that would
  be too long to open later.
- A passphrase file with a byte order mark or a Windows line ending (as
  Notepad and PowerShell write them) now means the passphrase you typed.
  Videos locked under the old reading still open, whether you give the file
  or type the passphrase; a test opens videos made by 0.6.0 that way.
- `keygen` writes the key and its public file together or not at all, under a
  temporary name only you can read (also on Windows), and `keygen -p` locks
  the key file with a passphrase.
- If one of several video volumes cannot be put in place, none is: files that
  were there come back.
- `docs/HOSTS.md` has a survival matrix: every preset through H.264, VP9,
  AV1 and HEVC at 1080p and 720p, and again after a second re-encode. It
  shows that `fast` needs about 21 Mbit/s at 720p, not 11 as at 1080p, that
  VP9 (and AV1 at the lower presets) have no limit within the range the encoders allow at 1080p, and
  that AV1 results depend heavily on the encoder. The README, the app and the
  presets now say what the table shows, and CI re-tests the H.264 promises.
- `fetch` asks for any stream but AV1 first.
- README: uploading may go against a host's terms, `fetch` automates
  downloading, and one copy on one host is not a backup.
- yt-dlp, and the Deno it starts, run confined: on Windows in an
  AppContainer, on Linux with Landlock, on macOS with `sandbox-exec`. They
  may use the network, write only in a folder made for the download, and
  read the system and Deno's folder, not the user's other files. The video
  is moved into place when it is complete and the folder removed.
- Fuzz target for the padded stream, and a speed budget test (CI runs it in
  release).
- The installer commands now download the installer from the release, not
  from the main branch, and the release lists it in SHA256SUMS.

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
