# Threat model

Pellicula turns files into a video that survives lossy re-encoding, and turns
such a video back into the files. It also cuts files over several places, so
that some may be lost. This document states what the tool
protects, against whom, and what it deliberately does not attempt.

## What is protected

| Asset | Property |
|---|---|
| File contents | Confidentiality, integrity |
| File names, sizes, directory layout, timestamps | Confidentiality, integrity |
| Keys and passphrases | Confidentiality |
| Files cut over several places | Fewer shares than are needed show no contents, names or key; any set that is large enough gives everything back |
| The machine running the decoder | Not compromised by a hostile video |

## Who we defend against

**A1. Anyone who can watch the video.** The hosting service, its staff, and
anyone holding the link see every frame. They must learn nothing beyond the
approximate total size and the fact that the video was made by this tool.

**A2. Anyone who can change or replace the video.** They may flip bits, cut,
reorder, duplicate or splice frames, or substitute a video of their own. The
decoder must either produce the exact original bytes or fail with an error.
It must never leave partial or unauthenticated output at the destination.

**A3. Anyone who can hand the user a crafted video or archive.** Decoding is
parsing untrusted input end to end: container, video bitstream, frame
headers, error-correction data, compressed data, archive entries. None of
these may lead to memory corruption, unbounded memory or disk use, or a file
written outside the chosen output directory.

**A4. The supply chain.** A compromised dependency, CI action or release
artifact.

**A5. Whoever holds or finds some of the shares.** A cloud provider, a thief
with one USB drive, a friend who keeps one. They must learn nothing from fewer
shares than are needed, and must not be able to make a wrong file.

## How each is addressed

| Threat | Measure |
|---|---|
| A1 reads content or metadata | Everything, including file names and sizes, is encrypted before any error correction or framing. No home-made cryptography: the encryption layer is the age format. The length is padded before encryption. |
| A1 collects the video now and decrypts it later (a quantum computer) | New keys are hybrid: the file key is wrapped with ML-KEM-768 and X25519 together (age `mlkem768x25519`), so recovering it needs breaking both. Videos on public hosts are exactly the data this attack collects. Classic X25519 keys and videos made with them still open, but only a hybrid or passphrase video has this protection; age refuses to lock one file to both kinds, so a classic key cannot be added to weaken a hybrid video. A passphrase (scrypt) is symmetric: Grover's search halves its strength, so use a long one. |
| A2 alters data | Authenticated encryption per chunk; chunk order and the end of the stream are authenticated, so truncation and reordering are detected. |
| A2 causes partial output | Output is written next to the destination and moved into place only after the last chunk authenticates and the archive ends cleanly. |
| A2 or A3 forges frame headers | Headers are outside the encryption and are treated as hints. A forged header can make decoding fail, never succeed with wrong data. |
| A2 makes a new video for a public-key recipient | Not prevented. Everyone who knows a public key can make a whole new video that opens with the matching private key. Pellicula does not prove who made a video. What holds: nobody can change, truncate, reorder or mix parts of a given video unnoticed, and nobody without the key can read it. |
| A3 exploits the parsers | All parsing code is safe Rust (`unsafe` is forbidden in every crate but `pellicula-winbox`, which only starts a confined process) and lengths are bounded before allocation. The header, frame body (with and without trust hints), Reed-Solomon decoder and archive extractor are fuzzed on every push; the stream decoder is covered by property and end-to-end tests. |
| A3 exploits the video decoder | FFmpeg runs as a separate process, is given paths that cannot be read as options or URLs, and may open only local files, three container families (MP4/MOV, Matroska/WebM, MPEG-TS) and five video codecs. On Linux, macOS and Windows it is also confined by the operating system (see below). |
| A3 makes the passphrase check expensive | The scrypt cost read from a video is capped (2^22: at most 4 GiB of memory and some seconds). A video locked on a fast PC uses 2^20, which is 1 GiB for whoever opens it with the passphrase; a key file needs none of this. |
| A3 decompression bomb | LZ4 cannot expand by more than about 255 times. `decode` writes at most the free space of the folder it writes into (less 64 MB) unless `--max-size` says otherwise, refuses archives of more than 500,000 entries or 64 MB of names, and refuses a path that would be too long to open later. |
| A3 archive path tricks | The archive format has no links or absolute paths. Extraction goes into a directory that must not exist, refuses unsafe names, never overwrites, and never writes through a directory it did not create. |
| A4 dependency compromise | Few dependencies, lock file enforced, advisory and licence checks on every push and daily, CI actions pinned by commit, releases with checksums and a bill of materials. |
| A5 reads a share | A share holds a block of an age file and, for an archive without a password, one Shamir share of its key. With fewer than K shares every key is equally likely (a test counts this for every value), and the age file cannot be opened. What shows: the size, the day, K and N, and that it is a Pellicula share. Whoever holds K shares of an archive without a password can open it: that is its purpose, and both programs say so when it is made. |
| A5 changes a share | Every block is compared with a SHA-256 that all shares carry. A share that lies about its own sums is outvoted by K others that agree. What gets through is stopped by the authentication of age and by the SHA-256 of every file: a wrong file is never given back. |
| Key exposure | Secrets are never accepted as command-line arguments or environment variables and never logged. Key files are written under a temporary name readable by the user alone (mode 0600; on Windows the access list is cut to the user), and the key and its `.pub` file appear together or not at all; they are never overwritten. `keygen --passphrase` locks the key file with a passphrase (an age file; the `age` tool opens it too). |

## Confinement of FFmpeg

| System | Mechanism | FFmpeg can | FFmpeg cannot |
|---|---|---|---|
| Linux 5.13+ | Landlock, applied by a helper just before it becomes FFmpeg | read system directories and the input video; overwrite the one output file | read anything else (home directories, keys, other videos); create, delete or change other files; open TCP connections (Linux 6.7+); signal or connect to processes outside (Linux 6.12+) |
| macOS | `sandbox-exec` profile | read outside `/Users` and the input video; overwrite the one output file | read file contents under `/Users` other than the input; write anywhere else; use the network |
| Windows 10+ | AppContainer, started by a helper (`pellicula-winbox`; the helper is this program, started again) | read and run the folder FFmpeg is installed in, read the input video, overwrite the one output file, use the pipes it was given | read any other file of the user (unless a folder grants every application package), open a socket (even to this computer), start another program; it is also killed when the helper ends |

`--sandbox auto` (the default) confines where it can. `--sandbox require`
fails instead of running FFmpeg unconfined. CI runs every end-to-end test
with `require` on Linux and macOS, and a test checks that a confined program
cannot read or write a neighbouring file. On Windows the same is tested
against a probe program: it cannot read a neighbouring file, write one,
connect to a listening socket on this computer or start another program
(`crates/pellicula-winbox/tests/confinement.rs`).

On Windows every FFmpeg of one run of Pellicula shares one container, made
when the first one starts. A small second process of Pellicula
(`sandbox-keep`, no window, no network, spoken to only through its own pipe)
holds the container and the rights. A right on a video is taken away as soon
as the FFmpeg that reads it has ended; the right on FFmpeg's folder and the
container go when Pellicula ends, also when it is stopped from outside. What
a loss of power leaves behind is removed by later runs, eight containers at
a time. What this means: two FFmpegs of the same run are not confined from
each other (a volume of a set could disturb the reading of another volume,
which the checks on every frame and file then show); two runs are. The
downloader has a container of its own.

## Known gaps

- **yt-dlp and Deno are confined, but the proof is thin.** `fetch` runs them
  through the same helper as FFmpeg with the network allowed, writes allowed
  in one folder made for the download, and reads allowed for the system and
  the Deno folder. On Windows a test run of Deno 2.9.9 (downloaded into a folder of
  its own, SHA-256 checked) with `--allow-all` inside the helper could not
  read or list a neighbouring folder, write or overwrite a file there, list the
  user profile or start `cmd.exe`, and could write in its folder and reach the
  network; the same script outside the helper did all of it. A real download
  with yt-dlp and Deno from YouTube worked confined on Windows, and the installer
  tests download a file on every push, on Windows with `--sandbox require`, on Linux
  and macOS with the default; what yt-dlp itself can reach was not probed. On Linux it may also read the
  file that `/etc/resolv.conf` points to. Linux and macOS were not run for Deno, and
  the macOS check is a unit test that runs only in CI. Only `fetch` runs them, and
  only for an address the person types.
- **The Windows sandbox changes access lists for the time of a run.** The
  container's identity is added to the FFmpeg folder, the input and the output
  file, and taken away when FFmpeg ends. If the helper is killed in between,
  a harmless entry for an identity that no longer exists stays behind.
- **The sandbox has limits.** On Linux, UDP is not blocked, and kernels
  older than 6.7 do not block TCP. On macOS, files outside `/Users` stay
  readable and `sandbox-exec` is deprecated by Apple, though still shipped.
- **A share that was changed on purpose can block, not deceive.** The sums in the
  shares are not keyed, so somebody who can write to K places can make the
  archive unreadable, and with K = 1 one changed copy may have to be left out
  by hand. Damage by accident is always told apart.
- **Shares show the size exactly to within K bytes** of the locked, compressed data;
  they are not padded.
- **The approximate size of a video is visible.** Padding hides the exact length; the
  number of frames still shows the size to within about 12 %.
- **Provenance attestation is produced only when the repository is public.**
- **The age library used has not had an independent audit, and neither has
  the ML-KEM code under it** (`ml-kem` 0.3, `x-wing` 0.1 and `hpke` 0.15 say
  so in their own documentation). The hybrid is built so that a flaw in ML-KEM
  alone does not open a video: X25519 must fall too. A flaw in how the two are
  combined, or in the library's X25519, is not covered by that argument.

## Out of scope

- **Hiding that data is stored.** The video is visibly a data pattern.
- **Anonymity.** The hosting service knows who uploaded.
- **Availability.** A host can delete the video or change its encoder beyond
  what the error correction tolerates. Keep another copy of anything that
  matters, and re-run `verify` on the processed video before deleting a
  local original.
- **A compromised local machine.** Malware running as the user can read keys
  and plaintext.
- **Terms of service.** Whether a given host permits this use is for the user
  to check.

## Assumptions

- The age format and its primitives (X25519 and ML-KEM-768 for hybrid keys,
  scrypt, ChaCha20-Poly1305, HKDF-SHA-256) are sound; for hybrid keys, at
  least one of X25519 and ML-KEM-768 is.
- The operating system's random number generator is sound.
- The user's key file or passphrase is not known to the attacker.
