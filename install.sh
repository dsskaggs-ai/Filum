#!/bin/sh
set -eu

cd "$(dirname "$0")"
case "$#:${1:-}" in
    0:) omarchy_integration=false ;;
    1:--omarchy-integration) omarchy_integration=true ;;
    *) printf '%s\n' 'Usage: ./install.sh [--omarchy-integration]' >&2; exit 1 ;;
esac
prefix=${PREFIX:-"$HOME/.local"}
applications="${XDG_DATA_HOME:-"$HOME/.local/share"}/applications"
case "$prefix" in
    /*) ;;
    *) printf '%s\n' 'PREFIX must be an absolute path.' >&2; exit 1 ;;
esac

source_build=false
if [ -f Cargo.toml ]; then
    source_build=true
elif [ ! -x ./filum ]; then
    printf '%s\n' 'Extract the entire Filum archive before running the installer.' >&2
    exit 1
elif [ "$(uname -m)" != x86_64 ]; then
    printf '%s\n' 'This binary is for x86-64 Linux. Use the source installer on this machine.' >&2
    exit 1
fi

# On Omarchy, let pacman install and update the preview tools and their libraries.
if command -v pacman >/dev/null 2>&1; then
    set --
    for package in gtk3 poppler ffmpeg; do
        if ! pacman -Q "$package" >/dev/null 2>&1; then
            set -- "$@" "$package"
        fi
    done
    if "$source_build"; then
        if ! command -v cargo >/dev/null 2>&1; then
            set -- "$@" rust
        fi
        if ! command -v pkg-config >/dev/null 2>&1; then
            set -- "$@" pkgconf
        fi
    fi
    if "$omarchy_integration" && ! command -v python3 >/dev/null 2>&1; then
        set -- "$@" python
    fi
    if [ "$#" -gt 0 ]; then
        sudo pacman -S --needed "$@"
    fi
fi

for helper in pdftoppm ffmpeg; do
    if ! command -v "$helper" >/dev/null 2>&1; then
        printf 'Filum requires %s for previews. Install Poppler and FFmpeg with your package manager.\n' "$helper" >&2
        exit 1
    fi
done

if "$source_build"; then
    if ! command -v cargo >/dev/null 2>&1 || ! pkg-config --exists 'gtk+-3.0 >= 3.24'; then
        printf '%s\n' 'Install Cargo, pkg-config, and the GTK 3 development libraries to build Filum.' >&2
        exit 1
    fi
    cargo install --locked --force --path . --root "$prefix"
else
    install -d "$prefix/bin"
    install -m 755 ./filum "$prefix/bin/filum"
fi

install -d "$applications"
# Desktop entries require two levels of escaping inside double-quoted executable paths and
# treat a percent sign as the start of a field code.
command_path=$(printf '%s' "$prefix/bin/filum" | sed 's/\\/\\\\\\\\/g; s/["`$]/\\\\&/g; s/%/%%/g')
case "$prefix/bin/filum" in
    *[!A-Za-z0-9_./-]*) desktop_exec="\"$command_path\"" ;;
    *) desktop_exec="$command_path" ;;
esac
desktop_tmp=$(mktemp "$applications/.filum.XXXXXX")
trap 'rm -f "$desktop_tmp"' EXIT HUP INT TERM
sed "s|^Exec=.*|Exec=$(printf '%s' "$desktop_exec" | sed 's/[\\&|]/\\&/g') %f|" \
    assets/io.github.filum.Filum.desktop > "$desktop_tmp"
chmod 644 "$desktop_tmp"
mv -f "$desktop_tmp" "$applications/io.github.filum.Filum.desktop"
legacy_launcher="$applications/io.github.stow.Explorer.desktop"
legacy_command="${command_path%/filum}/stow-explorer"
if [ -f "$legacy_launcher" ] && [ ! -e "$legacy_launcher.bak" ] &&
    grep -Fxq 'Name=Stow Explorer' "$legacy_launcher" &&
    grep -Fxq "Exec=\"$legacy_command\" %f" "$legacy_launcher"; then
    mv "$legacy_launcher" "$legacy_launcher.bak"
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$applications"
fi
printf 'Installed Filum at %s/bin/filum\n' "$prefix"
if "$omarchy_integration"; then
    python3 omarchy/setup.py enable --binary "$prefix/bin/filum"
fi
