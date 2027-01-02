#!/usr/bin/env bash
set -euo pipefail

prefix=
if [[ $# -ne 0 ]]; then
    case "$1" in
        --install-dir)
            [[ $# -eq 2 && -n $2 ]] || { printf '%s\n' '--install-dir requires a directory.' >&2; exit 1; }
            prefix=$2
            ;;
        -h|--help) printf '%s\n' 'Usage: uninstall.sh [--install-dir DIR]'; exit 0 ;;
        *) printf 'Unknown option: %s\n' "$1" >&2; exit 1 ;;
    esac
elif [[ -f $0 ]]; then
    script_dir=$(cd -- "$(dirname -- "$0")" && pwd)
    if [[ -f $script_dir/.ultrafastyt-install ]]; then prefix=$script_dir; fi
fi

data_home=${XDG_DATA_HOME:-$HOME/.local/share}
config_home=${XDG_CONFIG_HOME:-$HOME/.config}
support_dir="$data_home/ultrafastyt"
bin_dir="$HOME/.local/bin"
app_dir="$HOME/Applications"
if [[ -n $prefix ]]; then
    case "$prefix" in /*) ;; *) prefix="$PWD/$prefix" ;; esac
    prefix=$(cd -- "$prefix" && pwd -P)
    support_dir="$prefix"
    bin_dir="$prefix/bin"
    app_dir="$prefix"
    if [[ ! -f $support_dir/.ultrafastyt-install ]]; then
        printf 'No UltraFastYT installation found in %s.\n' "$prefix" >&2
        exit 1
    fi
fi

os=$(uname -s)
case "$os" in Darwin|Linux) ;; *) printf 'Unsupported system: %s\n' "$os" >&2; exit 1 ;; esac
user_id=$(id -u)
if [[ $os == Darwin ]]; then
    agent="$HOME/Library/LaunchAgents/com.yebisu.ultrafastyt.plist"
    if [[ -f $agent ]]; then launchctl bootout "gui/$user_id/com.yebisu.ultrafastyt" 2>/dev/null || true; fi
fi
if pgrep -u "$user_id" -x UltraFastYT >/dev/null; then
    pkill -TERM -u "$user_id" -x UltraFastYT || true
    for ((attempt = 0; attempt < 5; attempt++)); do
        if ! pgrep -u "$user_id" -x UltraFastYT >/dev/null; then break; fi
        sleep 1
    done
    if pgrep -u "$user_id" -x UltraFastYT >/dev/null; then
        printf '%s\n' 'UltraFastYT is still running. Close it and retry.' >&2
        exit 1
    fi
fi

if [[ $os == Darwin ]]; then
    app="$app_dir/UltraFastYT.app"
    if [[ ! -L $app && -f $app/Contents/MacOS/UltraFastYT ]]; then rm -rf -- "$app"; fi
    rm -f -- "$agent"
else
    applications="$data_home/applications"
    icons="$data_home/icons/hicolor"
    rm -f -- "$applications/ultrafastyt.desktop" "$config_home/autostart/ultrafastyt.desktop" \
        "$icons/scalable/apps/ultrafastyt.svg"
    for icon in "$icons"/*x*/apps/ultrafastyt.png; do rm -f -- "$icon"; done
    update-desktop-database "$applications" 2>/dev/null || true
    gtk-update-icon-cache -f -t "$icons" 2>/dev/null || true
fi
rm -f -- "$bin_dir/UltraFastYT" "$bin_dir/rytm" "$bin_dir/ryt"

shell_path=$(printf '%s' "$bin_dir" | sed "s/'/'\\\\''/g")
entry="export PATH='$shell_path':\"\$PATH\" # UltraFastYT"
for profile in "$HOME/.profile" "$HOME/.bash_profile" "$HOME/.bash_login" "${ZDOTDIR:-$HOME}/.zprofile"; do
    if [[ -f $profile ]] && grep -Fqx -- "$entry" "$profile"; then
        tmp=$(mktemp "$profile.ultrafastyt-XXXXXXXX")
        trap 'rm -f -- "$tmp"' EXIT
        grep -Fvx -- "$entry" "$profile" > "$tmp" || [[ $? -eq 1 ]]
        cat -- "$tmp" > "$profile"
        rm -f -- "$tmp"
        trap - EXIT
    fi
done

rm -f -- "$support_dir/uninstall.sh" "$support_dir/THIRD_PARTY_NOTICES.md"
if [[ -n $prefix ]]; then rm -f -- "$support_dir/.ultrafastyt-install"; fi
rmdir -- "$bin_dir" "$support_dir" 2>/dev/null || true
printf '%s\n' 'UltraFastYT uninstalled. Your settings and library are preserved.'
