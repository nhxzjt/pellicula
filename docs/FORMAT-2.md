# Format, version 2

Draft for review. No program writes or reads format 2 yet; a video made in
this format cannot be taken back, so the decisions are written here first,
each with the measurement behind it (`research/format2/`). Format 1
([FORMAT.md](FORMAT.md)) stays readable forever. Only the differences from
format 1 are described; everything not mentioned (cells, levels, Reed-Solomon,
CRC-32C, the age layer, path rules of the archive) is as in FORMAT.md.
Integers are big endian. MUST, MUST NOT and MAY are used as in RFC 2119.

## 1. What changes

| | Format 1 | Format 2 | Why |
|---|---|---|---|
| Header | 32 bytes of fields, `version` 1 | same envelope, `version` 2, new fields (3) | tell versions apart; interleaving, seeking and volumes need fields |
| Groups | `k` data and `m` parity frames, consecutive | `D` groups interleaved in a superblock; data frames stay in file order (4) | a cut or a burst costs `ceil(B/D)` frames per group instead of `B` |
| End of stream | the final group says the length | the parity frames of the final superblock and a short header copy at the very end say it | the writer never has to look ahead, and a reader finds the end by looking at the last frame |
| Archive | LZ4 over everything, one stream | records, each file compressed alone, a table of contents at the end (5) | read one file without the rest |
| Reading | decode from the first frame | header at the start, table at the end, then only the frames of the file (6) | a 1 MB file out of a 1 GB video reads 0.1 % of the frames |
| Damage | a group is lost or not | frame loss maps to seconds and to files (7) | `verify --map` |
| Start | straight into data | a leader for people and a plain-text copy of this document (8) | someone can start in thirty years |
| Duplicate data | none | none, on purpose (9) | measured: not worth the risk |

## 2. Telling formats apart

The header envelope is frozen for every future version: bytes 0 and 1 are
`50 4C` (`"PL"`), byte 2 is the version, bytes 28 to 31 are the CRC-32C of
bytes 0 to 27, and 32 Reed-Solomon parity bytes follow, drawn in the same
places. A reader MUST check these (and no more) before looking at anything else.

| The reader finds | It does |
|---|---|
| a valid envelope, version 1 | reads format 1 |
| a valid envelope, version 2 | reads format 2 |
| a valid envelope, any other version | stops with: "This video was made in format *N*. This program reads formats 1 and 2. Get a newer Pellicula." It does not guess. |
| no valid envelope in any frame | "No Pellicula stream found" (the video may be too damaged or not made by Pellicula) |
| frames of one stream id with two versions | the first body frame accepted decides; the others are counted as foreign and ignored |
| a version 2 frame with an unknown bit in the low half of `flags`, or an unknown `kind` | the whole stream is refused as in the third row (the meaning of such a frame is not known, so reading on could produce wrong output) |
| unknown bits in the high half of `flags` | ignored; writers set them to 0 |

Programs from the format 1 era (0.6.x) cannot say more than "no stream
found": they read the version byte as part of a failed header and cannot know
why. The leader (8) tells a person what to do.

## 3. Frame

The picture and the body (profiles 4, 8, 16, payloads of 13 376, 3 341 and
665 bytes, 32 parity bytes per 255-byte codeword, the CRC-32C of the payload)
are exactly as in format 1. A model written from FORMAT.md alone (research/format2/model.py)
draws frames that the format 1 decoder reads, for all three profiles.

### Header

| Offset | Size | Field | Format 1 | Why it changed |
|---|---|---|---|---|
| 0 | 2 | magic `"PL"` | same | frozen |
| 2 | 1 | version, `02` | `01` | |
| 3 | 1 | profile 4, 8 or 16 | same | |
| 4 | 8 | stream id | same | |
| 12 | 4 | sequence: number of this body frame in video order, from 0 (not counting the leader or kind 2 frames) | same | |
| 16 | 1 | `k`: data frames of a full group, 1 to 254 | 1 to 255 | |
| 17 | 1 | `m`: parity frames per group, 1 to 254, `k + m` at most 255 | `k + m` at most 255 | the end of the stream is marked on parity frames, so `m` is at least 1 |
| 18 | 1 | `D`: groups per superblock, 1, 7, 11 or 13 | flags | interleaving depth |
| 19 | 1 | flags (below) | reserved, zero | |
| 20 | 1 | `hold`: video frames each frame is shown for, 1 to 30 | not stored | lets a reader turn a frame number into a time without probing |
| 21 | 2 | volume number from 0 | not stored | a lone volume says which it is; the file names count from 1 |
| 23 | 5 | stream length in bytes (the age file) when FINAL is set, else 0 | 8 bytes at offset 20, if bit 0 of flags | 2^40 bytes (1 TiB) is more than any video; the three bytes pay for `D`, `hold` and the volume |
| 28 | 4 | CRC-32C of bytes 0 to 27 | same | frozen |

`flags`: bit 0 FINAL (set, with the stream length, on every parity frame of
the final superblock and on every frame of kind 2; clear elsewhere); bits 1 and
2 `kind`: 0 body, 1 leader description (8), 2 header copy (4); `kind` 3 and
bit 3 are reserved and make a reader stop (2); bits 4 to 7 are ignorable and 0.

A decoder locks onto the first accepted `kind` 0 frame and afterwards accepts
`kind` 0 frames only with the same stream id, version, profile, `k`, `m` and
`D`, and `kind` 2 frames only with the same stream id, version and profile (they
form a group of their own, 4). The leader never locks and has stream id zero. `hold` and the volume number are hints: a wrong value can
cost a probe or a label, never data.

## 4. Stream layout

Notation: `P` the payload of the profile; `S` the age file (the stream), `|S|`
its length; `N = max(1, ceil(|S| / P))` data frames, data frame `n` holding
`S[nP .. (n+1)P)` (the last padded with zeros); `Q = D * k`.

**Superblocks.** The data frames are cut into superblocks of `Q`; the last may
have fewer. Superblock `b` has `r = min(Q, N - bQ)` data frames and `e` groups, where

* `r <= k`: `e = 1`; one Reed-Solomon group that fits in 255 frames already
  survives any `m` losses, so more groups than needed only cost parity frames;
* `r < 7`: `e = r`;
* otherwise `e` is 7, 11 or 13, never a number with a factor of 2, 3 or 5,
  because a site that drops every 10th or 15th frame (frame rates are made of
  2, 3 and 5) would drop all of them from one group at `i mod e`: if the stream has a full
  superblock (`N >= Q`), the largest of them that is at most `min(D, r)`
  (a full superblock has `e = D`); if not (`N < Q`), the smallest of them that is
  at least `c = ceil(r / k)` (the largest that fits if none).

Its frames follow each other in the video as:

1. its `r` data frames, in file order (position `i = 0 .. r-1`, data frame `bQ + i`);
2. its parity frames, `e * m` of them: parity frame `j` (`j = 0 .. e*m-1`, position
   `r + j`) belongs to group `(r + j) mod e` and is its parity frame `t = j div e`.
   The round robin of the data goes on through the parity, so `e` frames in a row
   touch every group once, whatever `r` is; for a full superblock (`r = Q`, a
   multiple of `e`) this is the order `t = 0 .. m-1`, `g = 0 .. e-1`.

Group `g` consists of the data frames with `i mod e = g` (in order of `i`: its
index in the group is `i div e`), and its `m` parity frames. All superblocks
but the last are full, so superblock `b` starts at sequence `b * (Q + D*m)`, and
data frame `n` has sequence `n + (n div Q) * D * m`. The stream has
`T = N + m * (sum of e over superblocks)` body frames.

**Parity.** For every byte offset `x` in `0 .. P-1` the bytes `x` of the data
frames of a group, in order, are one shortened Reed-Solomon codeword of the
format 1 code with `m` parity bytes; byte `x` of parity frame `t` of the group
is parity byte `t`. Any `m` frames of a group may be missing. (Vector 4.)

**Header copy.** Right after the final superblock come `kh + 8` frames of
kind 2, a group on its own (`k = kh`, `m = 8`, `D = 1`, `sequence` counts from
0 within the group, every frame FINAL with the stream length), whose data
frames are the first `kh = ceil((H + 16) / P)` data frames of the stream
(`H` is the length of the age header; 1 frame at profile 4 or 8, 3 at profile
16). A reader uses it only when data frame 0 is lost and cannot be rebuilt
from its group, which happens when the start of the video was cut by more than
`D * m` frames: without the age header nothing opens, with it every chunk
that survived opens. It costs 9 frames times `hold` video frames: 0.3 s at `fast` and `balanced`, 0.9 s at `safe`. Frames of kind 2 are not
counted in `T` and carry no sequence in the body order.

**Final marker.** Every parity frame of the final superblock, and every frame of
the header copy, carries FINAL and `|S|`. A reader that has seen one of them
knows `N`, `T` and where every frame is, and the last frame of the video is
always one of them. A reader that has seen none (the end was cut off) knows nothing about the
end and says so (7).

**What a small video costs.** Seconds of video for a stream of that many
bytes (`research/format2/vectors.json`, `seconds`; `k` = 223, `m` = 32, `D` =
11, with the header copy, without the leader; format 1 as in FORMAT.md, one
group per 223 data frames). A test in the writer's crate checks the same
numbers from the layout code.

| Setting | Format | 10 KB | 100 KB | 1 MB | 5 MB | 20 MB |
|---|---|---|---|---|---|---|
| fast | 1 | 1.1 s | 1.3 s | 3.6 s | 14.6 s | 57.3 s |
| fast | 2 | 1.4 s | 1.6 s | 3.9 s | 20.2 s | 57.6 s |
| balanced | 1 | 1.2 s | 2.1 s | 12.1 s | 57.4 s | 228.4 s |
| balanced | 2 | 1.5 s | 2.4 s | 17.8 s | 57.7 s | 235.1 s |
| safe | 1 | 3.5 s | 6.2 s | 36.4 s | 172.1 s | 685.1 s |
| safe | 2 | 4.4 s | 7.1 s | 53.3 s | 173.0 s | 705.2 s |
| max | 1 | 0.6 s | 0.7 s | 1.8 s | 7.3 s | 28.7 s |
| max | 2 | 0.7 s | 0.8 s | 1.9 s | 10.1 s | 28.8 s |

The difference is the header copy (9 frames times `hold`) and, from 2 to 4
groups of one stream (up to four more than format 1 needs, since 7 is the fewest
that is safe), 7 groups of parity where format 1 has 2 to 6. The table before the
change of the groups showed 16.0 s (5 MB, `fast`), 13.5 s (1 MB, `balanced`) and 40.5 s (1 MB,
`safe`); the rule before that (`e = min(D, r)` for the last superblock) cost 9.1 s for
100 KB at `fast`, 14.5 s for 1 MB and, at `safe`, 39.1 s and 66.1 s.

**Why the data stays in file order.** Round-robin interleaving puts adjacent
frames into different groups, which is what defeats bursts, and it does it
without moving a single data frame: logical order and physical order are the
same. A file is therefore a contiguous run of frames (one stretch of seconds in
the video), which is what reading one file needs (6). The price is that
repairing one frame needs `k - 1` others from its group, `D` frames apart, so
a repair reads a stretch of `D * k` frames instead of `k`.

**Volumes.** A volume is a run of body frames cut at a multiple of `hold` video
frames, so that no frame is shown across two files. The writer cuts every `L`
body frames: body frame `s` lies in volume `s / L` (integer division), `L`
the volume length in video frames divided by `hold`, at least 1. The frames
that follow the last body frame (the header copy) stay in the last volume.
A volume has its own leader (8) and carries its number in every header, from 0;
the program names the files `name.001.mp4`, `name.002.mp4` and so on and says
"volume 1" for the volume numbered 0, so that a sentence and a file name agree.
Volume `v` begins with the frame whose sequence is found by reading its first
body frame; no table is needed. Nothing else changes: groups and superblocks
run across the cut, so a lost volume costs what its frames cost.

How a reader takes volumes (the program does this, and `reference/decode2.py`
reads the same way):

1. It reads the first body frame of every video it is given. The stream id says
   which set a video belongs to; videos of more than one stream id are refused
   as a whole ("not volumes of one set"), since every encode makes a stream id
   of its own, even of the same files. A video in which no body frame can be
   read is set aside with a note and counts as a volume that is missing.
2. It puts the volumes in the order of their first sequence numbers, not of
   their names or of the order given (a note says when the two differ). Two
   videos with the same volume number or the same first sequence number are one
   volume given twice: the first is read, the second named in a note. The volume
   number is a hint: it names the gaps (below) and nothing else decides an order.
3. A volume number that is absent between two that are present, or below the
   first one present, is a volume that is missing. Volumes after the last one
   present cannot be told apart from a video whose end is cut: the last volume
   present has no final marker, and 7 applies ("the video has no end").
4. The frames are then those of one stream with a stretch missing. Sequence
   numbers in a missing volume are lost frames, repaired from their groups when
   the protection reaches, and otherwise named as lost: every file whose bytes lie
   in them is not written, and is named with "in volume N, which is missing"; every
   other file is given back whole. The table, at the end of the last volume, names
   all files, so `list` shows the files of a missing volume as well. One case is
   different: the encryption works in pieces of 64 KiB, and when the piece that
   holds the start of the table begins in the volume before the last and that
   volume is missing, the table cannot be read. The files before the loss still
   come back; the names of the ones in it are gone, and the program says that
   there may be more. A volume
   that is present but damaged is a loss like any other (7), named "lost at
   h:mm:ss of volume N".

The frame at video position `i` of a volume answers to the sequence numbers from
the first of that volume up to the first of the next volume present when the
numbers follow each other, and otherwise up to its own last body frame.

**Time.** Frame `s` is shown at `(lead + (s - first) * hold) / fps` seconds into
the volume that holds it, where `first` is the sequence of the volume's first
body frame and `lead` the length of its leader, which is not stored: the
reader decodes the first body frame it can find to learn `first` and where it
lies, and decodes the last to learn `T`. Between these two anchors the
sequence shown by video frame `i` is first estimated linearly. Measured on
re-encodes of one 1 329-frame video (hold 1): after a change from 30 to 25
fps the estimate is off by at most 2.2 frames (mean 1.0); after 30 to 15
fps by at most 3.0 frames (mean 1.5); at the same frame rate by 0. (A
change of frame rate also drops frames: see 7.)

A straight line is wrong after a cut (a piece taken out of the middle leaves
a jump in the sequence), with a variable frame rate, and after a removed
leader. So the line is only the first guess. **The reader finds a frame by
search:** it keeps the pairs (video frame, sequence) it has decoded, estimates
the video frame for the wanted sequence by interpolation between the nearest
pair before and the nearest pair after it (the first and the last body frame
are known from the probe), starts decoding a little before that place (12 video
frames and 3 times `hold`), and corrects by the sequence it reads: a frame
before the one wanted is followed forward for up to 150 video frames, a frame
after it becomes the new upper pair. The number of jumps is bounded (8 per
frame wanted); when the bound is reached the reader scans forward frame by
frame from the last frame known to lie before the wanted one, and a scan is
always correct, only slower. (An earlier text allowed 16 and a backward scan;
a backward scan is never needed, because the pair before the wanted frame
is always known.) `list` falls back to reading the video from the start
when the table cannot be read by this route (the full decode is the reference
answer); `--only` falls back the same way: it says on standard error that jumping
did not work and why, reads the whole video once, and writes only what was asked
for (a wrong key or a cancel does not fall back, it would fail the same). A video
whose container has no usable index or length (a damaged index, Matroska written
to a pipe) is therefore still read. A frame the search calls absent is
rebuilt from its group like any lost frame, so a wrong "absent" costs
reads, never bytes: what is written is authenticated by age. A sequence that is not in the video (a lost frame
or a hole) is recognised when the neighbours on both sides are found and
differ by more than one. Tested (`pellicula/tests`): a piece cut out of the
middle, 30 to 25 fps, and a removed leader; in each the wanted frames are
found and the output is byte-identical to the uncut video where nothing is
lost.

### Depth

`D` is chosen by the writer and is 1, 7, 11 or 13; **the default is 11**. A writer refuses any other value and a reader refuses a header that has one. Why 11, from
measurements (`research/format2/`; method in the README there):

* **Bursts of lost frames in real re-encodes are short.** Loss maps of
  re-encodes of a real format 1 video (1 329 frames, `fast`; 1 063 frames,
  `safe`) at bitrates around the cliff where frames start to fail: at 720p /
  15 Mbit/s 24.5 % of the frames are lost and the longest run is 5; at 1080p /
  9 Mbit/s 80 % are lost and the longest run is 49; above the cliff, 0 %.
  Loss is a cliff, not a slope: interleaving cannot rescue a video past
  about 12.5 % loss (`m / (k + m)`), and does not try to.
* **Even depths amplify.** Re-encoder losses repeat with the video's frame
  pattern (B-frames: positions mod 4 of one loss map were lost 29, 106, 0, 129
  times). Laying that pattern over groups of 255 frames, 9.9 % lost, the share
  of groups with more than `m = 32` frames lost is: D=1 2-4 %, D=2 42 %,
  D=4 31 %, D=6 19 %, D=8 11 %, D=12 12 %, but D=3, 5, 7, 9, 11, 13 3-4 %. A
  writer therefore uses no even depth, and none that shares a factor with the frame
  rates (2, 3, 5): of the depths up to 16 that leaves 1, 7, 11 and 13. The
  run-to-run spread of these shares is about 2 points. AV1
  (SVT-AV1, constant quality 63) lost every second frame (660 runs of length
  1 in 1 329); at any even depth those frames fall into the same groups.
* **Interleaving does help against runs.** The loss map of `fast` at 1080p /
  10 Mbit/s (15.3 % lost, runs up to 7) thinned to 9.2 % lost: D=1 26 % of the
  groups fail, D=5 0 %, D=11 2 %, D=16 0 %; thinned to 10.6 %: D=1 50 %, D=5
  8 %, D=11 11 %, D=16 5 %; at 12.3 % (m / (k + m) is 12.5 %) every depth
  fails in 34 to 67 % of the groups. The map of 720p / 15 Mbit/s at 9.8 %:
  D=1 11 %, D=7 4 %. Depth buys a margin of a few points of loss, not a
  different cliff.
* **Real cuts of a 1 329-frame video** (`fast`, re-encoded with ffmpeg): 3.4 s
  cut from the start: one hole of 102 frames; 7 s cut from the middle: one
  hole of 210 frames. Both are beyond a group at `D` = 1 (32 frames) and inside
  `D * m` for `D` of 7 or more (224).
* **Cuts.** A hole of `B` consecutive frames of a superblock costs every group
  at most `ceil(B/e)` frames, because the group of a position follows the round
  robin right through data and parity (4). It is therefore fully repaired when
  `B <= e * m`: `D * m` in every full superblock, `e * m` in the last (a test
  walks every hole of every size of last superblock, `layout2.rs`; an earlier
  order that restarted at group 0 for the parity frames lost this when `r` was
  no multiple of `e`, and a test of the reader found it). Losses elsewhere in the same groups
  (for example a re-encode that also drops frames) use up the same budget of
  `m` per group, and what is left over is what a cut may take. With no other loss in full superblocks: D=1 repairs 32 frames (1.1 s at 30 fps, hold 1), D=7 224
  (7.5 s), D=11 352 (11.7 s); 35 s at hold 3 (`safe`). One more frame than
  that and nearly every frame in the hole is lost (D=7, 225 frames: 15 % of
  the hole's data frames; 300 frames: 96 to 98 %), because the hole is one burst.
* **Price.** Repairing one frame reads `k - 1` frames `D` apart: up to
  `D * k` = 2 453 frames (82 s at 30 fps, hold 1) instead of `k`.

Writers SHOULD use 11, MAY use 1, 7 or 13, and MUST NOT use any other value.
Readers refuse any other value. The number of groups `e` of a superblock follows
the same reasoning (4): it is 1, below 7, or one of 7, 11, 13. A site that changes
the frame rate (60 to 30, 30 to 28, 25 to 24 and so on) drops frames at a regular
distance, and with `e` of 5 or 9 or 15 a distance of 10 or 15 falls into the
same group every time; `research`'s model of this (`groups-sim2`) found no change
of 24, 25, 30, 48, 50 or 60 fps to any rate above the spare that loses a group, at 200 to
6 000 data frames; the earlier rule lost groups at 300, 500, 800, 1 561 and 2 463
frames. The price is up to four groups more parity for streams of 2 to 6 groups.

### Memory

Reader: one superblock, `D * (k + m) * P` bytes: 37.5 MB at the default
(`D` = 11, `k + m` = 255, profile 4, `P` = 13 376); 9.4 MB at profile 8 and
1.9 MB at profile 16; at most 44.3 MB (`D` = 13). It reads the frames of a
superblock in order, repairs the groups that need it when the superblock is
complete (all its parity frames have come), writes the data and releases the
memory. Writer: it holds the data frames of the open superblock (at most
`D * k * P`, 37.5 MB at the default, profile 4) until it is closed, because how many
groups the last superblock has depends on whether the stream has a full superblock and
how many frames the last one holds (4), which the writer learns only at the end; the
data frames themselves are written as they are made. At the close it computes the parity
of the `e` groups the rule gives (`e * m * P`, at most 4.7 MB at the default) and lets
the frames go. Neither needs to know the length in advance.
(Format 1 held one group: 3.4 MB at the default; the extra memory is the price
of the depth.)

### Writer

The record of a file stands before its data and says `stored` and whether the
data is compressed, so the writer must know both before it writes the first
byte of the file. It does not hold the file in memory. It decides, per file,
by one of two ways: (a) compress once to count (the result is thrown away),
then compress again while writing (LZ4 is fast next to encoding frames), or
(b) for a large file, decide "raw" or "compressed" from a sample of its first
mebibyte and, when the sample says compressed, use way (a). Whichever it uses,
the bytes written must be exactly `stored` long. A file that changes between
the first pass and the second (length or content: the second pass produces a
different count, or reading ends early or late) ends the encode with a plain
error naming the file ("changed while being stored"), and no output is
published: the video is written under a temporary name in the destination
folder and renamed only when complete, and deleted after any error or
interruption it can observe.

A source of unknown length (a pipe, standard input) is first copied to a
temporary file in the destination folder, which is deleted after success and
after any error; from then on it is a file of known length.

Every limit of chapter 5 and 10 (entries, path bytes, extras, depth, sizes) is
checked on the list of entries **before** the first frame is encoded, so that a
refusal never comes after hours of work.

**Final superblock.** The parity frames of the last superblock carry FINAL and
`|S|`. When the last superblock is not full that is known when its data frames
are made, but when it is full (`r = Q`) the writer can only flag its parity if
it knows that no byte of `S` follows. It therefore writes the parity of a
full superblock only after it has either seen one more byte of `S` (a next
frame exists, no FINAL) or learned that `S` has ended (FINAL, with `|S|`). This
needs no extra pass: age's own encryptor already holds one chunk back until it
knows whether it is the last, so the writer keeps at most one chunk
(65 552 bytes) in hand. When the end of `S` falls exactly on the end of a full
superblock, `N = Q * j`, the superblock has `e = D` groups and the final
frames are its parity frames.

## 5. Inside the encryption

The age file holds, in this order, a head, records, the table of contents,
zeros, and a trailer; it is one age file whatever the recipients (an X25519,
hybrid or passphrase stanza), so everything below is authenticated by age and
nothing is stored in clear.

```
container = head record* toc zeros trailer
head      = "PLC2" 00 00 00 00 stream-id:8          16 bytes
record    = 01 path extra                           directory
          | 02 flags path extra size:u64 stored:u64 data      file; data is `stored` bytes
path      = length:u16 utf-8
extra     = length:u16 (type:u8 length:u16 value)*
flags     = bit 0: data is one LZ4 frame holding `size` bytes; else raw (stored = size); bits 1-7 zero
toc       = "PLT2" count:u32 entry*
entry     = type flags path extra size:u64 stored:u64 offset:u64     (24 bytes after the extra)
trailer   = "PLE2" toc-offset:u64 toc-length:u32               the last 16 bytes
```

An entry repeats a record: `type` and `flags` as in the record (directories:
`flags` 0, `size` and `stored` 0), `path` and `extra` byte for byte (a reader
checks that they are equal and refuses the video otherwise), and `offset` is where the record starts
(the type byte). Records follow the head without gaps, in the order of the
entries; the first offset is 16, each next offset is the previous one plus the
length of that record, and the end of the last record is `toc-offset`. The
zeros fill the container to the length that padding rounds up to (below). The
rules of FORMAT.md for paths, order of directories, names Windows refuses and
case-insensitive duplicates apply to entries and records alike.

Each file is compressed by itself: the writer tries LZ4 and stores the result
only when it is shorter than the file. A reader reads the head, checks that the
stream id equals the one in the frame headers, and reads no further than the
table says.

**Extras: file times and the executable bit.** A storage tool that forgets
when a photo or a document was made loses data, and the format cannot be
extended later without a new version, so every record and entry has an `extra`
after its path: a `u16` length of what follows, then items
`type:u8 length:u16 value`. Types stand in ascending order and none twice; the
whole `extra` is at most 4 KiB. A reader skips an item of an unknown type from
0 to 127 (it is a hint that a newer writer added) and refuses the video, with
"made by a newer Pellicula", on an unknown type from 128 to 255 (a writer sets
those when ignoring them would change what the file means). Defined:

| Type | Meaning | Value |
|---|---|---|
| 1 | modification time | 8 bytes, `i64` seconds since 1970-01-01 UTC (negative before 1970) |
| 2 | executable | empty (length 0), on files only |

An item of a defined type with another length, a type 2 on a directory, types
out of order or repeated, or an `extra` over 4 KiB make the container damaged.
`--no-times` leaves type 1 out of everything the writer makes. On restore a
reader sets the modification time (and the executable bit where the system has
one) after the contents are written. A time that cannot be set (before the
system's earliest time, after its latest, or a failure of the call) is clamped
to the nearest the system takes; a time or bit that still cannot be set is
skipped, and **a restore never fails because of a time or a bit**. Restore does
not set the access or creation time, the owner or other permissions, which the
format does not store.

**Padding.** The whole container is padded as format 1 pads the LZ4 stream: to
the next multiple of `2^(e-s)`, `e = floor(log2 L)`, `s = floor(log2 e)+1`,
`L` the length with the trailer. At most 12 % is added. A reader MUST refuse
nonzero padding.

**The trailer never straddles two chunks.** A reader opens the last age chunk
and takes the trailer from its last 16 bytes (6). That is only right if the
last chunk holds at least 16 bytes of plaintext. The padding rule makes sure:
for a container of length `L` the padded length is a multiple of `2^(e-s)`,
`e = floor(log2 L)`, `s = floor(log2 e) + 1`. If `L` is at most 65 536 the
container is one chunk and holds all of it. If `L` is more than 65 536 then
`e` is at least 16, `s` at least 5, and the padded length is a multiple of
`2^11` = 2 048 (a larger `e` gives a larger power); the last chunk then holds
`L' mod 65 536`, or 65 536 when that is 0, bytes, which is a multiple of 2 048
and so at least 2 048. A padded length that rounds up across a power of two is a
multiple of 2 048 as well. Tested for every length from 1 to 2^26 in the writer
and, because a reader must not rely on the writer, **a reader refuses a
container whose last chunk is shorter than 16 bytes** as damaged (no conforming
writer makes one). If it could happen, the rule would be to read two chunks;
it cannot, so none is read.

**Bound to the data.** The table is in the same age file as the data. Chunk
`i` of an age file is sealed under a key derived from the file key and a
nonce, with `i` and a final-chunk flag in the nonce; a table from another
video fails to open, as does a chunk moved to another place. Nothing needs to
be added for the two to be inseparable. The table is also checked against the
records it describes (below).

**What the size reveals.** Neither the table's length nor the number of files
is visible: the age file shows its padded length and nothing inside it. The
padded length gives the size of the data to within 12 % (the same as format 1).

**Without the table.** The table is a convenience: the records are complete
without it. A reader that cannot read it (the end of the video is cut or
damaged beyond repair) walks the records from the head: each record starts
where the previous one ended. It stops at the first record that cannot be read
and reports every file that was complete up to there (7).

**Limits** (all checked before allocating, and by the writer before it
encodes): `count` at most 1 048 576; each `extra` at most 4 KiB; the path bytes
plus the `extra` bytes (with their 2-byte lengths) of all entries together at
most 128 MiB; `toc-length` equal to
`4 + 4 + (sum of 30 + path length + extra bytes over the entries)` and so at
most `8 + 30 * count + 128 MiB`, with the zeros and trailer after it; `stored`
at most the bytes left before the table; a file expands at most 255 times;
nonzero reserved bytes are refused. A reader reads the table **as a stream**,
chunk by chunk, checking each entry against the limits and against the
record of the previous entry, and never allocates by `count` or `toc-length`:
memory is the entries it keeps (paths it needs for a list or a restore), and a
hostile table that claims more than the limits allow is refused after the first
entry that breaks one.

## 6. Reading one file

age's payload is cut into chunks of 65 536 bytes of plaintext, each sealed to
65 552 bytes, after a header (`H` bytes; about 1 630 for a hybrid recipient,
168 for X25519, 150 for a passphrase) and a 16-byte nonce. The age file is cut
into frames of `P` bytes. Chunk `c` is the ciphertext range
`[H + 16 + 65 552c, H + 16 + 65 552(c+1))` and lies in data frames
`floor(a / P) .. floor((b - 1) / P)`; a chunk spans 5 or 6 frames at
profile 4 and 20 or 21 at profile 8.

1. **Header.** Frames from sequence 0 until the age header ends (one frame
   at profile 4 or 8, three at profile 16 for a hybrid header; at most 64 KiB
   is accepted). The recipient
   opens it, giving the file key and so the payload key.
2. **End.** The last frame of the video (kind 2, FINAL) gives `|S|`, hence `N`,
   `T` and `L`, the container's length (`|S| - H - 16` less 16 bytes per
   chunk); any other FINAL frame will do, and the video's last `m * e + 9`
   frames hold them all.
3. **Trailer.** The last chunk, opened as the final chunk, ends with the trailer:
   `toc-offset`, `toc-length`. Opening it also proves the stream was not cut. It holds at least 16 bytes of plaintext (5, trailer).
4. **Table.** The chunks that hold `[toc-offset, toc-offset + toc-length)`.
5. **File.** The chunks that hold the record. The record header must equal the
   entry; the data is LZ4-decoded if flagged.
6. **Repair.** A frame that fails its check is rebuilt from its group: the reader
   fetches the other frames of the group until it has `k` (data frames first),
   `D` frames apart. This is the only case in which it reads more than the
   steps above.

**When a file is whole.** Neither the table nor the records hold a hash of a
file's content, and none is needed: a file is whole when every age chunk that
holds its record opened (each chunk carries its own authentication, bound to
its place), the record equals the table's entry, and the data came out at
exactly `size` bytes (for LZ4, the frame decoded to exactly `size`). A reader
writes a file under its name only then. The same holds for `--only`, for a
read after repair and for the walk of 7: there is no weaker way to a file.

**Measured** with the program (`decode --only`, `list`; frames counted are the
video frames handed over by FFmpeg, not the frames it decodes before a key
frame): a 1 881-frame video of 8 files (1.27 MB, `safe`, `k` 10, `m` 6, `D`
3): `list` and a file of 1 byte or 2 000 bytes 297 frames (15.8 %), a file of
65 536 bytes 440, one of 400 000 bytes 1 017, everything 1 881. The 297 are a
cost of every read, not of the size: the probe of the first and last frames,
the age header, the last chunk that holds the trailer (20 frames at 3 video
frames each) and the table. In the test suite a smaller video of 776 to
1 113 frames shows the same 297 to 344.

**The expected share** (`research/format2/frames_to_read.py`, from the layout
above, not from a finished writer): a 1 MB file in the middle of a 1 GB payload
holding 1 000 files (table 83 020 bytes, each entry with a modification time), hybrid age header (1 700 bytes),
profile 4, `D` = 11:

| What | Frames |
|---|---|
| age header and nonce | 1 |
| last chunk (trailer) | 5 |
| table of contents | 10 |
| the file: 16 chunks of 65 552 bytes | 79 |
| **total** | **90 of 85 692** (74 780 data and 10 912 parity), **0.105 %** |

At profile 8 (`balanced`, `safe`) the same file reads 352 of 342 682 frames
(0.103 %); in a 10 GB payload the share is 0.011 %. A repair adds `k - 1` =
222 frames at 11 frames' distance for each group that has a lost frame
(+0.26 % each; the frames lie in a stretch of up to 82 s). The share in video
bytes is larger than in frames, because a video decoder starts at a keyframe:
on a 95 MB test video (1 329 frames, 72 kB per frame) the bytes that must
be fetched to decode 90 consecutive frames, counted from the sample table
(`ranges/sample_cost.py`), are 14.8 MB on average (15.5 % of that file) with
the 7 keyframes ffmpeg chose, and 6.8 MB (7.9 %) with a keyframe every 30
frames, against 6.5 MB for the 90 frames themselves; decoding 2 frames
costs 8.5 MB and 1.1 MB. Applied to the 1 GB payload, whose video is about
6 GB (1 GB x 72 kB / 13 376 B), the 1 MB file costs 6.8 to 14.8 MB:
0.11 % to 0.24 % of the video, plus the sample table (7 to 13 bytes per
frame in the test video: 0.6 to 1.1 MB for 85 692 frames, fetched once). The writer
therefore sets a keyframe interval (FFmpeg's `-g`, in video frames): **60 at
`fast`, `balanced` and `max` (hold 1), 120 at `safe` (hold 3)**; FFmpeg's own
default is 250. How the numbers were chosen (`keyint/run.sh`, the video
frames of three test videos of 98, 14 and 16 MB encoded again with x264
`veryfast`, crf 12): against 250, an interval of 60 costs `fast` +1.6 % in
size, `balanced` +2.9 % and `safe` +6.8 %; 30 costs 3.1, 7.4 and 15.4 %; at
`safe` 120 costs +1.8 % and 90 +3.2 %. Measured once more with the real
writer (`kw/run.sh`: a 5 MB random file, the video the writer made against
the same frames re-encoded with FFmpeg's default of 250): `fast` (488 frames)
-0.1 %, `balanced` (1764 frames) +2.8 %, `safe` (5292 frames, interval 120)
+1.7 %. The rule was to take the shortest
interval that costs at most 3 %, which gives 60 for the first two and 120 for
`safe`. A video written with this setting is no different to a reader: it is
a hint of the writer, not a part of the format.

**Hosts and containers.** A reader needs random access to the bytes of the file. Measured with a
local HTTP server that supports `Range` (127.0.0.1) and `ffmpeg -ss T -i URL`
decoding 2 seconds of a 95 MB video: mp4 with the sample table first, mp4 with
it last, fragmented mp4 and Matroska all worked and read 7 to 24 MB, the
differences being keyframe spacing and read-ahead (`ranges/run.py`); with a
keyframe every 30 frames 7 MB. ffmpeg's own demuxer reads more than the sample
table says it needs (6.8 MB against 1.1 MB for 2 frames); a reader that
fetches the byte ranges of the samples itself reads what the counts above say.
That an arbitrary host serves ranges was not tested: plain web servers, object
stores that speak the S3 protocol and cloud drives that serve the original file
document range requests; video sites re-encode what is uploaded and serve their
own copy, so a partial read of the original bytes is not available there and
a whole-file download is the only route. In that case the reader reads
everything and the saving is only in what it decrypts.

## 7. Damage

A frame is lost when its body cannot be repaired. Lost frames cost what the
protection cannot rebuild: a group fails only when more than `m` of its frames
are lost, and then only those frames are gone (the rest of the group is
intact). A lost data frame loses the age chunk it lies in (at most 65 552
bytes, 5 to 6 frames at profile 4), and so the files whose records touch that
chunk, and no others. The table says which: entry `i` occupies
`[offset_i, offset_(i+1))`, chunk `c` holds `[65 536c, 65 536(c+1))` of the
container, and data frame `n` holds `[nP, (n+1)P)` of the age file.

Position in time follows from the sequence (4, Time). `verify --map` prints
runs of lost frames as `start-end` in `h:mm:ss` and, with the key, the files.
A video with no final marker is reported as "the video has no end ... The
data can be read up to 0:41:20", with the files that were whole, the file the
data stops in (not written) and a statement that what lies after cannot be
named. Rates, for orientation: a second of video holds 351 KB of data at `fast`
(profile 4, 30 fps, hold 1), 88 KB at `balanced` and 29 KB at `safe` (profile 8,
hold 3), after the 12.5 % of parity (`k = 223`, `m = 32`).

| Damage | What is lost |
|---|---|
| frames lost, at most `m` in each group (a re-encode at or above the cliff; a cut of up to `D * m` = 352 frames inside full superblocks, `e * m` in the last superblock; losses of another kind in the same groups use up the same budget) | nothing; 11.7 s at `fast`, 35 s at `safe` |
| a hole of `T` seconds past that | the data of the hole: `T` x 351 KB at `fast` (10 s = 3.5 MB), `T` x 29 KB at `safe`; the age chunks (65 552 bytes, 5 or 6 frames, 0.2 s at `fast`) that touch it and so the files whose bytes lie there, all others open |
| the start of the video cut by more than `D * m` frames | the data frames cut; the header copy (4) gives the key, every later chunk opens |
| the end of the video cut | the final marker is gone and so is the table: the reader walks the records from the head and writes every file that is whole, exactly, under its name; the file the data stops in is not written; it says "the video has no end" and where the data can be read up to. The walk reads superblock by superblock: a superblock followed by a later frame is known to be full and is repaired from its parity; the last superblock seen has no parity yet, so its first lost data frame ends the walk. It also ends at the first data frame that cannot be rebuilt, and then the files after that cannot be named, even if their frames are there, because only the table says where a record starts without the records before it. Exit status 1 |
| a flipped or damaged frame | its CRC fails, the frame counts as lost and is rebuilt |
| a re-encode below the cliff | everything; the cliff is steep (24.5 % lost at 15 Mbit/s, 0 % at 21 Mbit/s on 720p) |
| a change of frame rate at hold 1 | 16.6 % of the frames at 30 to 25 fps, 49.8 % at 30 to 15: past the 12.5 % limit, the file is lost. At hold 3 (`safe`) each frame is shown three times and the same change keeps every frame (not measured at hold 3 here) |

`verify --map` reads every frame of the video once, in order, and prints a
line for each run of lost frames (at most 40, then a count): the time as
`h:mm:ss`, the number of frames, and whether the run was rebuilt from the other
frames of its groups or holds data frames that no group can give back. The
time of a lost frame is taken from the video frames where its neighbours in
the sequence were seen (not from the straight line of 4, which a cut breaks),
so it stands where the hole is in the video that was read, whatever
happened to the frame rate. When data frames cannot be rebuilt it says which
bytes of the age file they held and, if a key is given, which files have a
record in an age chunk that those bytes touch ("files hit"); the first
data frames count as rebuilt when the header copy can supply them. What it
says about files comes from the table and the records, which it reads through
the repaired stream, never from the damaged frames, and if the table itself
is in the lost part it says that it cannot name the files. Exit status 1 when
anything cannot be rebuilt. Tested: the files `decode --only` refuses on a
video with a hole beyond repair are exactly the files the map names, and
every other file comes back byte for byte.

**What `decode` gives back when frames are lost beyond repair.** Every file
that is whole (6) is written under its name, whatever happened to the others;
a file whose data is lost is not written, not even in part. A file is written
into a scratch folder beside the destination (never into it, so no name in the
video can meet it) and moved to its name when it is whole. Each damaged file is
named on standard error with its size and the time of the loss in the video
(`damaged, not written: PATH (N bytes, lost at h:mm:ss of the video)`); the
last line says "not everything came back" and the exit status is 1. A partial
result never ends with the line of a complete one. If no file at all can be
given back no folder is made. The same holds for `--only`: the files asked
for that are whole are written, the others named. When the table is in the
lost part, `decode` walks the records from the head through the seekable stream:
a record's head says where the next one starts, so a file whose data is lost is
stepped over and the walk goes on after it; a loss inside a record's head ends
the walk (where the next one starts is not known), which the last line says
("more cannot be named"). A video whose end is missing still stops at the first
data frame that cannot be rebuilt (above); going on after the hole there is not
done.

## 8. Leader

A volume MAY begin with a leader for people, and SHOULD. `--no-leader` omits it.
It has three parts, none of them encrypted or holding anything about the
files: three cards, which are pictures and no frames of the stream, and the
description, which is frames of kind 1.

**The cards.** Three still pictures, 1920x1080, black text (grey level 16) on light
grey (235), bold monospaced, shown 5, 10 and 10 seconds (150, 300 and 300 frames at
30 fps; together `CARDS_SECONDS` = 25 s, and a reader may rely on that number
only as a first guess, see below). The program's version number is the only part
that may change, and `READER_VERSION` is a constant of the format ("0.7": the
first release that reads format 2), not the version of the crate that wrote the
video. The wording of the first card:

```
PELLICULA
Encrypted files are stored in this film.
It is data, not a film to watch.
Format 2. Do not edit or re-compress it.

To get the files back you need
Pellicula 0.7 or newer and your key:
  pellicula decode FILE.mp4 FOLDER

pellicula.nhaajt.com
github.com/nhxzjt/pellicula

Next: how to read it.
```

The second and the third card have the title `HOW TO READ IT` in the same
large letters and tell a person who has no program how to get the text out of
the pictures that follow, in two parts. Part 1: scale the film to 1920x1080
and keep the grey; how long the cards last and how many pictures follow
(`2k`: the data and the parity frames of the description, see below), which
half carries the text, the border to skip (24 pixels at the top and the
bottom, which is the header band of chapter 3) and the squares of 16x16 pixels,
bright 1 and dark 0. Part 2: eight squares make a byte, how the bytes of a
picture are cut into codewords (rows of 3, the first 223 of each column), the
4 bytes of check to drop, and that the text ends at the line `END`. What the
cards leave out (the Reed-Solomon repair, the header band, the order of the
pictures when some are lost) is in the text itself. They were mended after two
tests, each by a reader program written by someone who had only the video (re-encoded to 720p at 1.5
Mbit/s), the cards as pictures and the passphrase. With the first two cards
the first reader had to guess the scale (1280x720 gives cells of 10.67
pixels), where the pictures start, that one picture holds three codewords and
that half of the pictures are repair; one line of the text had the trailer
fields in the wrong order. After the mends the second reader got all 3 files
back (9 535 bytes, hashes equal to the originals) and still had to find the
third card in the film itself, to guess the bright/dark threshold, the
check (CRC-32C), the repeat of a picture to read and the 8 spare pixel rows
at the bottom of the body; these are named in the cards now or were found in
the text. Not exercised by it: repair of a lost picture in its own reader, groups
with `D` > 1 and the header copy.

Body text is 64 px tall (title 130 px). Legibility was measured by running an
OCR engine over frames of the first card after re-encoding (`leader/`): every
word was read after 720p at 1.5 Mbit/s two-pass twice, after 720p at 0.5
Mbit/s, and after 480p at 0.4 Mbit/s; after 360p at 0.25 Mbit/s 87 to 96 %
of the words were read, and after VP9 at 720p, constant quality 50, 96 to 100 %.
The type size was not compared with smaller sizes. The cards 2 and 3 were looked
at by eye after 720p at 1.5 Mbit/s and read without trouble. 5 and 10 seconds
are long enough to pause and read, and short enough not to matter; these
lengths are a choice, not a measurement.

**The description.** Right after the cards come frames of kind 1, in
profile 16, stream id all zero, shown `hold` = 3 video frames each, one group
(`D` = 1) with `m = k = ceil(len / 665)` frames (so half of them may be lost),
every frame FINAL with `len` as the stream length, `sequence` from 0, data
frames first and then parity. The stream is the format card: a plain UTF-8 text
of at most 64 KiB that states, for a person with a computer and no Pellicula,
how to read format 2: the header layout, the Reed-Solomon parameters, the frame
picture, the grouping, the age file and the container grammar of this document
in condensed form. It is the same bytes for every video of a given revision: no
stream id, size, date or name goes into it. The text of this revision has 13 118 bytes:
20 + 20 frames, 4 s.

The last picture of the description is shown longer, so that the description as a whole lasts
250 video frames (8.3 s at 30 fps; 120 of them are the 40 pictures, the rest is the last picture
held on). A re-encode with x264 puts a key frame every 250 frames unless told otherwise and
one where the cards change to the description, so its next key frame is the first body frame.
A body that does not begin on a key frame came out with 40 % of its frames unreadable at
720p and 7 Mbit/s, one that does came out whole (`docs/PROOFS.md`, B1). It is a help for that
encoder, not a promise for every encoder; a reader does not depend on it.

Measured with a 25 782-byte text (39 + 39 frames, 7.8 s): all of it
was read after 720p at 800 and 900 kbit/s and at 1.0, 1.5 and 2.5 Mbit/s, and
after 480p at 700 kbit/s; it was not read after 720p at 700 kbit/s or 480p at
500 kbit/s (with hold 2 not below 1.0 Mbit/s: hold 3 is needed).

**What a reader does with it.** Nothing: frames of kind 1 are skipped, the
cards are no frames at all (no header). A reader never prints or interprets the
text; a test compares it to the hash of the revision it knows, so that a
video cannot show anything to a user through the program. **How old readers
skip it:** 0.6.x reads headers of version 1 only. Frames of version 2 with
valid parity (profiles 16, 8 and 4) were handed to the real version 1 modem:
all were "no frame" and the control frames of version 1 were read
(`f2/check_v2_skipped.py`).

**Finding the first body frame without reading the leader.** The leader must
not cost a reader that jumps (`list`, `--only`) the frames it holds (1 000 at 30 fps with the text of this
revision: 750 of the cards and 250 of the description). A reader finds the start of the body
this way, and each step may be wrong without any harm, because a frame that
was passed over wrongly is found by the search of chapter 6 or rebuilt from its
group:

1. Look at 4 video frames at the start. If a header of kind 0 or 2 can be read
   in them, the body starts there (no leader, or a cut one): read on from the start.
2. Otherwise look at 4 frames at `CARDS_SECONDS` (25 s). A frame of kind 1 gives
   `k`, `m`, its sequence and `hold`: at least `(k + m - sequence - 1) * hold`
   video frames of the description are still to come, so the next place to
   look is that far on. Where starting a decoder costs more than decoding a few hundred
   frames, reading on from there to the first frame of kind 0 is faster (Pellicula does so,
   and then starts again a fraction of a second before that frame, which gives its time also
   where the frame rate changes). A frame of kind 0 or 2 is an upper bound for the start
   of the body, and the next place to look lies halfway between the last place
   known to hold none and it. Frames without a readable header (the cards, or
   damage) move the lower bound up. At most 40 such steps; with no upper bound
   within the video the reader goes back to reading from the first frame.
3. When the bounds are one second apart, read through from the lower bound to
   the first frame of kind 0: its video frame number (the lower bound's number plus those
   read) and its sequence are the first anchor of the search of chapter 6.

A reader that does not do this reads the whole leader (hundreds of frames of
pictures) every time it starts, and is correct all the same. A video whose
cards were cut short, or cut off with the description, is found the same way.

**What the leader costs.** Measured with the program (safe setting, depth 3,
groups 10 + 6; `ld/run.sh`, other jobs ran on the same PC, so the seconds are
indications): a 458 KB album of three files made a video of 3 801 623 bytes
without the leader and 4 944 926 bytes with it (+1.14 MB), encoding took 3.4 s
against 5.1 s; a full `decode` read 1 635 video frames against 738 (the leader is
read whole there). `list` and `decode --only` read the description once: 309
video frames against 114 for the small album of the tests. A 20 MB file made 114.9 MB without the leader and 115.7 MB
with a 15-second version of the cards (+0.8 MB). The cost in bytes is about a megabyte whatever the size: the stills cost
little, the 38 pictures of the description are noise.

**Reveals nothing:** the cards and the text are the same in every video; they
say that the video is Pellicula's, which the noise pattern says as well. A
volume repeats the leader so that any volume can be understood alone.

## 9. Duplicate data

Left out of format 2: no block-level deduplication (FastCDC with BLAKE3
hashes), no chaining of a video to earlier ones. Measured with the container
as it will be (each file alone, LZ4), the saving of 64 KiB content-defined
chunks against whole-file deduplication (`dedup/dedup.py`):

| Collection | Whole files | CDC 64 KiB |
|---|---|---|
| a registry of crate sources, several versions of the same crates (a favourable case), 105 MB | 19.0 % | 24.0 % |
| a folder of design documents | 0 % | about 0 % |
| the Windows fonts folder | 0 % | 0 % |
| a Python installation | 1.3 % | -0.3 % |

The only collection that gains is one that holds many versions of the same
text, and even there the extra over whole-file deduplication is 5 points.
Chunk references would make a file's bytes depend on other chunks, which
breaks "any file from its own frames" and widens a lost chunk into every file
that shares it; chaining to earlier videos would make a video useless without
the others, against the point of independent volumes and of a reader holding
one file. BLAKE3 would add nothing: age already authenticates every byte. A
writer that wants to save space compresses (LZ4 per file) and, if the owner
asks, stores one copy of byte-identical files, which needs no format change
(two entries with the same data and a shared record are not expressible today;
until it is, identical files are simply stored twice).

## 10. What an attacker can do

A video is untrusted input. A reader enforces these limits **before** it
allocates or loops, treats a violation as "not a Pellicula stream" or "damaged",
and never as a crash; the parser has a fuzz target and the limits are tested.

| Field or structure | An attacker can | The reader |
|---|---|---|
| `version` | claim a future format | stops with the message of 2; guesses nothing |
| `flags`, `kind` | set unknown bits | refuses the stream (low half), ignores (high half) |
| `k`, `m`, `D` | ask for a huge group or superblock | `k + m` at most 255, `D` 1, 7, 11 or 13: at most 44.3 MB, set from the first accepted frame and checked on every later frame |
| `sequence` | repeat, skip or jump | a frame whose sequence disagrees with the layout is counted foreign; nothing is allocated by value of the sequence |
| `hold`, `volume` | lie | only labels the time and the volume; a wrong value costs a probe |
| stream length (u40) | claim up to 1 TiB | never allocated; checked against `ceil(len / P)`, `T` and the sequences of the FINAL frames; the decoder stops at the end of the video with "the video ends before the data does" |
| different stream ids / versions mixed in one file | dilute or splice | the first accepted body frame decides; the rest are foreign |
| age header | very long header | at most 64 KiB; age's own limits for stanzas |
| TOC `count`, path lengths, sizes, offsets | claim 2^32 entries, long paths, overlaps, offsets beyond the container | at most 1 048 576 entries, path bytes plus extras at most 128 MiB (read as a stream), `toc-length` equal to the computed length, each `extra` at most 4 KiB, record equal to entry, offsets contiguous and ending at `toc-offset`, `stored` at most the bytes left, a file expands at most 255 times, reserved bytes zero |
| LZ4 frame | bomb | decoded size must equal `size`; stops at `size` bytes |
| zero padding | hide data | must be zero |
| the leader | show text through the program | never printed or interpreted, only compared with a hash |
| frame content | change a table or a record in a given video | cannot unnoticed: the table is inside the encrypted, authenticated age stream (a new video of their own, they can make, if they know the recipient's public key) |

The table and records are inside the age stream. What this gives: nobody can
change, truncate, reorder or mix parts of a given video unnoticed (every chunk
is authenticated and bound to its place and to the final chunk), and nobody
without the key can read it. What it does not give: **Pellicula does not prove
who made a video.** With a public-key recipient everybody who knows the public
key can make a whole new video that opens; only a passphrase or a private
recipient identity limits who can write. Someone with a key is trusted as far
as age's own model goes. An attacker who can write a
video cannot make the reader read outside the destination folder: the path
rules of FORMAT.md (no `..`, no absolute paths, no device names, no reserved
Windows names, no case-insensitive duplicates) apply to entries and to records.

## 11. Test vectors

`research/format2/vectors.json` holds them (and the seconds table of chapter 4); `research/format2/model.py`
(about 250 lines of Python) produces them and draws frames that the
version 1 modem reads (checked for profiles 4, 8 and 16 with the real decoder).
Some, so that the layout is checkable from here:

1. **Header** (profile 8, stream id `0102030405060708`, sequence 300, `k` 223,
   `m` 32, `D` 7, flags 01, hold 1, volume 0, stream length 123 456 789):
   bytes 0 to 27 are
   `504c 02 08 0102030405060708 0000012c df 20 07 01 01 0000 00075bcd15`,
   then CRC-32C `f0df1cd0`, then 32 parity bytes
   `206bef96ffc67245e010c07872ec5b5ed6253901e54476ee51c8ecc723698cc5`.
2. **Reed-Solomon**: 32 data bytes `00 01 .. 1f` give 32 parity bytes
   `f5709581 6f287272 8e21354b c5470fa6 e675cbed 02267309 1964a0bd e3fb0bb4`;
   the 9 bytes `313233343536373839` with 4 parity bytes give `6567c5f6`.
3. **Group parity** (`m` = 2): frames `01020304`, `05060708`, `fafbfcfd` give
   `071c1d1e` and `f9e3e5ef`.
4. **Frame order** for 25 data frames, `k` = 3, `m` = 2, `D` = 7, `P` = 4:
   `d0 .. d20 p(0,g0,r0) .. p(0,g6,r0) p(0,g0,r1) .. p(0,g6,r1)` (superblock 0: 21 data
   frames, 7 groups, 14 parity frames), then `d21 .. d24 p(1,g0,r0) p(1,g1,r0) p(1,g2,r0)
   p(1,g3,r0) p(1,g0,r1) .. p(1,g3,r1)` (superblock 1: 4 data frames, `r` below 7, so
   `e` = 4; the first parity frame, position 4, belongs to group 4 mod 4 = 0); group 0 of
   superblock 0 is `d0 d7 d14`, group 1 is `d1 d8 d15`; each group of superblock 1 has
   one data frame. Total 47 body frames.
4b. **Depth 11, small streams** (`vectors.json`, `layout_d11`): `k` = 3, `m` = 2,
   `D` = 11, so `Q` = 33. `N` = 10 (`N < Q`, `c` = 4): 7 groups, 24 frames;
   `N` = 4 (`r < 7`): 4 groups, 12 frames; `N` = 33: 11 groups, 55 frames;
   `N` = 34: 11 groups, then 1 group of 1 frame (3 frames), 58 in all;
   `N` = 43 = `Q + D - 1`: 11 groups, then 7 groups, 79 frames;
   `N` = 44: 11 and 11, 88 frames; `N` = 70: 11, 11, 4 groups, 122 frames.
5. **Container**: a 704-byte plaintext with a directory (with a time), three
   files (one empty, one with a time, one with a negative time and the
   executable bit) and the table at offset 485, length 196, trailer
   `504c453200000000000001e5000000c4`.
6. **age**: a passphrase file around that container, and one whose
   plaintext is two chunks (70 000-byte file): chunk offsets, nonce counters,
   the final-chunk flag and the plaintext hash, so that an independent
   reader can open chunk 1 without opening chunk 0.

Not yet vectors, because no writer exists: a whole video (needs the encoder),
a leader, a repaired superblock. The first writer must produce them and the
Python reader must decode them before the format is called final.

## 12. Left out on purpose

No deduplication, no chaining (9). No second copy of the table (the records
make it unneeded and a writer cannot patch the start; 5). No per-file keys or
per-file passwords, no signatures, no permissions, owner, access or creation times beyond the modification time and the executable bit of 5. No compression other than LZ4. No audio, subtitles or
chapters. No variable frame payload and no new profile. No streaming of the
table to the front. No promise to survive a re-encode below the cliff, or a
change of frame rate at hold 1 (7). The prototype of a reader and writer is not part of this document.
