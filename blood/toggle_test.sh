#!/bin/bash
# Checks `caelestia toggle` in a temporary home, with stand-ins for systemctl, hyprctl and both shells.
# Nothing here can reach the real desktop: PATH holds only the stand-ins, and the environment is empty.
#
# Usage: blood/toggle_test.sh     $BLOOD overrides the binary.
set -uo pipefail
BLOOD=${BLOOD:-$(cd "$(dirname "$0")" && pwd)/target/caelestia}
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
conf=$T/config
dropins=$conf/systemd/user/caelestia-shell.service.d
unit=$dropins/60-quickshell.conf
live=$conf/quickshell/caelestia
rs=$T/home/.local/bin/bygones-shell

stub() { mkdir -p "${1%/*}"; { printf '#!/bin/bash\nT=%q\n' "$T"; cat; } > "$1"; chmod +x "$1"; }
fresh() { # a desktop on the Rust shell, with both installed
    rm -rf "${T:?}"/*
    mkdir -p "$dropins" "$live/build/qml/Caelestia" "$live/build/lib"
    touch "$live/shell.qml" "$live/build/qml/Caelestia/qmldir"
    echo mine > "$dropins/50-caelestia-memory.conf"
    echo false > "$T/locked"
    echo rust > "$T/loaded"
    echo rust > "$T/up"
    # As systemd does, a restart uses what the last daemon-reload saw, and calls a crashing shell started
    stub "$T/bin/systemctl" <<'SH'
echo "$*" >> "$T/calls"
[[ ! -e $T/fail-$2 ]] || exit 1
case $2 in
    daemon-reload) if [[ -e $T/config/systemd/user/caelestia-shell.service.d/60-quickshell.conf ]]; then echo qs; else echo rust; fi > "$T/loaded" ;;
    restart) read -r up < "$T/loaded"; if [[ -e $T/crash-$up ]]; then up=none; fi; echo "$up" > "$T/up" ;;
esac
SH
    stub "$T/bin/hyprctl" <<'SH'
[[ $1 == locked && -e $T/locked ]] || exit 1
read -r locked < "$T/locked"; echo "$locked"
SH
    stub "$T/bin/qs" <<'SH'
read -r up < "$T/up"; [[ $up == qs ]] || exit 255
echo "qs: $*"
SH
    stub "$rs" <<'SH'
read -r up < "$T/up"; [[ $up == rust ]] || exit 1
echo "rust: $*"
SH
}
cli() {
    env -i HOME="$T/home" XDG_CONFIG_HOME="$conf" PATH="$T/bin" "$BLOOD" "$@" > "$T/out" 2> "$T/err"
    echo $? > "$T/exit"
}
files() { (cd "$conf" && find . -type f -exec sha256sum {} + | sort -k2); }

pass=0 fail=0
check() { # name, then a condition
    if eval "$2"; then pass=$((pass + 1)); echo "ok   $1"; else
        fail=$((fail + 1)); echo "FAIL $1"; cat "$T/out" "$T/err" "$T/calls" 2> /dev/null; fi
}
said() { [[ $(< "$T/exit") == "$1" && $(cat "$T/out" "$T/err") == $2 ]]; }
calls() { [[ $(cat "$T/calls" 2> /dev/null) == "$1" ]]; }
refused() { # name, expected message, args
    local before want=$2
    before=$(files)
    cli "${@:3}"
    check "$1" 'said "${code:-1}" "$want" && calls "" && [[ $(files) == "$before" ]]'
}
SWITCH=$'--user daemon-reload\n--user reset-failed caelestia-shell.service\n--user restart caelestia-shell.service'

fresh
before=$(files)
cli toggle
check "to Quickshell" 'said 0 "Now running Quickshell" && calls "$SWITCH" && [[ $(< "$T/up") == qs ]]'
check "the drop-in" '[[ $(grep -v "^#" "$unit") == "[Service]
Environment=QML2_IMPORT_PATH=%E/quickshell/caelestia/build/qml:
Environment=CAELESTIA_LIB_DIR=%E/quickshell/caelestia/build/lib
ExecStart=
ExecStart=/usr/bin/qs -c caelestia -n" && $(< "$dropins/50-caelestia-memory.conf") == mine ]]'
cli shell lock isLocked
check "messages go to Quickshell" 'said 0 "qs: -c caelestia ipc call lock isLocked"'
rm "$T/calls"
cli shell -r
check "shell -r restarts the service" 'said 0 "" && calls "--user restart caelestia-shell.service"'
rm "$T/calls"
cli shell -d
check "shell -d starts the service" 'said 0 "" && calls "--user start caelestia-shell.service"'
rm "$T/calls"
cli shell -d lock isLocked
check "shell -d with a message sends it" 'said 0 "qs: -c caelestia ipc call lock isLocked" && calls ""'
cli toggle
check "back to the Rust shell" 'said 0 "Now running the Rust shell" && calls "$SWITCH" && [[ $(< "$T/up") == rust && $(files) == "$before" ]]'
cli shell lock isLocked
check "messages go to the Rust shell" 'said 0 "rust: --plain lock isLocked"'

fresh
rm -r "$dropins"
cli toggle
check "without a drop-in folder" 'said 0 "Now running Quickshell" && [[ -s $unit ]]'

for shell in rust qs; do
    fresh
    if [[ $shell == qs ]]; then cli toggle; rm "$T/calls"; fi
    echo true > "$T/locked"
    refused "on $shell, locked" "*the screen is locked*" toggle
    rm "$T/locked"
    refused "on $shell, hyprctl fails" "*cannot tell whether the screen is locked*" toggle
    rm "$T/bin/hyprctl"
    refused "on $shell, no hyprctl" "*cannot tell whether the screen is locked*" toggle
done
rm "$rs"
refused "no Rust shell" "*the Rust shell is not installed*$rs" toggle
for part in shell.qml build/qml/Caelestia/qmldir build/lib; do
    fresh
    rm -r "${live:?}/$part"
    refused "no $part" "*the Quickshell version is not *$live/$part" toggle
done
fresh
before=$(files)
unshare -rm sh -c 'mount --bind /dev/null "$(readlink -f /usr/bin/qs)" && exec "$@"' sh \
    env -i HOME="$T/home" XDG_CONFIG_HOME="$conf" PATH="$T/bin" "$BLOOD" toggle > "$T/out" 2> "$T/err"
echo $? > "$T/exit"
check "no /usr/bin/qs" 'said 1 "*Quickshell is not installed*" && calls "" && [[ $(files) == "$before" ]]'
code=0 refused "toggle -h" "usage: caelestia toggle*" toggle -h
code=2 refused "toggle x" "*error:*" toggle x
code=2 refused "toggle --nope" "*error:*" toggle --nope

fresh
before=$(files)
touch "$T/crash-qs"
cli toggle
check "Quickshell crashes: back to the Rust shell" \
    'said 1 "*cannot switch to Quickshell: it does not answer*went back to the Rust shell" && [[ $(< "$T/up") == rust && $(files) == "$before" ]]'
fresh
cli toggle
before=$(files)
touch "$T/crash-rust"
cli toggle
check "the Rust shell crashes: back to Quickshell" \
    'said 1 "*cannot switch to the Rust shell: it does not answer*went back to Quickshell" && [[ $(< "$T/up") == qs && $(files) == "$before" ]]'
fresh
before=$(files)
touch "$T/fail-daemon-reload"
cli toggle
check "systemctl fails: the choice is undone and the shell left running" \
    'said 1 "*systemctl daemon-reload: exit status: 1*" && ! grep -q restart "$T/calls" && [[ $(files) == "$before" ]]'

echo "$pass passed, $fail failed"
((fail == 0))
