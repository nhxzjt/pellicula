#!/bin/sh
# Install Pellicula and everything it uses on Linux or macOS, then try it out:
#
#   curl -fsSL https://github.com/nhxzjt/pellicula/releases/latest/download/install.sh | sh
#
# Run from an unpacked release, it installs the programs beside it; otherwise
# it downloads the latest release and checks it against SHA256SUMS. Programs
# go to ~/.local/bin, which is put on the PATH of new terminals. FFmpeg comes
# from the package manager (apt, Homebrew) if possible, which may ask for
# your password; yt-dlp and Deno from their projects. With PELLICULA_FROM set
# to a folder, takes the release from there.
# To uninstall, delete what it put in ~/.local/bin.
set -eu

repo=nhxzjt/pellicula
bin="$HOME/.local/bin"

die() {
    echo "error: $*" >&2
    exit 1
}

has() {
    command -v "$1" >/dev/null 2>&1
}

as_root() {
    if [ "$(id -u)" = 0 ]; then
        "$@"
    elif has sudo; then
        sudo "$@"
    else
        return 1
    fi
}

download() { # url file
    curl --fail --location --proto '=https' --tlsv1.2 --retry 3 --silent --show-error --output "$2" "$1"
}

# Compare file $1 with the checksum for its name in the list $2.
check() {
    name=${1##*/}
    wanted=$(grep -E "[ *]$name\$" "$2" | head -n 1 | cut -c 1-64)
    if has sha256sum; then
        got=$(sha256sum "$1")
    else
        got=$(shasum -a 256 "$1")
    fi
    [ -n "$wanted" ] && [ "${got%% *}" = "$wanted" ] || die "$name does not match its checksum"
}

# Install program file $1 as $2. Moved into place, so that a running copy
# does not block an update.
place() {
    cp "$1" "$bin/.$2.new"
    chmod 755 "$bin/.$2.new"
    mv -f "$bin/.$2.new" "$bin/$2"
}

get_programs() {
    case "$0" in
        *install.sh)
            here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
            if [ -f "$here/pellicula" ]; then
                place "$here/pellicula" pellicula
                place "$here/pellicula-gui" pellicula-gui
                return
            fi
            ;;
    esac
    echo "Getting the latest Pellicula..."
    url="https://github.com/$repo/releases/latest/download"
    if [ -n "${PELLICULA_FROM:-}" ]; then
        cp "$PELLICULA_FROM/SHA256SUMS" "$PELLICULA_FROM"/*"-$target.tar.gz" "$scratch"
    elif download "$url/SHA256SUMS" "$scratch/SHA256SUMS" 2>/dev/null; then
        name=$(grep -oE "[^ *]+-$target\.tar\.gz\$" "$scratch/SHA256SUMS")
        download "$url/$name" "$scratch/$name"
    elif has gh; then
        # A private repository: ask through the GitHub command line.
        gh release download -R "$repo" -D "$scratch" -p SHA256SUMS -p "*-$target.tar.gz"
    else
        die "cannot download the latest release of $repo"
    fi
    for archive in "$scratch"/*"-$target.tar.gz"; do
        check "$archive" "$scratch/SHA256SUMS"
        tar -xzf "$archive" -C "$scratch"
        rm "$archive"
    done
    place "$scratch"/*"-$target/pellicula" pellicula
    place "$scratch"/*"-$target/pellicula-gui" pellicula-gui
}

# FFmpeg 5.1 or newer, with the encoder that makes the videos.
ffmpeg_works() {
    has ffprobe && ffmpeg -hide_banner -encoders 2>/dev/null | grep libx264 >/dev/null &&
        ffmpeg -hide_banner -h long 2>/dev/null | grep -e -fps_mode >/dev/null
}

get_tools_macos() {
    ffmpeg_works && has yt-dlp && has deno && return
    has brew || die "install Homebrew from https://brew.sh, then run this again"
    brew install ffmpeg yt-dlp deno
}

get_tools_linux() {
    packages=""
    ffmpeg_works || packages="ffmpeg"
    has unzip || packages="$packages unzip"
    # The desktop app loads these when it opens a window.
    if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] && ! ldconfig -p 2>/dev/null | grep -q libxkbcommon-x11; then
        packages="$packages libxkbcommon-x11-0 libgl1"
    fi
    if [ -n "$packages" ] && has apt-get; then
        echo "Installing with apt: $packages"
        # shellcheck disable=SC2086 # a list of packages
        as_root apt-get update -q && as_root apt-get install -y -q --no-install-recommends $packages ||
            echo "apt failed; going on without it" >&2
    fi

    if ! ffmpeg_works; then
        echo "Downloading FFmpeg (about 65 MB)..."
        url=https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45
        name=ffmpeg-n9.1-7-gb19b76de55-linux64-gpl-9.1.tar.xz
        sum=1baa4ab43583a6c9882e7c7e61ed3bf16f8f09254c9a4265d616c30fe1fdf173
        printf '%s  %s\n' "$sum" "$name" >"$scratch/ffmpeg.sums"
        download "$url/$name" "$scratch/$name"
        check "$scratch/$name" "$scratch/ffmpeg.sums"
        tar -xJf "$scratch/$name" -C "$scratch" || die "unpacking FFmpeg needs xz"
        place "$scratch/${name%.tar.xz}/bin/ffmpeg" ffmpeg
        place "$scratch/${name%.tar.xz}/bin/ffprobe" ffprobe
    fi

    # Video hosts change often, so an old yt-dlp is as good as none.
    old=$(date -d '90 days ago' +%Y.%m.%d 2>/dev/null || echo 0)
    version=$(yt-dlp --version 2>/dev/null || echo 0)
    if [ "$(printf '%s\n%s\n' "$old" "$version" | sort | head -n 1)" != "$old" ] || [ "$version" = 0 ]; then
        echo "Downloading yt-dlp (about 35 MB)..."
        url=https://github.com/yt-dlp/yt-dlp/releases/latest/download
        download "$url/SHA2-256SUMS" "$scratch/yt-dlp.sums"
        download "$url/yt-dlp_linux" "$scratch/yt-dlp_linux"
        check "$scratch/yt-dlp_linux" "$scratch/yt-dlp.sums"
        place "$scratch/yt-dlp_linux" yt-dlp
    fi

    if ! has deno; then
        echo "Downloading Deno, which yt-dlp needs for YouTube (about 50 MB)..."
        url=https://github.com/denoland/deno/releases/latest/download
        name=deno-x86_64-unknown-linux-gnu.zip
        download "$url/$name.sha256sum" "$scratch/deno.sums"
        download "$url/$name" "$scratch/$name"
        check "$scratch/$name" "$scratch/deno.sums"
        for install in "dnf install -y -q" "zypper --non-interactive install" "pacman -S --noconfirm"; do
            if ! has unzip && ! has python3 && has "${install%% *}"; then
                echo "Installing unzip with ${install%% *}..."
                # shellcheck disable=SC2086 # a command with its options
                as_root $install unzip || true
            fi
        done
        if has unzip; then
            unzip -q "$scratch/$name" -d "$scratch"
        elif has python3; then
            python3 -I -m zipfile -e "$scratch/$name" "$scratch"
        else
            die "unpacking Deno needs unzip"
        fi
        place "$scratch/deno" deno
    fi
}

add_to_path() {
    # The text is for the profile, which expands it when a terminal opens.
    # shellcheck disable=SC2016
    line='export PATH="$HOME/.local/bin:$PATH"'
    case "${SHELL:-}" in
        */zsh) profile="${ZDOTDIR:-$HOME}/.zshrc" ;;
        */bash)
            profile="$HOME/.bashrc"
            # Terminals on macOS open login shells, which skip .bashrc.
            if [ "$system" = Darwin ]; then
                profile="$HOME/.bash_profile"
                [ -e "$profile" ] || [ ! -e "$HOME/.profile" ] || profile="$HOME/.profile"
            fi
            ;;
        */fish)
            profile="$HOME/.config/fish/conf.d/pellicula.fish"
            # shellcheck disable=SC2016
            line='fish_add_path -g "$HOME/.local/bin"'
            mkdir -p "$(dirname -- "$profile")"
            ;;
        *) profile="$HOME/.profile" ;;
    esac
    if ! grep -qsxF "$line" "$profile"; then
        printf '\n%s\n' "$line" >>"$profile"
        echo "Added $bin to the PATH in $profile."
    fi
}

# In a function, so that a download cut short runs nothing.
main() {
    system=$(uname)
    case "$system-$(uname -m)" in
        Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
        Darwin-arm64) target=aarch64-apple-darwin ;;
        *) die "there is no build for $system on $(uname -m); build it with cargo, see the README" ;;
    esac
    if ! has curl; then
        has apt-get || die "this needs curl"
        as_root apt-get update -q
        as_root apt-get install -y -q --no-install-recommends curl ca-certificates
    fi
    scratch=$(mktemp -d)
    trap 'rm -rf "$scratch"' EXIT
    mkdir -p "$bin"
    case ":$PATH:" in
        *":$bin:"*) next="Type" ;;
        *)
            next="Open a new terminal and type"
            add_to_path
            PATH="$bin:$PATH"
            ;;
    esac

    get_programs
    if [ "$system" = Darwin ]; then
        get_tools_macos
    else
        get_tools_linux
    fi
    "$bin/pellicula" doctor || die "Pellicula is installed, but not everything works; see above"
    echo "Done. $next pellicula to start, or pellicula -i for the app."
}

main "$@"
