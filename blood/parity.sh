#!/bin/bash
# Runs each case with the Rust binary and the Blood one, each in its own fresh sandbox, and compares
# stdout, stderr, the exit code, every file left behind and every external command run.
#
# Usage: blood/parity.sh [-c] [case-name-pattern]     -c starts with empty caches
# $RUST overrides the Rust binary.
# Cases are spread over $JOBS shards (default 6), each with a private mount over the sandbox root.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source "$here/../rs/sandbox.sh"
RUST=${RUST:-$RS_DIR/target/release/caelestia}
BLOOD=$here/target/caelestia
cold=
if [[ ${1:-} == -c ]]; then cold=1; shift; fi
only=${1:-}
JOBS=${JOBS:-6}
# Stand-ins for what `shell` and `record` run, so that no case can reach the real shell or recorder.
# Files in $SB/fake steer them.
fakes() {
    # These are links to one shared shim, so replace rather than write through them
    rm -f "$1"/{qs,slurp,gpu-screen-recorder,notify-send,gdbus,wl-copy,dbus-send,xdg-open}
    cat > "$1/qs" <<'SH'
#!/bin/bash
echo "qs$(printf ' %q' "$@")" >> "$SHIM_LOG"
fake=$TMPDIR/../fake
shift 2
case $1 in
    list) if [[ -e $fake/list ]]; then cat "$fake/list"; else echo "No running instances for this config"; fi
        [[ ! -e $fake/list-fails ]] || { echo "no luck" >&2; exit 3; } ;;
    kill) rm -f "$fake/list" ;;
    log | -n) printf 'one\nCannot open: file://%s/imagecache/x.png\n\ntwo %s\nno newline' "$XDG_CACHE_HOME/caelestia" "$*" ;;
    ipc) echo "asked: $*" ;;
esac
exit "$(cat "$fake/exit" 2> /dev/null || echo 0)"
SH
    cat > "$1/slurp" <<'SH'
#!/bin/bash
echo "slurp$(printf ' %q' "$@")" >> "$SHIM_LOG"
[[ -e $TMPDIR/../fake/region ]] && cat "$TMPDIR/../fake/region"
SH
    cat > "$1/gpu-screen-recorder" <<'SH'
#!/bin/bash
echo "gpu-screen-recorder$(printf ' %q' "$@")" >> "$SHIM_LOG"
[[ ! -e $TMPDIR/../fake/exit ]] || exit "$(cat "$TMPDIR/../fake/exit")"
SH
    cat > "$1/notify-send" <<'SH'
#!/bin/bash
echo "notify-send$(printf ' %q' "$@")" >> "$SHIM_LOG"
echo 42
[[ $* != *--action* ]] || cat "$TMPDIR/../fake/action" 2> /dev/null
SH
    for c in gdbus wl-copy dbus-send xdg-open; do
        printf '#!/bin/bash\necho "%s$(printf " %%q" "$@")" >> "$SHIM_LOG"\n[[ $# != 2 ]] || cat >> "$SHIM_LOG"\n' $c > "$1/$c"
    done
    chmod +x "$1"/{qs,slurp,gpu-screen-recorder,notify-send,gdbus,wl-copy,dbus-send,xdg-open}
}
if [[ -z ${SHARD:-} ]]; then
    ensure_template
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    for ((i = 0; i < JOBS; i++)); do
        mkdir -p "$work/$i/tpl" "$work/$i/bin"
        cp -a "$BIN/." "$work/$i/bin/"
        fakes "$work/$i/bin"
        SHARD=$i JOBS=$JOBS unshare -rm sh -c '
            mount --bind "$1/tpl" "$2/tpl" && mount --rbind "$2" "$1" || exit 99
            shift 2
            exec "$@"' sh "$ROOT" "$work/$i" "$0" ${cold:+-c} "$only" > "$work/$i.txt" 2>&1 &
    done
    wait
    cat "$work"/*.txt | grep -v '^total '
    awk -v jobs="$JOBS" '/^total /{s += $2; d += $3; n++} END {printf "\nsame: %d  different: %d  (%d shards)\n", s, d, n; exit d > 0 || n != jobs}' "$work"/*.txt
    exit
fi
O=$ROOT/parity
WRAP=()
mkdir -p "$O"
pass=0 fail=0 seen=0

# Everything in the sandbox: type, mode, path, and contents or link target. Digest memos hold inode
# numbers and timestamps, so only their names count.
tree() {
    (cd "$SB" && find . -printf '%y %m %p %l\n' | sort
        find . -type f -not -path './cache/caelestia/hashes/*' -print0 | sort -z | xargs -0 sha256sum)
}
one() { # binary, output prefix, args
    local bin=$1 to=$2
    shift 2
    reset_sandbox
    [[ -z $cold ]] || rm -rf "$SB/cache/caelestia"/*
    ${SETUP:-true}
    sandbox_run "${WRAP[@]}" "$bin" "$@" > "$to.out" 2> "$to.err"
    echo $? > "$to.exit"
    sleep 0.05 # let the unwaited killall shim log itself
    sort "$LOG" > "$to.cmds"
    tree > "$to.tree"
}
case_() { # name, args
    local name=$1 bad=
    shift
    [[ $name == *$only* ]] || return 0
    ((seen++ % JOBS == SHARD)) || return 0
    one "$RUST" "$O/rust" "$@"
    one "$BLOOD" "$O/blood" "$@"
    # Only this one has `toggle`, and only its main help names Blood
    sed -i '/^Powered by Blood$/d; /^    toggle  /d' "$O/blood.out"
    sed -i "s/'toggle', //" "$O/blood.err"
    for k in out err exit cmds tree; do cmp -s "$O/rust.$k" "$O/blood.$k" || bad+=" $k"; done
    if [[ -z $bad ]]; then
        pass=$((pass + 1))
        printf 'same  %s\n' "$name"
    else
        fail=$((fail + 1))
        printf 'DIFF  %s:%s\n' "$name" "$bad"
        for k in $bad; do diff "$O/rust.$k" "$O/blood.$k" | cut -c1-240 | head -8; done
    fi
}

light() { printf '{"theme": {"enableZed": false}}' > "$SB/config/caelestia/cli.json"; }
invalid() { printf '{nope' > "$SB/config/caelestia/cli.json"; }
array() { printf '[]' > "$SB/config/caelestia/cli.json"; }
bad_section() { printf '{"theme": 3}' > "$SB/config/caelestia/cli.json"; }
bad_icon() { printf '{"theme": {"iconTheme": 3}}' > "$SB/config/caelestia/cli.json"; }
hooks() {
    printf '%s' '{"theme": {"iconThemeDark": "Tela", "discordClients": ["vesktop"], "enableCava": false, "postHook": "echo theme; env | grep ^SCHEME_ | sort"}, "wallpaper": {"postHook": "echo wall; env | grep -E \"^(SCHEME|WALL|THUMB)\" | sort"}}' > "$SB/config/caelestia/cli.json"
}
# A theme that can't be written is reported, and the rest still are
blocked() { rm -rf "$SB/config/$1" && touch "$SB/config/$1"; }
block_btop() { blocked btop; }
block_fuzzel() { blocked fuzzel; }
block_zed() { blocked zed; }
no_scheme() { rm "$SB/state/caelestia/scheme.json"; }
bad_scheme() { echo '{"name": 3}' > "$SB/state/caelestia/scheme.json"; }
no_thumb() { rm "$SB/state/caelestia/wallpaper/thumbnail.jpg"; }
# With one of the pair current, only the other can be picked
on_pair() { printf %s "$SB/walls/pair/current.jpg" > "$SB/state/caelestia/wallpaper/path.txt"; }
no_wall() { rm -r "$SB/state/caelestia/wallpaper"; }

for a in "" "-h" "-v" "--version" "-vx" "nope" "--nope" "scheme" "scheme -h" "scheme nope" "scheme -x" "scheme list -h" \
    "scheme get -h" "scheme set -h" "wallpaper -h" "shell -h" "record -h" "scheme get -nx" "scheme get --name=x" \
    "scheme get -n=x" "scheme get x" "scheme set -n nope" "scheme set -m nope" "scheme set -v nope" "scheme set -n" \
    "scheme set -m=light -v" "wallpaper -f" "wallpaper -r x -t abc" "wallpaper -t -1.5" "wallpaper x" "wallpaper -Nx"; do
    # shellcheck disable=SC2086
    case_ "args: '$a'" $a
done
for a in "" -n -f -m -v -nfmv "-n -v"; do
    # shellcheck disable=SC2086
    case_ "scheme get $a" scheme get $a
    # shellcheck disable=SC2086
    case_ "scheme list $a" scheme list $a
done
SETUP=no_scheme case_ "scheme get, no scheme.json" scheme get
SETUP=bad_scheme case_ "scheme get, bad scheme.json" scheme get
SETUP=no_wall case_ "scheme list, no wallpaper" scheme list
case_ "scheme set, no args" scheme set
case_ "scheme set same" scheme set -n dynamic
for n in catppuccin gruvbox rosepine; do case_ "scheme set $n" scheme set -n "$n"; done
case_ "scheme set light" scheme set -m light
case_ "scheme set vibrant" scheme set -v vibrant
case_ "scheme set bad flavour" scheme set --notify -f nope
case_ "scheme set flavour" scheme set -n catppuccin -f latte
case_ "scheme set bad mode" scheme set --notify -n catppuccin -f mocha -m light
SETUP=no_wall case_ "scheme set dynamic, no wallpaper" scheme set --notify -n dynamic -m light
for s in light invalid array bad_section bad_icon hooks block_btop block_fuzzel block_zed; do SETUP=$s case_ "config $s" scheme set -m dark; done

case_ "wallpaper" wallpaper
SETUP=no_wall case_ "wallpaper, none set" wallpaper
case_ "wallpaper -p" wallpaper -p
for f in b-139.jpg pink_explosion_light_4k.png Live/singularity-cosmic-vortex-moewalls-com.mp4; do
    case_ "wallpaper -p $f" wallpaper -p "$WALLS/$f"
    case_ "wallpaper -p -N $f" wallpaper -N -p "$WALLS/$f"
    case_ "wallpaper -f $f" wallpaper -f "$WALLS/$f"
done
for f in anim.gif fresh.png tiny.png; do case_ "wallpaper -f $f" wallpaper -f "$SB/media/$f"; done
case_ "wallpaper -p many" wallpaper -p "$SB/media/tiny.png" "$WALLS/b-139.jpg" "$SB/media/anim.gif" "$WALLS/b-097.jpg" "$SB/media/tiny.png"
# Formats and pixel layouts the real wallpapers don't cover
formats() {
    python3 -I - "$SB/media" "$SB/media/tiny.png" <<'PY'
import sys
from PIL import Image
d, src = sys.argv[1:]
im = Image.radial_gradient("L").resize((300, 200))
rgb = Image.merge("RGB", (im, im.transpose(0), im.rotate(90)))
rgba = rgb.copy()
rgba.putalpha(im)
rgb.save(d + "/lossy.webp", quality=70)
rgb.save(d + "/lossless.webp", lossless=True)
rgba.save(d + "/alpha.webp", quality=70)
rgb.save(d + "/plain.tiff")
rgb.save(d + "/lzw.tif", compression="tiff_lzw")
im.save(d + "/grey.tiff")
rgba.save(d + "/alpha.png")
rgb.quantize(16).save(d + "/palette.png")
im.save(d + "/grey.png")
im.convert("I;16").point(lambda v: v * 257).save(d + "/grey16.png")
im.save(d + "/grey.jpg")
rgb.save(d + "/progressive.jpg", progressive=True, quality=80)
rgb.save(d + "/s444.jpg", subsampling=0)
rgb.convert("CMYK").save(d + "/cmyk.jpg")
rgb.resize((90, 60)).save(d + "/small.webp", lossless=True)
rgb.save(d + "/wrong-name.png", "JPEG")
PY
}
for f in lossy.webp lossless.webp alpha.webp small.webp plain.tiff lzw.tif grey.tiff alpha.png palette.png grey.png grey16.png \
    grey.jpg progressive.jpg s444.jpg cmyk.jpg wrong-name.png; do
    SETUP=formats case_ "wallpaper -p format $f" wallpaper -p "$SB/media/$f"
done
case_ "wallpaper -p missing" wallpaper -p "$SB/media/tiny.png" /nope.png
case_ "wallpaper -f missing" wallpaper -f /nope.png
case_ "wallpaper -f not an image" wallpaper -f "$SB/walls/pair/notes.txt"
SETUP=on_pair case_ "wallpaper -r pair" wallpaper -r "$SB/walls/pair" -t 0.5
case_ "wallpaper -r only" wallpaper -n -r "$SB/walls/only"
huge() { mkdir "$SB/walls/huge" && ffmpeg -v error -f lavfi -i color=teal:s=7680x4320 -frames:v 1 "$SB/walls/huge/8k.png" || exit; }
SETUP=huge case_ "wallpaper -r 8K" wallpaper -r "$SB/walls/huge" -t 0
case_ "wallpaper -r missing" wallpaper -r /nope
SETUP=hooks case_ "wallpaper -f hooks" wallpaper -f "$WALLS/b-139.jpg"
SETUP=invalid case_ "wallpaper -f invalid config" wallpaper -f "$WALLS/b-139.jpg"

qs_exit() { mkdir "$SB/fake" && echo 7 > "$SB/fake/exit"; }
# Two instances with PIDs that don't exist
qs_running() { mkdir "$SB/fake" && echo '[{"pid": 4194301}, {"pid": 4194302}, {"id": "x"}]' > "$SB/fake/list"; }
qs_garbage() { mkdir "$SB/fake" && echo 'what?' > "$SB/fake/list"; }
qs_list_fails() { mkdir "$SB/fake" && touch "$SB/fake/list-fails"; }
for a in "" -d -s -l -k -r "-r -d" "-l --log-rules a=b" "--log-rules a=b" "drawers toggle launcher" "drawers" "-d x y" "--nope"; do
    # shellcheck disable=SC2086
    case_ "shell $a" shell $a
done
for a in "" -k -s -l "a b"; do
    # shellcheck disable=SC2086
    SETUP=qs_exit case_ "shell $a, qs fails" shell $a
done
for s in qs_running qs_garbage qs_list_fails; do
    SETUP=$s case_ "shell -k, $s" shell -k
    SETUP=$s case_ "shell -r, $s" shell -r
done

# A private PID namespace, kept up long enough for the supervisor to finish
WRAP=(unshare --pid --fork --kill-child --mount-proc bash -c '"$@"; r=$?; sleep 1.3; exit $r' _)
rec_fails() { mkdir "$SB/fake" && echo 9 > "$SB/fake/exit"; }
rec_region() { mkdir "$SB/fake" && echo 300x200+10+20 > "$SB/fake/region"; }
rec_args() { echo '{"record": {"extraArgs": ["-k", "hevc"]}}' > "$SB/config/caelestia/cli.json"; }
rec_bad_args() { echo '{"record": {"extraArgs": ["-k", 3]}}' > "$SB/config/caelestia/cli.json"; }
rec_bad_section() { echo '{"record": 3}' > "$SB/config/caelestia/cli.json"; }
for a in "" -s -r "-r 320x240+0+0" "-r nope" "-r 1x1+-5+-5" "-w 0x2a" "-W demo -s" "-W demo -r 1x1+0+0" -p "-p -c" "x" -w; do
    # shellcheck disable=SC2086
    case_ "record $a" record $a
done
SETUP=rec_region case_ "record -r, picked" record -r
SETUP=rec_fails case_ "record, recorder fails" record
SETUP=rec_fails case_ "record -w, recorder fails" record -w 0x2a
for s in rec_args rec_bad_args rec_bad_section; do SETUP=$s case_ "record, $s" record -s; done

# Stopping a recorder that is running. File names carry the time, so give them a fixed one.
WRAP=(unshare --pid --fork --kill-child --mount-proc bash -c '
    mkdir -p "$XDG_STATE_HOME/caelestia/record"
    echo 41 > "$XDG_STATE_HOME/caelestia/record/notifid.txt"
    bash -c "exec -a /x/gpu-screen-recorder bash -c \"trap \\\"echo done > \\\\\\\"\$XDG_STATE_HOME/caelestia/record/recording.mp4\\\\\\\"; exit\\\" TERM; while :; do sleep 0.01; done\"" 2> /dev/null &
    sleep 0.2
    "$@"; r=$?
    sleep 0.4
    for f in "$XDG_VIDEOS_DIR"/Recordings/*; do [[ ! -e $f ]] || mv "$f" "$XDG_VIDEOS_DIR/Recordings/saved.mp4"; done
    sed -i -E "s/recording_[0-9_-]+/recording_TIME/g" "$SHIM_LOG"
    exit $r' _)
act() { mkdir "$SB/fake" && echo "$1" > "$SB/fake/action"; }
watch_it() { act watch; }
open_it() { act open; }
delete_it() { act delete; }
case_ "record, stop" record
case_ "record -c, stop" record -c
for s in watch_it open_it delete_it; do SETUP=$s case_ "record, stop and $s" record; done

echo "total $pass $fail"
