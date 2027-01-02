#!/usr/bin/env bash
set -Eeuo pipefail

root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cmp "$root/install.sh" "$root/scripts/install.sh"
tmp=$(cd -- "${TMPDIR:-/tmp}" && mktemp -d "$PWD/ufyt-test.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
cd "$tmp"
export HOME="$tmp/home" XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config"
export SHELL=/bin/sh
prefix="$tmp/test install"
payload="$tmp/payload"
mkdir -p "$HOME" "$payload/bin" "$payload/share/icons/hicolor/scalable/apps" tools
for file in bin/UltraFastYT bin/rytm bin/ryt uninstall.sh THIRD_PARTY_NOTICES.md share/icons/hicolor/scalable/apps/ultrafastyt.svg; do
    echo new > "$payload/$file"
done
for tool in dirname mkdir mktemp install mv rm sed cat awk tr sort chmod ln; do
    printf '#!/bin/bash\nexec %q "$@"\n' "$(type -P "$tool")" > "tools/$tool"
done
cat > tools/uname <<'EOF'
#!/bin/bash
if [[ $1 == -s ]]; then echo "$platform"; else echo x86_64; fi
EOF
cat > tools/ldd <<'EOF'
#!/bin/bash
echo "$1" >> probes
[[ -f $1 && $(< "$1") == new && $LC_ALL == C ]] || exit 2
echo "$response" >&2
exit "$status"
EOF
chmod +x tools/*
export platform=Linux response='' status=0
run() {
    : > probes
    result=0
    PATH="$tmp/tools" "$BASH" "$root/scripts/install.sh" --local "$payload" \
        --install-dir "$prefix" --version 1.0 --no-path --no-startup >out 2>err || result=$?
}
trap 'echo "Failed at line $LINENO" >&2; cat out err >&2' ERR
success() {
    [[ $result == 0 ]]
    grep -q 'UltraFastYT installed' out
    [[ $(< "$prefix/bin/UltraFastYT") == new ]]
}
reject() {
    [[ $result != 0 && ! -s out ]]
    grep -q 'GLIBC_2.38' err
    [[ ! -e $XDG_DATA_HOME/applications/ultrafastyt.desktop ]]
    [[ ! -e $prefix/.ultrafastyt-install ]]
}

response="/lib/libc.so.6: version \`GLIBC_2.38' not found (required by UltraFastYT)"
status=1
run
reject
[[ ! -e $prefix/bin/UltraFastYT ]]
mkdir -p "$prefix/bin"
echo old > "$prefix/bin/UltraFastYT"
echo old > "$prefix/bin/rytm"
echo old > "$prefix/uninstall.sh"
status=0
response="libc.so.6: version 'GLIBC_2.38' not found
libfoo.so => not found"
run
reject
[[ $(< "$prefix/bin/UltraFastYT") == old && $(< "$prefix/bin/rytm") == old && $(< "$prefix/uninstall.sh") == old ]]

response='libc.so.6 => /lib/libc.so.6'
run
success
[[ -s probes && ! -s err ]]
response='libfoo.so => not found'
status=1
run
success
grep -q 'libraries are missing: libfoo.so' err

platform=Darwin
response="libc.so.6: version 'GLIBC_2.38' not found"
run
success
[[ ! -s probes && -f $prefix/UltraFastYT.app/Contents/MacOS/UltraFastYT ]]
platform=Linux
rm tools/ldd
run
success
[[ ! -s err ]]
echo 'Installer compatibility checks passed.'
