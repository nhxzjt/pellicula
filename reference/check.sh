#!/usr/bin/env bash
# Encode with the real program, decode with the reference decoder, compare.
#
#     reference/check.sh path/to/pellicula
set -euo pipefail

pellicula=$(realpath "$1")
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

mkdir -p album/sub
head -c 200000 /dev/urandom > album/sub/photo.raw
seq 1 5000 > album/notes.txt
: > album/empty
echo "a passphrase for the reference check" > pw
"$pellicula" keygen my.key > /dev/null          # hybrid post-quantum
"$pellicula" keygen classic.key --classic > /dev/null

"$pellicula" encode album cell8.mp4 --passphrase-file pw --preset safe > /dev/null

# The hybrid key needs the official age program; without it only classic keys are checked.
if command -v age > /dev/null; then keyfile=my.key; keypub=my.key.pub; else keyfile=classic.key; keypub=classic.key.pub; fi
"$pellicula" encode album cell4.mp4 -R "$keypub" > /dev/null
"$pellicula" encode album cell16.mp4 -R "$keypub" --cell 16 --hold 1 \
    --group-data 40 --group-parity 8 --volume-frames 150 > /dev/null
python "$here/decode.py" cell4.mp4 out4 --identity "$keyfile"
python "$here/decode.py" cell8.mp4 out8 --passphrase-file pw
python "$here/decode.py" cell16.*.mp4 out16 --identity "$keyfile"
for out in out4 out8 out16; do
    diff -r album "$out/album"
done
mkdir one two three
"$pellicula" scatter album one two three -n 2 --passphrase-file pw > /dev/null
rm one/*
python "$here/gather.py" two three outp --passphrase-file pw
diff -r album outp/album
if command -v age > /dev/null; then
    mkdir four five six
    "$pellicula" scatter album four five six -n 2 --key-in-shares > /dev/null
    rm five/*
    python "$here/gather.py" four six outk
    diff -r album outk/album
fi
echo "reference decoder agrees with pellicula on $(ls cell*.mp4 | wc -l) videos"
