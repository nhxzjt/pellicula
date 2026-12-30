# Proofs

What was measured, with which command, on which machine, and what came out, bad numbers
included. Nothing here was tuned until it passed; the cases were fixed before the runs. All
files are made up (random bytes, repeated text); no personal files were used.

Machine: Windows 11 on an Intel Core i9-14900KS (unstable: random crashes), FFmpeg 9.0.1
(Gyan full build; libx264, libvpx-vp9, SVT-AV1), measured on 2026-12-14 with the program built from
`957e74a` (the matrix; format 2 itself is the same in `978c01e`) and from `b78dd84` (the loss
runs; the only change is the text of the description).

## A1. The number of the first body frame

`find_head` works out the number of the first body frame from a time (`lo * fps`, rounded). That
number becomes the time of the first anchor of a volume (`index / fps`), from which the seeker
estimates where every frame is. Two things were checked.

**How far out the time is** (`vols.rs`, tests `the_first_body_frame_is_placed_within_three_frames`
and, with every rate, the ignored `..._at_every_rate`): a video with the leader and 40 body frames
was re-encoded by FFmpeg and every frame was read to find the true first body frame; the time that
`find_head` gives was compared with the true time of that frame. Error of the time in video frames:

| Re-encode | Error |
|---|---|
| 24, 25, 30, 50, 60 fps | 0 or -1 |
| 23.976, 29.97, 59.94 fps (the frame number is one too small: it is rounded, the first frame at or after the time is one later) | -1.00 |
| the first video frame at 1.4 s, or at 0.033 s | 0.00 |
| variable rate: 1.25 times slower from 10 s, 1.25 times faster from 20 s | -1.06, -1.00 |
| variable rate: 1.5 times slower from 26 s (3 s before the body begins) | -2.92 |

The worst is 2.92 frames, close to the 3 that the next test bears; a variable rate that is slower
still just before the body begins could pass it, and nothing was measured beyond what is listed.
The frame count (not the time) is out by up to 44 frames with a variable rate, which does not
matter: only the time is used.

**What a wrong anchor costs** (`seek2.rs`, `a_first_frame_that_is_a_few_frames_out_harms_nothing`):
with the first anchor 1 and 3 frames too early and too late, in a clean video, with a hole, at
30 to 25 fps, every frame is found as a read from the start finds it, within the same bound of
video frames read. The seeker corrects its guess by the sequence numbers it reads, and starts a
margin of 12 + 3 * hold frames before the guess.

## A3. The Python reader with several depths

`format2_python.rs`: `reference/decode2.py` against the program, for depth 7 with a hole of one
second cut out (10 body frames, inside `D * m`) that the groups repair; depth 7 with a stream
shorter than one superblock (the rule for the number of groups); depth 13 with a hole. Files from
both readers equal the files stored, byte for byte. Since the change of the groups (see B1, "after")
the program writes depth 1, 7, 11 or 13 and refuses every other, and the Python reader refuses a
header with another ("unknown group depth"); the earlier tests for depth 3 and 5 are gone with it.
Depth 11 is covered by the test vectors (`research/format2/vectors.json`, checked in `layout2.rs`). The other direction (a reader written from the document
reading what the program writes is the test above; frames written by the Python model and read by the
program are `research/format2/vectors.json`, checked in `layout2.rs`).

## B1. Survival matrix, format 1 against format 2

`tools/matrix.py` (run with `python tools/matrix.py run WORK OUT.jsonl --pellicula PROGRAM`, table
with `matrix.py table OUT.jsonl`). The same made-up album is stored with `--format 1` and
`--format 2` at the same setting name (`safe`, `balanced`), the video is changed the way a site
does it, and `pellicula decode` reads it. A cell is whole (every file back, byte for byte), part, or
nothing; the spare is what `verify` says (format 2 with `--map`, because plain `verify` reads only the
data frames of a format 2 video). Changes: x264 two-pass at 1.6 to 21 Mbit/s at 1080p and 720p, VP9
crf 45 to 63, AV1 crf 51 to 63, scaled to 720p, 540p and 1440p, 30 to 29 ... 15 fps, cropped 2, 4 and
8 pixels, black bars, brightness and contrast up and down, limited read as full and the other way
round, the range flag flipped, x264 twice, the colour matrix 601 as 709 and 709 as 601, and a
control that changes nothing (x264 crf 18). The control came back whole in all runs; no run ended
in an FFmpeg refusal.

Two albums: 0.45 MB (160 frames) and 3 MB (about 900 frames); 88 and 92 cells.
(The large one has the cells that are interesting, with finer steps near where the cliff lies.)

| | cells | format 2 better | equal | format 2 worse |
|---|---|---|---|---|
| album 0.45 MB | 88 | 1 | 87 | 0 |
| album 3 MB | 92 | 1 | 88 | 3 |
| together | 180 | 2 | 175 | 3 |

"Equal" is mostly whole in both (112 cells) or nothing in both (41): the cliff is steep and each
change has a bitrate or a size where everything goes. Not one cell came out as part. Everything
that is neither whole in both nor nothing in both is in `matrix-edge.md`'s kind of list below.

Format 2 better: balanced, x264 1080p 6 Mbit/s with the small album (format 1 nothing, format 2
whole with 28 of 32 left) and balanced, 30 to 25 fps with the large album (format 1 nothing, format 2
whole with 1 of 32 left: the interleave spreads the periodic loss of 16.7 % over 5 groups).

**Format 2 worse (3 cells, large album, `balanced`):**

| Change | Format 1 | Format 2 |
|---|---|---|
| 30 to 28 fps (6.7 % of the frames dropped, every 15th) | whole, 17 of 32 left | nothing: 60 frames lost, all in one group |
| 30 to 27 fps (10 % dropped, every 10th) | whole, 26 of 32 left | nothing: 91 frames lost, all in one group |
| x264 720p 7 Mbit/s | whole, 22 of 32 left | nothing: 413 of 906 frames lost |

Cause of the first two, found and confirmed by a model of the layout (`group` formulas of chapter 4,
run on the real number of frames; it gives the same three outcomes as the matrix: 30 to 28 and
30 to 27 fail at 800 data frames in format 2 and not in format 1, 30 to 25 is the other way round):
the groups of a superblock take every `e`-th frame, so a frame lost at a fixed period (a frame rate
change drops every 15th, every 10th, ...) falls into the same group whenever `e` divides the period.
This stream is shorter than a full superblock, so `e` is 5 (the rule in chapter 4), and 5 divides
15 and 10: the 60 or 91 lost frames land in one group of about 190, which can lose 32. Format 1 has
groups of consecutive frames and spreads the same loss over all groups. The spec found the same
effect for even depths and B-frames and answered with odd depths; it holds for any `e` that shares a
factor with the period. Where `e` is 11 (a stream of 2 453 data frames or more) the model shows
no such cell for these rates and format 2 is better (6 000 data frames, 30 to 25 fps: 818 data frames
lost against 1 144). It matters at hold 1 (`balanced`, `fast`, `max`); at hold 3 the period in frames of
the stream is not a whole number and was not seen. **Mended afterwards** (the main session decided):
chapter 4 now allows 1, a count below 7, or 7, 11 and 13 groups and nothing else; see "B1 again"
below. The text above is what was measured before.

The third cell, 720p at 7 Mbit/s, is not the layout. It comes out the same with four different
albums (see Repeats), and at 8 and 9 Mbit/s format 2 loses a few frames too (62 and 6 of 906) where
format 1 does not. Made without the leader (`--no-leader`) the same video at 7 Mbit/s is whole, with 4
of 906 frames lost. So the cause is the leader (three cards of 25 s and the description frames):
at a fixed bitrate the video spends bits on them and the encoder leaves less for the body frames. This
was a measured cause, not a proven mechanism; it was looked at again afterwards (see "B1b").

### B1 again, after the groups were changed

The change (chapter 4, `layout2.rs`, `decode2.py`, `tools/loss.py`, the vectors): the number of groups
`e` of a superblock with `r` data frames is 1 when `r <= k`, `r` when `r < 7`, and otherwise 7, 11 or
13 (the largest at most `min(D, r)` for a stream with a full superblock; for a shorter one the smallest
that gives about one group per `k` frames, or the largest that fits), and `D` is 1, 7, 11 or 13. A
frame rate change drops every 10th, 15th, ... frame, and 7, 11 and 13 share no factor with 2, 3 or 5.
A model of the layout (`groups-sim3.py`, not in the repository) finds no change of 24, 25, 30, 48, 50
or 60 fps to any rate above the spare that loses a group, at 200 to 6 000 data frames.

Measured with `tools/matrix.py run WORK OUT.jsonl --pellicula PROGRAM --presets balanced,safe --workers 2
--kb 3500 --seed 11 --only "30 to "` (format 1 and 2, same album as before, 970 body frames),
and the same with `--presets max --only "60 to "`:

| Cells | Whole in both | Nothing in both | Format 1 nothing, format 2 whole | Format 2 worse |
|---|---|---|---|---|
| `balanced` and `safe`, 30 to 29 ... 15 fps (30 cells) | 18 | 9 | 3 (balanced 30 to 26, 25, 24) | 0 |
| `max`, 60 to 59, 50, 48, 45, 40, 30, 25, 24, 20, 15 fps (10 cells) | 1 | 9 | 0 | 0 |

The two cells that were worse, `balanced`: 30 to 28 fps, format 1 whole with 17 of 32 spare used,
format 2 whole with 10 of 32 (65 of 970 frames lost); 30 to 27 fps, format 1 26 of 32, format 2
14 of 32 (97 lost). With three more albums (seeds 12, 13, 14) the same: whole in both, the same spare.
Where both are nothing the cut-off lies at 23 fps and below for 30 fps, and below 60 to 59 fps for `max`
(55 of 219 frames lost at 60 to 45, 109 at 60 to 30), as in format 1. Not repeated after this change: the
x264, VP9, AV1 and picture cells of the first run (the groups do not change what a re-encode costs per frame;
x264 and the leader are in B1b), and the 4 000-frame and larger albums.

**What it costs**: a stream of 224 data frames to a few thousand has 7 groups where it had 3 to 5, so up
to 4 groups more parity (chapter 4, seconds table: 1 MB at `balanced` 13.5 s, now 17.8 s; 1 MB at `safe`
40.5 s, now 53.3 s). A frame lost has its group spread over a whole superblock (stride `e`), so
rebuilding one frame reads frames from a wider stretch: with `D` = 7 and groups of 10 + 6 one superblock
is 112 frames; `list` on an album of 262 body frames with the first second cut read 401 of 786 video
frames where it had read fewer than 40 %. The tests that had groups of 10 + 6 with depth 3 (burst
capacity 18 frames) now use 5 + 3 (`format2.rs`, `format2_kinds.rs`), 4 + 2 (`format2_volumes.rs`)
with depth 7, so that the hole they cut is again just beyond what the groups repair; the aim of each
test (a hole beyond repair, `list` below 40 % of the frames) was not changed.

### B1b. The leader costs the body (x264 720p, 7 Mbit/s)

The cell: format 2, `balanced`, 3 MB album, x264 two-pass 720p 7 Mbit/s: with the leader 413 of 906
body frames lost, without it whole (4 lost). Found with `ffprobe` (packets, frame types) and re-encodes
of pieces made with `ffmpeg` filters (`proofs/p3` in the working folder; the video of the leader
was cut into the 25 s of cards and the description, and a made-up leader was put before the same body):

| Body preceded by | Leader | Body bit rate | Frames lost | Key frame on the first body frame |
|---|---|---|---|---|
| nothing (no leader) | 0 s | 6.08 Mbit/s | 1 of 970 | yes (the first frame) |
| the real cards and description | 29.6 s | 5.23 | not counted (the reader of that build gave up, see Case 157) | no |
| the three cards only | 25.0 s | 5.26 | 255 of 970 | no |
| black | 25 s | 6.28 | 0 | yes (25.0 s = 3 * 8.33) |
| black | 23 s | 5.09 | 410 | no |
| the first card five times | 25 s | 6.36 | 0 | yes |
| the first card once | 5 s | 4.98 | 404 | no |
| the cards and 1 s of random pictures | 26 s | 4.91 | 390 | no |

The video is the same body in all rows. With the real leader the bits per second of the body are 7.4, 6.3,
6.0, 5.4 and then 3.1, 3.5, 3.9 Mbit/s in the fifth to seventh second, where the video with no leader stays
at 5.2 to 6.7 (`ffprobe` packet sizes); in the cards-only row the map names the lost frames at 0:00:30 to
0:00:31, 5 to 6 s after the body begins, and 255 of them. `ffprobe -show_frames` at the boundary: when the body starts on a key frame the body
has the pattern I B B B P (B frames of 20 to 23 kB); when it does not, the first body frame is a P frame
(31 kB) and every frame after it in the 1.3 s looked at is a P frame of 22 to 26 kB, no B frame.
x264 with its default 250-frame key distance has its key frames where the picture changes
(card to card, cards to description) and 250 frames later; the body of the real leader (889 frames)
began about 110 frames before the key frame that comes 250 frames after the cards. The scene change to the body (flat text to the noise of
data) is not taken as a scene cut by x264 in these videos.
So the cause is **where the body begins relative to the encoder's key frames**, not the number of bits the
leader uses (the cards cost 0.15 MB in 25 s, the whole leader 0.8 MB) and not the sharp letters (a black
leader of 25 s is as good as the cards when it ends on a key frame, a black one of 23 s as bad). The
mechanism by which a body that does not begin on a key frame gets fewer bits for its whole length (not
only at the start) was not found; the table is what was measured.

The change: the description is now 250 video frames long (the last picture is held on; `cards.rs`,
chapter 8), so that the body begins 250 frames after the cards change to the description, which is
where x264 puts a key frame with the default `keyint`. Measured with the program built from this
change, `tools/matrix.py run ... --formats 2 --presets balanced --kb 3500 --seed 11 --only "x264 "` (23
cells and the control: 1080p and 720p, 1.6 to 21 Mbit/s: 1.6, 2.7, 3.3, 4, 5, 6, 7, 8, 9, 10.5, 21, and 2 at
1080p only), with the
leader and with `--encode-args=--no-leader`:

| | Whole with the leader | Whole without | Leader worse than none |
|---|---|---|---|
| 24 rows (the control and 23 x264 cells) | 11 | 11 | **0** |

The cells where the leader came out the better one: 1080p 7 Mbit/s (leader whole, 0 lost; no leader whole but
32 lost frames, 7 of 32 spare used), 720p 7 Mbit/s (leader whole, 0 lost; no leader 17 lost, 3 of 32), and
1080p 5 Mbit/s, 720p 6 and 5 Mbit/s (nothing in both; 421 lost against 553, 854 against 931, 856 against
955). All the others are equal. The earlier cell (720p 7 Mbit/s) is whole, 0 of 970 lost. This holds for the `balanced`
setting and one album (seed 11); `safe` was started (11 of 24 cells with the leader, the same
outcomes as without it where compared) and not finished, and the other albums were not repeated.

**Not reached everywhere.** The help is for x264 with its default `keyint`; a re-encode with another key
distance gets it by chance. The same 720p 7 Mbit/s two-pass encode with `-g` 60, 120 and 250 (one album):

| `-g` | Old leader (889 frames) | New leader (1 000 frames) | No leader |
|---|---|---|---|
| 250 | 546 lost, not decodable | 20 lost, ok (4 of 32 spare used) | 0 |
| 120 | 6 lost | 4 lost | 0 |
| 60 | 423 lost, not decodable | 175 lost, decodable (27 of 32 used) | 9 |

So with a key frame every 2 seconds (`-g 60`) the leader is still worse than none (175 lost against 9)
though it is no longer fatal. Other encoders (hardware encoders, VP9, AV1, other sites) were not measured
with the new leader at all. The leader is longer by 130 frames (4.3 s at 30 fps; the description of the current text is 120 frames and now lasts 250), which cost nearly nothing in bits.

## B2. Random loss

`tools/loss.py` (`python -I tools/loss.py run WORK OUT.jsonl --pellicula PROGRAM --preset safe
--cases 200`; needs the reference Python). The video of an album is made with `--format 2
--no-leader` and groups of 28 data and 4 parity frames, depth 3 (the same 12.5 % of parity as the
default, small enough that one case is a video of some seconds; about 200 data frames, 0.7 MB at cell
size 8 and 2.8 MB at 4). Each case blanks frames, one by one (half of the cases) or in runs of 2 to
12 (the other half), 1 to 30 % of all frames, drawn at random with a fixed seed, re-encodes the video
(x264 crf 12, which keeps what is not blanked) and decodes it with the program. For every case the
script works out from the spec (chapter 4 and 7) which files must come back: a group fails only when
more than `m` of its frames are lost; then only its lost frames are gone; a lost data frame takes the
age chunk it lies in and so the files whose records touch it, and no others; when the chunk of the table
is lost the files before the first lost chunk. It then compares with the files the program wrote, byte for
byte.

800 cases (200 for each of `safe`, `balanced`, `fast`, `max`), run again after the groups were
changed, with the program of commit `e569e3b` (groups of 28 data and 4 parity frames, depth 7; the
first run, with depth 3, is in the git history of this file). No case failed to run.

| Setting | Cases | Exactly as the spec says | Fewer than it says | More than it says | Files back / promised / stored | Whole / promised whole |
|---|---|---|---|---|---|---|
| safe | 200 | 200 | 0 | 0 | 661 / 661 / 1 600 | 55 / 55 |
| balanced | 200 | 199 | 0 | 1 | 660 / 659 / 1 600 | 48 / 48 |
| fast | 200 | 199 | 0 | 1 | 725 / 723 / 1 600 | 49 / 49 |
| max | 200 | 200 | 0 | 0 | 682 / 682 / 1 600 | 42 / 42 |

Before (depth 3): 199, 198, 196 and 199 of 200 exactly as the spec says, with 1 case fewer
(case 157, now explained and fixed) and 7 cases more. Now no case is fewer than the spec says and
2 are more. No wrong file was ever written (0 files in 800 cases differed from the original). The
two "more" cases are cases where the table is lost together with a chunk: the program hops over the
records by their lengths and returns files after the lost chunk, which the promise does not claim.
Every file it returned was correct. The number of cases that come back whole differs from the first run (55 against 48 for `safe`, and so on in the other three); the cases are not the same frames (the layout changed), and the reason was not examined.

The groups used here are small (32 frames, 4 parity), so a chance pile-up of more than 4 lost frames
in one group is much more likely than with the default groups (255 frames, 32 parity); **the default
shape was not measured at this scale**, and these figures say nothing about how likely a loss of 5 %
is to be survived with the default.

### Case 157

Found with the video of case 157 (`proofs/dbg157/worn.mp4`) and a debug build of the seeker. The last 11
body frames of the video (sequences 227 to 237) are lost; the header copy after them is whole. `probe_end`
looked at the last 1.8 s, found the copy (so the length of the stream) but no body frame, and `seek_reader`
then used as the last anchor the end of the video with the sequence of the *first* anchor. Every frame
after the first was then "beyond the last anchor" and answered lost, including frame 196 and the table
frames. A read from the start rebuilds them. Fixed in `f2.rs`: the last window is widened once (four times)
when only the end marker was found, and if still no body frame is there the last anchor is guessed from the
plan (the next volume's first sequence, or the plan's last frame, at the time before the copy). Test,
red first with a real video made in the test (`format2_kinds.rs`,
`a_blank_end_before_the_header_copy_does_not_stop_the_seeking_reader`: start blank 0 to 4.5 s and the last
body frames blank): before the fix "cannot read the container: data frame 1 of the stream is lost beyond
repair", after it the same files as with only the start blank.

When reading the table by seeking fails for any reason other than a wrong key, `decode` and `decode --only`
now read the whole video once, keep the body frames in a scratch file, and read the table and the files from
that, saying "reading only part of this video did not work (...); reading all of it once"; the table is then
read from the kept frames, or the records are walked over them if the table is lost (test
`when_jumping_does_not_work_the_whole_video_is_read_once_and_the_table_still_gives_files`, with a copy of
FFmpeg that has no `ffprobe` beside it). The slow path costs time on a video that cannot be read at all:
`half.mp4` (half of a video) takes 8 to 12 s per command, an empty or noise file 1 to 2 s.

## B3. Hostile input

`python -I tools/hostile.py WORK SUMMARY.json --pellicula PROGRAM --changed 7 --seed N` (Windows). A
small album is stored as format 1 and as format 2 for a key file. The two videos are then cut at seven
places, and copies of them get runs of bytes flipped, zeroed, set to 255 or made random, at the front,
in the last 8 KB (the sample tables of the MP4) or anywhere; random bytes and a text file named .mp4 are
added. `list`, `verify` and `decode` read each of them in a process group of its own that may use 1 GB of
memory and 120 seconds. Good means exit status 0 or 1; a panic, a crash, a timeout and running into the
memory limit are failures.

2026-12-24, program built from `a11af21`: 816 runs with eight seeds, **0 failures**, most memory
441 MB, longest run 27.6 s (eight parts side by side). The same day, with the script as it is
in `tools` now (`list` reads with the key too), program built from `aec567c`: 612 runs with six other
seeds, **0 failures**, most memory 437 MB, longest run 37.0 s (six parts side by side).

The first runs used a passphrase, and 74 of 432 ended at the memory limit. The cause is not the hostile
data: opening with a passphrase needs 1 GiB for scrypt, and the undamaged videos ended the same way at
that limit and were read at 2 GB. README and threat model say so now.

## B4. Fuzzing the readers of format 2

`cargo +nightly fuzz run TARGET` on Linux (WSL), 30 minutes for each target on 2026-12-24:

| Target | Runs in 30 minutes | Found |
|---|---|---|
| `header2` | 5 972 267 | nothing |
| `layout2` | 463 180 263 | nothing |
| `seek_index` | 30 626 | nothing |
| `table` | 445 669 276 | in the first round: a file with an impossible size ended the program (an addition over the largest number). Mended in `68f9b43`; the runs on the left are the round after it |
| `leader_text` | 75 493 | in the first round: a picture of another size than a video frame ended the program. Mended in `68f9b43`; the runs on the left are the round after it |

Both inputs are tests now. All targets run for a short time in CI.

## B5. Killed in the middle, and a full disk

Killed (`format2_kinds.rs`, `a_decode_that_is_killed_at_five_moments_leaves_nothing_that_is_not_whole`,
and by hand on Linux with `encode`): no file that is not whole ever stands under its real name; what is left
is one folder or file ending in `.partial`, which the next run replaces, and the next run works.

Full disk (Linux, a small file system in memory, `encode` and `decode` of format 2): the run ends
with exit status 1 and says that the disk is full, nothing under a real name is incomplete, and the same
command works once there is room.

## B6. Size, speed, memory

With the real programs: `python tools/size_speed.py WORK SUMMARY.json --pellicula PROGRAM` stores one
file of random bytes for a key file, lists it, decodes it and compares every byte. 2026-12-24, program
built from `590802e`, Windows 11, Core i9-14900KS, FFmpeg 9.0.1, `--preset balanced`, one run each, on a
PC that did little else. Random bytes cannot be compressed, so this is the worst case for the size.

| File (MiB) | Format | Video | Video / file | `encode` | `list` | `decode` | Bytes equal |
|---|---|---|---|---|---|---|---|
| 1 | 1 | 5.2 MB | 4.95 | 1.9 s | 0.9 s | 0.9 s | yes |
| 1 | 2 | 9.5 MB | 9.03 | 7.5 s | 3.9 s | 5.9 s | yes |
| 20 | 1 | 98.2 MB | 4.68 | 49.8 s | 11.9 s | 12.0 s | yes |
| 20 | 2 | 104.9 MB | 5.00 | 46.0 s | 2.7 s | 17.4 s | yes |
| 200 | 1 | 976.9 MB | 4.66 | 347.8 s | 104.1 s | 85.6 s | yes |
| 200 | 2 | 1 012.3 MB | 4.83 | 404.7 s | 4.0 s | 152.1 s | yes |

The most memory of all processes of a run together, FFmpeg included, stays the same from 1 MB to
200 MB: `encode` 1 188 to 1 198 MB in format 1 and 1 274 to 1 290 MB in format 2, `decode` 240 to
248 MB and 348 to 353 MB. What this says: format 2 lists a long video in seconds whatever its length;
it costs 4 MB of video more for a small file, 4 to 7 % more for a larger one, and a full `decode` takes
longer than in format 1 (1.8 times at 200 MB).

### Without FFmpeg


`crates/pellicula-codec/tests/stream_big.rs` (ignored, `--ignored`): `Encoder2` (depth 11, groups 223 + 32,
cell size 4) is fed bytes of a generator, its frames go one by one to `Reader2` through a
`BodySource` that never keeps a frame, and the checksum of what the reader returns is compared with the
checksum of what the generator gave. No FFmpeg, no pictures. Run through `proofs/peak.py` (polls the peak working set of the
process every 0.1 s):

| Bytes | Frames | Time | Peak working set | Checksums equal |
|---|---|---|---|---|
| 1 MiB | 79 | 0.3 s | 2.0 MiB (too fast to be polled well) | yes |
| 20 MiB | 1 568 | 0.9 s | 51.2 MiB | yes |
| 200 MiB | 15 679 | 8.3 s | 75.3 MiB | yes |
| 4 GiB | 321 096 | 125.4 s (34 MB/s) | 75.8 MiB | yes |

The peak stops growing at about 75 MiB (writer and reader in one process: one superblock each, about
34 MB). Not measured: a stream of 4 GiB through the real programs.

## Repeats

Six cells that sit on the cliff (balanced, large album) were run again with three more albums of
different content (seeds 12, 13, 14; the first run was seed 11), format 1 / format 2 (w whole, n
nothing): 30 to 27 fps and 30 to 28 fps w/n every time; 720p 6 Mbit/s n/n; 720p 7 Mbit/s w/n; 720p
8 and 9 Mbit/s w/w. The three worse cells are therefore not an accident of one album. With
`--no-leader` (format 2 only, seed 11): 720p 8 Mbit/s whole, 720p 7 Mbit/s whole, 30 to 28 fps nothing.

Periodic loss, computed (`research`-style model of the layout at 300, 800, 2 500 and 6 000 data
frames, frames lost as in 30 to 29 ... 24 fps, groups of 223 + 32, depth 11): with 800 data frames
(e = 5) format 2 loses 54 data frames at 30 to 28 and 80 at 30 to 27 where format 1 loses none; at 2 500
and 6 000 data frames (e = 11) format 2 loses none at 30 to 27 and fewer than format 1 at 30 to 26, 25
and 24 (6 000 frames, 30 to 25: 818 against 1 144). At 300 data frames it is format 2 that is better at
30 to 24 and worse at 30 to 25 (50 against 43), so format 2 is not better everywhere even where `e`
is 11 or small. The model was not kept in the repository.

## B8. Rust 1.87 (the declared minimum)

`rustup toolchain install 1.87.0 --profile minimal`, then `cargo +1.87.0 build --workspace --release
--locked` fails before compiling: `pellicula-gui` needs a newer compiler through its dependencies
(`eframe`, `egui` 0.38 and others need rustc 1.95; `image`, `rfd`, `vello_*` and `fearless_simd` 1.89 to
1.92; 17 lines in all, log `b8.log`). So **the workspace as a whole does not build with 1.87**, and
`rust-version = "1.87"` in `Cargo.toml` is not true for the GUI crate. The three crates of the
format, the codec and the command line were built and tested with 1.87.0
(`cargo +1.87.0 test --release --locked -p pellicula-format -p pellicula-codec`): all tests passed
(5, 7, 5, 4, 15, 42 tests in the files; 0 failed). The tests of the command line crate were only
compiled with 1.87 (`--no-run`), not run.

## B9. Parts over several places

One file of random bytes is cut over folders with `scatter` and a passphrase, checked, brought back after
as many parts as may be missing were deleted, compared byte for byte, mended and checked again. 2026-12-29,
release build of 1.0.0, Windows 11, Core i9-14900KS, one run each. All folders were on one fast internal
drive, so the times show what the program costs; with USB drives or a network the drives set the pace.
Reading a passphrase costs about 1.2 s by design, in cutting and in bringing back.

| File (MiB) | Enough | Space used / file | `scatter` | `check` | `gather` | `mend` | Bytes equal, parts whole again |
|---|---|---|---|---|---|---|---|
| 100 | 2 of 3 | 1.53 | 1.4 s | 0.1 s | 1.4 s | 0.2 s | yes |
| 100 | 3 of 5 | 1.70 | 1.4 s | 0.1 s | 1.5 s | 0.2 s | yes |
| 100 | 6 of 9 | 1.53 | 1.5 s | 0.0 s | 1.4 s | 0.1 s | yes |
| 1000 | 2 of 3 | 1.51 | 2.7 s | 0.5 s | 3.5 s | 1.9 s | yes |
| 1000 | 3 of 5 | 1.68 | 4.2 s | 0.4 s | 3.6 s | 1.9 s | yes |
| 1000 | 6 of 9 | 1.51 | 3.9 s | 0.3 s | 3.3 s | 1.1 s | yes |

Three copies of the same file take 3 times the space and survive two losses; 3 of 5 takes 1.7 times and
survives two as well. Not measured: drives that fail while a part is being written, and cloud programs that
change a file while they copy it. A changed part is found by `check` and rebuilt by `mend`.

## Open

- B1: the cells with a key distance other than 250 (`-g 60`: 175 lost frames with the new leader, 9 without),
  other encoders, the `safe` setting with the leader (11 of 24 cells), and the x264, VP9 and AV1 cells at
  the 0.45 MB size were not repeated after the groups changed.
- B2: done again (800 cases, above).
- B8 only in part (above). A4: `format2` and `format2_volumes` took 457 and 1 601 s of
  wall time under load; they were not made shorter.
