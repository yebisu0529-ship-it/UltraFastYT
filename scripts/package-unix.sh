#!/usr/bin/env bash
set -euo pipefail

root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd -- "$root"

version=
target=
music_only=0
skip_build=0
fail() { printf '%s\n' "$*" >&2; exit 1; }

while [[ $# -gt 0 ]]; do
    case "$1" in
        --version|--target)
            [[ $# -gt 1 && -n $2 && $2 != --* ]] || fail "$1 requires a value."
            if [[ $1 == --version ]]; then version=$2; else target=$2; fi
            shift
            ;;
        --musiconly) music_only=1 ;;
        --skip-build) skip_build=1 ;;
        -h|--help)
            printf '%s\n' 'Usage: package-unix.sh [--version VER] [--target TRIPLE] [--musiconly] [--skip-build]'
            exit 0
            ;;
        *) fail "Unknown option: $1" ;;
    esac
    shift
done

if [[ -z $target ]]; then
    target=$(rustc -vV | awk '$1 == "host:" { print $2 }')
fi
case "$target" in
    aarch64-apple-darwin|x86_64-apple-darwin) os=darwin ;;
    aarch64-unknown-linux-gnu|x86_64-unknown-linux-gnu) os=linux ;;
    *) fail "Unsupported Rust target: $target" ;;
esac
if [[ -z $version ]]; then
    version=$(awk '/^\[workspace\.package\]/ { in_package=1; next } /^\[/ { in_package=0 }
        in_package && /^version[[:space:]]*=/ { split($0, value, "\""); print value[2]; exit }' Cargo.toml)
fi
version=${version#v}
[[ $version =~ ^[0-9][A-Za-z0-9.+-]*$ ]] || fail 'Invalid package version.'

suffix=
if [[ $music_only == 1 ]]; then suffix=-musiconly; fi

target_dir=${CARGO_TARGET_DIR:-target}
binary="$target_dir/$target/release/UltraFastYT"
if [[ $skip_build == 0 ]]; then
    if [[ $music_only == 1 ]]; then
        cargo build --release --target "$target" -p rytm-app --bin UltraFastYT --no-default-features --features desktop
    else
        cargo build --release --target "$target" -p rytm-app --bin UltraFastYT
    fi
elif [[ ! -f $binary ]]; then
    binary="$target_dir/release/UltraFastYT"
fi
[[ -f $binary ]] || fail "UltraFastYT was not found at $binary."

mkdir -p dist
stage=$(mktemp -d "$root/dist/.staging-XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
trap 'exit 1' HUP INT TERM
payload="$stage/payload"
mkdir -p "$payload/bin"
install -m 755 scripts/shims/rytm "$payload/bin/rytm"
if [[ $music_only == 0 ]]; then install -m 755 scripts/shims/ryt "$payload/bin/ryt"; fi

if [[ $os == darwin ]]; then
    contents="$payload/UltraFastYT.app/Contents"
    resources="$contents/Resources"
    mkdir -p "$contents/MacOS" "$resources"
    install -m 755 "$binary" "$contents/MacOS/UltraFastYT"

    icon=ultrafastyt.svg
    render="$stage/icon.png"
    iconset="$stage/AppIcon.iconset"
    if command -v sips >/dev/null && command -v iconutil >/dev/null; then
        if [[ -f assets/icon-1024.png ]]; then
            render="$root/assets/icon-1024.png"
        else
            if command -v rsvg-convert >/dev/null; then
                rsvg-convert -w 1024 -h 1024 ui/favicon.svg -o "$render" || rm -f "$render"
            fi
            if [[ ! -s $render ]] && command -v qlmanage >/dev/null; then
                if qlmanage -t -s 1024 -o "$stage" "$root/ui/favicon.svg" >/dev/null 2>&1; then
                    if [[ -s $stage/favicon.svg.png ]]; then mv "$stage/favicon.svg.png" "$render"; fi
                fi
            fi
        fi
        if [[ -s $render ]]; then
            mkdir "$iconset"
            for size in 16 32 128 256 512; do
                double=$((size * 2))
                sips -z "$size" "$size" "$render" --out "$iconset/icon_${size}x${size}.png" >/dev/null || break
                sips -z "$double" "$double" "$render" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null || break
            done
            if iconutil -c icns "$iconset" -o "$resources/AppIcon.icns"; then
                icon=AppIcon.icns
            fi
        fi
    fi
    if [[ $icon == ultrafastyt.svg ]]; then
        rm -f "$resources/AppIcon.icns"
        install -m 644 ui/favicon.svg "$resources/$icon"
    fi

    cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>UltraFastYT</string>
<key>CFBundleIdentifier</key><string>com.yebisu.ultrafastyt</string>
<key>CFBundleName</key><string>UltraFastYT</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>${version%%[-+]*}</string>
<key>CFBundleVersion</key><string>${version%%[-+]*}</string>
<key>CFBundleIconFile</key><string>$icon</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
else
    install -m 755 "$binary" "$payload/bin/UltraFastYT"
    mkdir -p "$payload/share/applications" "$payload/share/icons/hicolor/scalable/apps"
    install -m 644 ui/favicon.svg "$payload/share/icons/hicolor/scalable/apps/ultrafastyt.svg"
    if [[ -f assets/icon-256.png ]]; then
        mkdir -p "$payload/share/icons/hicolor/256x256/apps"
        install -m 644 assets/icon-256.png "$payload/share/icons/hicolor/256x256/apps/ultrafastyt.png"
    fi
    cat > "$payload/share/applications/ultrafastyt.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=UltraFastYT
Exec=UltraFastYT
Icon=ultrafastyt
Terminal=false
Categories=AudioVideo;Audio;Music;Player;
DESKTOP
fi

install -m 755 scripts/install.sh scripts/uninstall.sh "$payload/"
install -m 644 README.md README.ja.md LICENSE THIRD_PARTY_NOTICES.md "$payload/"
archive="UltraFastYT-v$version-$target$suffix.tar.gz"
COPYFILE_DISABLE=1 tar -czf "$stage/$archive" -C "$payload" .
mv -f "$stage/$archive" "dist/$archive"
(
    cd dist
    if command -v shasum >/dev/null; then
        shasum -a 256 UltraFastYT-v*.tar.gz
    else
        sha256sum UltraFastYT-v*.tar.gz
    fi
) > "$stage/SHA256SUMS.txt"
mv -f "$stage/SHA256SUMS.txt" dist/SHA256SUMS.txt
printf 'Package: %s\nChecksums: %s\n' "dist/$archive" dist/SHA256SUMS.txt
