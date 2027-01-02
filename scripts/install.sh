#!/usr/bin/env bash
set -euo pipefail

github_repo=yebisu0529-ship-it/UltraFastYT
repo_url="https://github.com/$github_repo"
releases_url="https://api.github.com/repos/$github_repo/releases"
script_dir=
if [[ -f $0 ]]; then script_dir=$(cd -- "$(dirname -- "$0")" && pwd); fi
repo=
for candidate in "$script_dir" "$script_dir/.." "$PWD"; do
    if [[ -n $candidate && -f $candidate/Cargo.toml && -f $candidate/scripts/shims/rytm ]]; then
        repo=$(cd -- "$candidate" && pwd)
        break
    fi
done

fail() { printf '%s\n' "$*" >&2; exit 1; }
usage() {
    printf '%s\n' 'Usage: install.sh [--local [DIR] | --archive FILE] [--version VER]' \
        '                  [--install-dir DIR] [--no-startup] [--no-path] [--musiconly] [--uninstall]'
}

local_mode=0
source_dir=
archive=
prefix=
version=latest
startup=1
add_path=1
music_only=0
uninstall=0
libraries=
while [[ $# -gt 0 ]]; do
    case "$1" in
        --local)
            local_mode=1
            if [[ $# -gt 1 && $2 != --* ]]; then source_dir=$2; shift; fi
            ;;
        --archive|--install-dir|--version)
            [[ $# -gt 1 && -n $2 && $2 != --* ]] || fail "$1 requires a value."
            case "$1" in
                --archive) archive=$2 ;;
                --install-dir) prefix=$2 ;;
                --version) version=$2 ;;
            esac
            shift
            ;;
        --no-startup) startup=0 ;;
        --no-path) add_path=0 ;;
        --musiconly) music_only=1 ;;
        --uninstall) uninstall=1 ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; fail "Unknown option: $1" ;;
    esac
    shift
done
[[ $local_mode == 0 || -z $archive ]] || fail 'Use either --local or --archive.'

data_home=${XDG_DATA_HOME:-$HOME/.local/share}
config_home=${XDG_CONFIG_HOME:-$HOME/.config}
support_dir="$data_home/ultrafastyt"
bin_dir="$HOME/.local/bin"
app_dir="$HOME/Applications"
if [[ -n $prefix ]]; then
    case "$prefix" in /*) ;; *) prefix="$PWD/$prefix" ;; esac
    if [[ $uninstall == 0 ]]; then mkdir -p -- "$prefix"; fi
    prefix=$(cd -- "$prefix" && pwd -P) || fail "Installation directory does not exist: $prefix"
    support_dir="$prefix"
    bin_dir="$prefix/bin"
    app_dir="$prefix"
fi

if [[ $uninstall == 1 ]]; then
    candidates=("$support_dir/uninstall.sh")
    if [[ -n $script_dir ]]; then candidates+=("$script_dir/uninstall.sh"); fi
    if [[ -n $repo ]]; then candidates+=("$repo/scripts/uninstall.sh"); fi
    for candidate in "${candidates[@]}"; do
        if [[ -f $candidate ]]; then
            if [[ -n $prefix ]]; then exec bash "$candidate" --install-dir "$prefix"; fi
            exec bash "$candidate"
        fi
    done
    fail "No uninstaller found at $support_dir/uninstall.sh."
fi

case "$(uname -s)" in
    Darwin) os=darwin ;;
    Linux) os=linux ;;
    *) fail 'UltraFastYT supports macOS and Linux with this installer.' ;;
esac
case "$(uname -m)" in
    arm64|aarch64) arch=aarch64 ;;
    x86_64|amd64) arch=x86_64 ;;
    *) fail "Unsupported architecture: $(uname -m)" ;;
esac
case "$os" in
    darwin) target="$arch-apple-darwin" ;;
    linux) target="$arch-unknown-linux-gnu" ;;
esac

if [[ $local_mode == 1 ]]; then
    if [[ -z $source_dir ]]; then
        [[ -n $repo ]] || fail 'Run --local from the repository or specify --local DIR.'
        source_dir="$repo/target/release"
    fi
    source_dir=$(cd -- "$source_dir" && pwd) || fail 'Local source directory does not exist.'
    if [[ -f $source_dir/Cargo.toml && -f $source_dir/scripts/shims/rytm ]]; then
        repo="$source_dir"
        source_dir="$repo/target/release"
    fi
fi

mkdir -p -- "$support_dir"
stage=$(mktemp -d "$support_dir/.staging-XXXXXXXX")
backup_dir=
cleanup() {
    trap '' HUP INT TERM
    if [[ -n $backup_dir ]]; then
        local previous="$backup_dir/previous.app"
        if [[ -d $previous && ! -L $previous && ! -e $app && ! -L $app ]]; then
            mv -n -- "$previous" "$app" || true
        fi
        if ! rmdir -- "$backup_dir" 2>/dev/null; then
            printf 'Check the previous application backup at %s before retrying.\n' "$previous" >&2
        fi
    fi
    rm -rf -- "$stage"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

if [[ $local_mode == 0 ]]; then
    if [[ -z $archive ]]; then
        if [[ $version == latest ]]; then
            tag_pattern='"tag_name"[[:space:]]*:[[:space:]]*"([^"]+)"'
            if ! release=$(curl -fsSL -A UltraFastYT-Installer "$releases_url/latest" 2>/dev/null) ||
                [[ ! $release =~ $tag_pattern ]]; then
                release=$(curl -fsSL -A UltraFastYT-Installer "$releases_url?per_page=1")
                [[ $release =~ $tag_pattern ]] || fail 'Could not read a release tag.'
            fi
            version=${BASH_REMATCH[1]}
        fi
        version=${version#v}
        [[ $version =~ ^[0-9][A-Za-z0-9.+-]*$ ]] || fail 'Invalid release version.'
        suffix=
        if [[ $music_only == 1 ]]; then suffix=-musiconly; fi
        name="UltraFastYT-v$version-$target$suffix.tar.gz"
        archive="$stage/$name"
        download="$repo_url/releases/download/v$version"
        curl -fsSL -A UltraFastYT-Installer "$download/$name" -o "$archive"
        curl -fsSL -A UltraFastYT-Installer "$download/SHA256SUMS.txt" -o "$stage/SHA256SUMS.txt"
        expected=$(awk -v name="$name" '$2 == name || $2 == "*" name { print tolower($1); exit }' "$stage/SHA256SUMS.txt")
        if command -v shasum >/dev/null; then
            sum=$(shasum -a 256 < "$archive")
        else
            sum=$(sha256sum < "$archive")
        fi
        [[ $expected =~ ^[a-f0-9]{64}$ && ${sum%% *} == "$expected" ]] || fail "SHA256 verification failed for $name."
    fi
    if [[ $version == latest && ${archive##*/} =~ ^(RustYouTubeMusic|UltraFastYT)-v(.+)-$target(-musiconly)?\.tar\.gz$ ]]; then
        version=${BASH_REMATCH[2]}
    fi
    source_dir="$stage/unpacked"
    mkdir -- "$source_dir"
    tar -xzf "$archive" -C "$source_dir"
fi

if [[ $version == latest && -n $repo ]]; then
    version=$(awk '/^\[workspace\.package\]/ { in_package=1; next } /^\[/ { in_package=0 }
        in_package && /^version[[:space:]]*=/ { split($0, value, "\""); print value[2]; exit }' "$repo/Cargo.toml")
fi
version=${version#v}
if ! [[ $version =~ ^[0-9][A-Za-z0-9.+-]*$ ]]; then version=0.0.0; fi

src_bin="$source_dir/bin"
if [[ ! -f $src_bin/UltraFastYT && -f $source_dir/UltraFastYT ]]; then src_bin="$source_dir"; fi
shim_dir="$source_dir/bin"
if [[ -f $source_dir/rytm ]]; then
    shim_dir="$source_dir"
elif [[ ! -f $shim_dir/rytm && $local_mode == 1 && -n $repo ]]; then
    shim_dir="$repo/scripts/shims"
fi
[[ -f $shim_dir/rytm ]] || fail 'The payload does not contain the rytm shim.'
uninstaller="$source_dir/uninstall.sh"
if [[ ! -f $uninstaller && $local_mode == 1 && -n $repo ]]; then uninstaller="$repo/scripts/uninstall.sh"; fi
[[ -f $uninstaller ]] || fail 'The payload does not contain uninstall.sh.'
notices="$source_dir/THIRD_PARTY_NOTICES.md"
if [[ ! -f $notices && $local_mode == 1 && -n $repo ]]; then notices="$repo/THIRD_PARTY_NOTICES.md"; fi
[[ -f $notices ]] || fail 'The payload does not contain THIRD_PARTY_NOTICES.md.'

icon="$source_dir/share/icons/hicolor/scalable/apps/ultrafastyt.svg"
if [[ $local_mode == 1 && -n $repo && ! -f $icon ]]; then icon="$repo/ui/favicon.svg"; fi
mkdir -p -- "$bin_dir"

if [[ $os == darwin ]]; then
    app="$app_dir/UltraFastYT.app"
    bundle="$source_dir/UltraFastYT.app"
    new_bundle="$stage/UltraFastYT.app"
    if [[ -f $bundle/Contents/MacOS/UltraFastYT && -f $bundle/Contents/Info.plist ]]; then
        cp -R -- "$bundle" "$new_bundle"
    else
        [[ -f $src_bin/UltraFastYT && -f $icon ]] || fail 'Local installation requires UltraFastYT and its SVG icon.'
        mkdir -p -- "$new_bundle/Contents/MacOS" "$new_bundle/Contents/Resources"
        install -m 755 -- "$src_bin/UltraFastYT" "$new_bundle/Contents/MacOS/UltraFastYT"
        install -m 644 -- "$icon" "$new_bundle/Contents/Resources/ultrafastyt.svg"
        cat > "$new_bundle/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>UltraFastYT</string>
<key>CFBundleIdentifier</key><string>com.yebisu.ultrafastyt</string>
<key>CFBundleName</key><string>UltraFastYT</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleIconFile</key><string>ultrafastyt.svg</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
    fi
    chmod +x "$new_bundle/Contents/MacOS/UltraFastYT"
    mkdir -p -- "$app_dir"
    if [[ -e $app || -L $app ]]; then
        [[ ! -L $app && -f $app/Contents/MacOS/UltraFastYT ]] || fail "Refusing to replace $app."
        backup_dir=$(mktemp -d "$app_dir/.ultrafastyt-backup-XXXXXXXX")
        mv -- "$app" "$backup_dir/previous.app"
    fi
    if [[ -e $app || -L $app ]] ||
        ! mv -n -- "$new_bundle" "$app" ||
        [[ -e $new_bundle || -L $app || ! -f $app/Contents/MacOS/UltraFastYT ]]; then
        fail "Could not install $app."
    fi
    if [[ -n $backup_dir ]]; then
        rm -rf -- "$backup_dir/previous.app"
        rmdir -- "$backup_dir"
        backup_dir=
    fi
    if [[ -d $bin_dir/UltraFastYT && ! -L $bin_dir/UltraFastYT ]]; then
        fail "Refusing to replace the directory $bin_dir/UltraFastYT."
    fi
    rm -f -- "$bin_dir/UltraFastYT"
    ln -s -- "$app/Contents/MacOS/UltraFastYT" "$bin_dir/UltraFastYT"

    agent="$HOME/Library/LaunchAgents/com.yebisu.ultrafastyt.plist"
    if [[ -f $agent ]]; then
        launchctl bootout "gui/$(id -u)/com.yebisu.ultrafastyt" 2>/dev/null || true
        rm -f -- "$agent"
    fi
    if [[ $startup == 1 ]]; then
        mkdir -p -- "$(dirname -- "$agent")"
        xml_app=$(printf '%s' "$app" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g')
        cat > "$agent" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>com.yebisu.ultrafastyt</string>
<key>ProgramArguments</key><array><string>/usr/bin/open</string><string>$xml_app</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>
PLIST
    fi
else
    [[ -f $src_bin/UltraFastYT && -f $icon ]] || fail 'The payload must contain UltraFastYT and its SVG icon.'
    [[ ! -d $bin_dir/UltraFastYT ]] || fail "Refusing to replace the directory $bin_dir/UltraFastYT."
    install -m 755 -- "$src_bin/UltraFastYT" "$stage/UltraFastYT"
    if command -v ldd >/dev/null; then
        libraries=$(LC_ALL=C ldd "$stage/UltraFastYT" 2>&1 || true)
        missing_glibc="version [\`'\"]?(GLIBC_[0-9.]+)['\"]? not found"
        if [[ $libraries =~ $missing_glibc ]]; then
            fail "Cannot install UltraFastYT: this system's glibc lacks ${BASH_REMATCH[1]}. Use a system with a compatible glibc or build from source."
        fi
    fi
    mv -f -- "$stage/UltraFastYT" "$bin_dir/UltraFastYT"
    desktop="$data_home/applications/ultrafastyt.desktop"
    icons="$data_home/icons/hicolor"
    mkdir -p -- "$(dirname -- "$desktop")" "$icons/scalable/apps"
    install -m 644 -- "$icon" "$icons/scalable/apps/ultrafastyt.svg"
    for png in "$source_dir"/share/icons/hicolor/*x*/apps/ultrafastyt.png; do
        [[ -f $png ]] || continue
        rel=${png#"$source_dir/share/icons/hicolor/"}
        mkdir -p -- "$icons/${rel%/*}"
        install -m 644 -- "$png" "$icons/$rel"
    done
    if [[ $local_mode == 1 && -n $repo && -f $repo/assets/icon-256.png &&
        ! -f $source_dir/share/icons/hicolor/256x256/apps/ultrafastyt.png ]]; then
        mkdir -p -- "$icons/256x256/apps"
        install -m 644 -- "$repo/assets/icon-256.png" "$icons/256x256/apps/ultrafastyt.png"
    fi

    # Exec quoting is parsed after the desktop-entry string escapes.
    desktop_exec=$(printf '%s' "$bin_dir/UltraFastYT" | sed -e 's/\\/\\\\\\\\/g' -e 's/["$\x60]/\\\\&/g' -e 's/%/%%/g')
    cat > "$desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=UltraFastYT
Exec="$desktop_exec"
Icon=ultrafastyt
Terminal=false
Categories=AudioVideo;Audio;Music;Player;
DESKTOP
    autostart="$config_home/autostart/ultrafastyt.desktop"
    if [[ $startup == 1 ]]; then
        mkdir -p -- "$(dirname -- "$autostart")"
        install -m 644 -- "$desktop" "$autostart"
    else
        rm -f -- "$autostart"
    fi
    update-desktop-database "$(dirname -- "$desktop")" 2>/dev/null || true
    gtk-update-icon-cache -f -t "$icons" 2>/dev/null || true
fi

install -m 755 -- "$shim_dir/rytm" "$bin_dir/rytm"
if [[ $music_only == 0 && -f $shim_dir/ryt ]]; then
    install -m 755 -- "$shim_dir/ryt" "$bin_dir/ryt"
else
    rm -f -- "$bin_dir/ryt"
fi
install -m 755 -- "$uninstaller" "$stage/uninstall.sh"
mv -f -- "$stage/uninstall.sh" "$support_dir/uninstall.sh"
install -m 644 -- "$notices" "$stage/THIRD_PARTY_NOTICES.md"
mv -f -- "$stage/THIRD_PARTY_NOTICES.md" "$support_dir/THIRD_PARTY_NOTICES.md"
if [[ -n $prefix ]]; then printf '%s\n' 'RustYouTubeMusic' > "$support_dir/.ultrafastyt-install"; fi

if [[ $add_path == 1 && :$PATH: != *":$bin_dir:"* ]]; then
    shell_path=$(printf '%s' "$bin_dir" | sed "s/'/'\\\\''/g")
    entry="export PATH='$shell_path':\"\$PATH\" # UltraFastYT"
    profile="$HOME/.profile"
    current_shell=${SHELL:-}
    case "${current_shell##*/}" in
        zsh) profile="${ZDOTDIR:-$HOME}/.zprofile" ;;
        bash)
            for candidate in "$HOME/.bash_profile" "$HOME/.bash_login"; do
                if [[ -f $candidate ]]; then profile=$candidate; break; fi
            done
            ;;
    esac
    if ! grep -Fqx -- "$entry" "$profile" 2>/dev/null; then
        printf '\n%s\n' "$entry" >> "$profile"
    fi
fi

printf 'UltraFastYT installed. Commands: %s\nUninstaller: %s\n' "$bin_dir" "$support_dir/uninstall.sh"
if [[ $libraries == *' => not found'* ]]; then
    printf 'It cannot start yet, because these libraries are missing: %s\n%s\n' \
        "$(awk '/ => not found/ { print $1 }' <<< "$libraries" | sort -u | tr '\n' ' ')" \
        'On Debian and Ubuntu, this usually helps: sudo apt install libwebkit2gtk-4.1-0 libxkbcommon-x11-0' >&2
fi
