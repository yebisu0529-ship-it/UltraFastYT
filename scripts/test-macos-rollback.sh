#!/usr/bin/env bash
set -euo pipefail

repo=$(cd -- "$(dirname -- "$0")/.." && pwd)
cmp "$repo/install.sh" "$repo/scripts/install.sh"
temp=$(cd -- "${TMPDIR:-/tmp}" && pwd -P)
root=$(mktemp -d "$temp/ufyt-rollback.XXXXXXXX")
trap 'rm -rf -- "$root"' EXIT
export HOME="$root/home" XDG_DATA_HOME="$root/data" XDG_CONFIG_HOME="$root/config"
export PATH="$root/mock:$PATH"
payload="$root/payload"
exe=Contents/MacOS/UltraFastYT
mkdir -p "$HOME" "$root/mock" "$payload/UltraFastYT.app/Contents/MacOS"
printf new > "$payload/UltraFastYT.app/$exe"
touch "$payload/UltraFastYT.app/Contents/Info.plist" "$payload/rytm" "$payload/uninstall.sh" "$payload/THIRD_PARTY_NOTICES.md"

cat > "$root/mock/uname" <<'EOF'
#!/usr/bin/env bash
case $1 in -s) echo Darwin ;; -m) echo arm64 ;; *) exit 1 ;; esac
EOF
cat > "$root/mock/mv" <<'EOF'
#!/usr/bin/env bash
src=${@: -2:1}
dst=${@: -1}
case "$dst" in
    */previous.app)
        [[ $scenario != backup_denied ]] || exit 13
        /bin/mv "$@" || exit 1
        case "$scenario" in
            interrupt) kill -TERM "$PPID" ;;
            occupied) mkdir "$src" && printf unrelated > "$src/marker" ;;
        esac
        exit 0 ;;
    */UltraFastYT.app)
        if [[ $src == */previous.app ]]; then
            [[ $scenario != denied ]] || exit 13
        elif [[ $scenario == skipped ]]; then
            exit 0
        elif [[ $scenario != success && $scenario != interrupt ]]; then
            exit 1
        fi ;;
esac
exec /bin/mv "$@"
EOF
printf '#!/usr/bin/env bash\nexit 0\n' > "$root/mock/ln"
chmod +x "$root/mock/"*
cd "$root"
shopt -s nullglob
export scenario
for scenario in success interrupt failure skipped backup_denied denied occupied; do
    prefix="$root/install $scenario"
    app="$prefix/UltraFastYT.app"
    mkdir -p "$app/Contents/MacOS"
    printf old > "$app/$exe"
    log="$root/$scenario.log"
    status=0
    bash "$repo/install.sh" --local "$payload" --install-dir "$prefix" --version 1.0 --no-startup --no-path > "$log" 2>&1 || status=$?
    backups=("$prefix"/.ultrafastyt-backup-*/previous.app)
    case "$scenario" in
        success) [[ $status == 0 && $(cat "$app/$exe") == new ]] ;;
        interrupt|failure|skipped|backup_denied) [[ $status != 0 && $(cat "$app/$exe") == old ]] ;;
        denied|occupied)
            [[ $status != 0 && ${#backups[@]} == 1 && $(cat "${backups[0]}/$exe") == old ]]
            grep -Fq -- "${backups[0]}" "$log"
            if [[ $scenario == occupied ]]; then [[ $(cat "$app/marker") == unrelated ]]; else [[ ! -e $app ]]; fi ;;
    esac
    leftovers=("$prefix"/.staging-*)
    [[ ${#leftovers[@]} == 0 ]]
    if [[ $scenario != denied && $scenario != occupied ]]; then
        dirs=("$prefix"/.ultrafastyt-backup-*)
        [[ ${#dirs[@]} == 0 ]]
    fi
    echo "PASS $scenario"
done
