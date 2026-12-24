#!/bin/sh
# Pack the programs of folder $1 like a release, run install.sh on it in an
# empty home folder and check that a new terminal finds working programs.
set -eu

installer=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
case "$(uname)" in
    Darwin) target=aarch64-apple-darwin shell=/bin/zsh rc=.zshrc ;;
    *) target=x86_64-unknown-linux-gnu shell=/bin/bash rc=.bashrc ;;
esac
name="pellicula-v0.0.0-$target"
mkdir -p "$scratch/home" "$scratch/dist" "$scratch/$name"
cp "$1/pellicula" "$1/pellicula-gui" "$scratch/$name"
tar -czf "$scratch/dist/$name.tar.gz" -C "$scratch" "$name"
(cd "$scratch/dist" && { sha256sum ./* 2>/dev/null || shasum -a 256 ./*; } | sed 's|\./||' >../sums)
mv "$scratch/sums" "$scratch/dist/SHA256SUMS"

export HOME="$scratch/home" SHELL="$shell" PELLICULA_FROM="$scratch/dist"
unset ZDOTDIR
cd /
sh <"$installer/install.sh"
sh <"$installer/install.sh" # a second time changes nothing
test "$(grep -c 'local/bin' "$HOME/$rc")" = 1

# As a new terminal would: only the system's PATH, then the profile.
system=/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin
found=$(env PATH="$system" "$SHELL" -ic 'command -v pellicula && pellicula doctor')
echo "$found"
case "$found" in
    "$HOME/.local/bin/pellicula"*"everything works"*) echo "ok: a new terminal runs pellicula" ;;
    *) exit 1 ;;
esac

address=https://raw.githubusercontent.com/nhxzjt/pellicula/e9b7f12b02cd1ffe9e3f50ebeaf7a990c07d6b55/crates/pellicula/tests/frozen/f2-16.mp4
env PATH="$system" "$SHELL" -ic "pellicula fetch $address '$scratch/fetched.mp4'"
stored="$installer/../crates/pellicula/tests/frozen/f2-16.mp4"
test "$(cksum <"$scratch/fetched.mp4")" = "$(cksum <"$stored")"
echo "ok: yt-dlp downloads a video"

# A damaged release is refused.
echo x >>"$scratch/dist/$name.tar.gz"
if sh <"$installer/install.sh" 2>"$scratch/said"; then exit 1; fi
grep "does not match its checksum" "$scratch/said" && echo "ok: a damaged download is refused"
