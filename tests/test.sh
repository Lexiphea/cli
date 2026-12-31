#!/bin/bash
# End-to-end checks of the bygones binary in the sandbox (see sandbox.sh): cold and warm caches,
# concurrent changes and command-line errors.
#
# Usage: tests/test.sh     REBUILD=1 rebuilds the sandbox template.
set -uo pipefail
source "$(dirname "$0")/sandbox.sh"
state=$SB/state/bygones

[[ -x $CLI ]] || { echo "build first: ./build" >&2; exit 1; }
ensure_template

pass=0 fail=0
check() { # name, then a command that must succeed
    local name=$1
    shift
    if "$@"; then
        pass=$((pass + 1))
        printf 'ok   %s\n' "$name"
    else
        fail=$((fail + 1))
        printf 'FAIL %s\n' "$name"
    fi
}
run() { sandbox_run "$CLI" "$@" > "$ROOT/stdout" 2> "$ROOT/stderr"; echo $? > "$ROOT/exit"; }
exit_is() { [[ $(cat "$ROOT/exit") == "$1" ]]; }
stdout_has() { grep -q -- "$1" "$ROOT/stdout"; }
# Cache dir of a still image
wall_cache() { echo "$SB/cache/bygones/wallpapers/$(sha256sum < "$1" | cut -d' ' -f1)"; }
# scheme.json and the Hyprland theme carry the same colours
consistent() {
    python3 -I - "$state/scheme/scheme.json" "$SB/config/hypr/scheme/current.lua" << 'PY'
import json, re, sys
bg = json.load(open(sys.argv[1]))["colours"]["background"]
sys.exit(re.search(r'background = "(\w+)"', open(sys.argv[2]).read()).group(1) != bg)
PY
}
scheme_is() { [[ $(python3 -I -c 'import json, sys; s = json.load(open(sys.argv[1])); print(s["name"], s["flavour"], s["mode"], s["variant"])' "$state/scheme/scheme.json") == "$1" ]]; }

reset_sandbox
run wallpaper -f "$SB/media/fresh.png"
c=$(wall_cache "$SB/media/fresh.png")
check "cold wallpaper -f: caches filled (thumbnail, smart options, colours), then applied" \
    eval 'exit_is 0 && [[ -s $c/thumbnail.jpg && -s $c/smart.json ]] && [[ $(cat "$state/wallpaper/path.txt") == "$SB/media/fresh.png" ]] && consistent'
run wallpaper -f "$SB/media/fresh.png"
check "warm wallpaper -f" eval 'exit_is 0 && consistent'

reset_sandbox
old=$(wall_cache "$WALLS/b-139.jpg")/thumbnail.jpg
ln -sf "$old" "$state/wallpaper/thumbnail.jpg"
cp "$old" "$ROOT/old-thumbnail"
run wallpaper -f "$SB/media/fresh.png"
check "the thumbnail is a copy of the cached one, and replaces a link without writing through it" \
    eval 'exit_is 0 && [[ ! -L $state/wallpaper/thumbnail.jpg ]] && cmp -s "$state/wallpaper/thumbnail.jpg" "$c/thumbnail.jpg" && cmp -s "$old" "$ROOT/old-thumbnail"'
rm -rf "$SB/cache/bygones"
mode=light
if grep -q '"mode": "light"' "$state/scheme/scheme.json"; then mode=dark; fi
run scheme set -m "$mode"
check "a dynamic scheme's mode still changes after the cache is cleared" \
    eval 'exit_is 0 && grep -q "\"name\": \"dynamic\".*\"mode\": \"$mode\"" "$state/scheme/scheme.json" && consistent'

write_scheme() { # name, flavour, mode, variant
    printf '{"name": "%s", "flavour": "%s", "mode": "%s", "variant": "%s", "colours": {"background": "123456"}}' "$@" > "$state/scheme/scheme.json"
}
reset_sandbox
write_scheme dynamic default dark tonalspot
rm -rf "$SB/cache/bygones/schemes"
run scheme set -m light
check "uncached mode: colours generated, then applied" eval 'exit_is 0 && scheme_is "dynamic default light tonalspot" && consistent'

# An older version may have left a fixed scheme, or a flavour or variant that can't be picked any more
background() { python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["colours"]["background"])' "$state/scheme/scheme.json"; }
for wall in "a wallpaper" "no wallpaper"; do
    for old in "gruvbox hard dark tonalspot" "dynamic hard dark tonalspot" "dynamic default dark vibrant"; do
        for mode in dark light; do
            reset_sandbox
            [[ $wall == a* ]] || rm -r "$state/wallpaper"
            # shellcheck disable=SC2086
            write_scheme $old
            run scheme get -n
            check "$old, $wall: scheme get still works" eval 'exit_is 0 && stdout_has "^${old%% *}$" && [[ $(background) == 123456 ]]'
            run scheme set --notify -m $mode
            check "$old, $wall: -m $mode moves to dynamic colours" \
                eval 'exit_is 0 && scheme_is "dynamic default $mode tonalspot" && [[ $(background) != 123456 ]] && consistent && ! grep -q ^notify-send "$LOG"'
        done
    done
    reset_sandbox
    [[ $wall == a* ]] || rm -r "$state/wallpaper"
    write_scheme gruvbox hard dark tonalspot
    run wallpaper -N -p "$SB/media/fresh.png"
    check "a fixed scheme, $wall: a preview is dynamic and changes nothing" \
        eval 'exit_is 0 && stdout_has "\"name\": \"dynamic\", \"flavour\": \"default\"" && [[ $(background) == 123456 ]]'
    run wallpaper -N -f "$SB/media/fresh.png"
    check "a fixed scheme, $wall: wallpaper -f moves to dynamic colours" \
        eval 'exit_is 0 && scheme_is "dynamic default dark tonalspot" && [[ $(background) != 123456 ]] && consistent'
    for text in "" '{"name": 3}'; do
        reset_sandbox
        [[ $wall == a* ]] || rm -r "$state/wallpaper"
        write_scheme dynamic default light tonalspot
        run scheme set -m dark
        want=$(background)
        if [[ $text ]]; then echo "$text" > "$state/scheme/scheme.json"; else rm "$state/scheme/scheme.json"; fi
        run scheme get -m
        check "scheme.json ${text:-missing}, $wall: dark colours" \
            eval 'exit_is 0 && stdout_has "^dark$" && scheme_is "dynamic default dark tonalspot" && [[ $(background) == "$want" ]]'
    done
done
reset_sandbox
ln -sf scheme.json "$state/scheme/scheme.json"
run scheme get -m
check "an unreadable scheme.json is reported and replaced" \
    eval 'exit_is 0 && stdout_has "^dark$" && grep -q "cannot read .*/scheme.json" "$ROOT/stderr" && scheme_is "dynamic default dark tonalspot"'
reset_sandbox
rm -rf "$SB/cache/bygones/hashes"
touch "$SB/cache/bygones/hashes"
run wallpaper -p "$SB/media/fresh.png"
check "a hash that can't be saved is reported, and the preview still works" \
    eval 'exit_is 0 && stdout_has "\"colours\"" && grep -q "cannot save .*/hashes/" "$ROOT/stderr"'
# shellcheck disable=SC2016
sandbox_run sh -c 'sleep .2; exec "$0" "$@"' "$CLI" wallpaper -p "$SB/media/fresh.png" > "$ROOT/stdout" 2> >(:); echo $? > "$ROOT/exit"
check "a warning nobody reads doesn't end the preview" eval 'exit_is 0 && stdout_has "\"colours\""'
reset_sandbox
write_scheme dynamic default dark tonalspot
echo broken > "$state/wallpaper/thumbnail.jpg"
run scheme set --notify -m light
check "scheme set --notify reports a failure" eval 'exit_is 1 && grep -q "^notify-send .*-u critical" "$LOG"'
for args in "-n gruvbox" "-f hard" "-v vibrant" -r; do
    # shellcheck disable=SC2086
    run scheme set $args
    check "scheme set $args: usage error" exit_is 2
done
run scheme list
check "scheme list: usage error" exit_is 2

reset_sandbox
run wallpaper -p "$SB/media/anim.gif"
check "wallpaper -p on a GIF prints a scheme" eval 'exit_is 0 && stdout_has "\"colours\""'

reset_sandbox
cp "$state/scheme/scheme.json" "$ROOT/original-scheme"
cp "$state/wallpaper/path.txt" "$ROOT/original-wall"
cp "$SB/media/fresh.png" "$SB/media/with space.png"
previews=("$SB/media/with space.png" "$SB/media/anim.gif" "$SB/media/tiny.png" "$SB/media/anim.gif")
for flag in smart no-smart; do
    opts=()
    if [[ $flag == no-smart ]]; then opts=(-N); fi
    run wallpaper --print "${previews[@]}" "${opts[@]}"
    check "batch preview succeeds ($flag)" exit_is 0
    cp "$ROOT/stdout" "$ROOT/batch"
    : > "$ROOT/singles"
    for path in "${previews[@]}"; do
        run wallpaper "${opts[@]}" -p "$path"
        cat "$ROOT/stdout" >> "$ROOT/singles"
    done
    check "batch preserves argument order, spaces and duplicates ($flag)" \
        eval '[[ $(wc -l < "$ROOT/batch") == 4 ]] && cmp -s "$ROOT/singles" "$ROOT/batch"'
done
check "batch preview leaves scheme and wallpaper unchanged" \
    eval 'cmp -s "$state/scheme/scheme.json" "$ROOT/original-scheme" && cmp -s "$state/wallpaper/path.txt" "$ROOT/original-wall"'
run wallpaper -p "${previews[0]}"
cp "$ROOT/stdout" "$ROOT/first"
run wallpaper -p "${previews[0]}" "$SB/media/missing.png" "${previews[1]}" "$SB/media/also-missing.png"
check "batch reports the first error and prints only the preceding previews" \
    eval 'exit_is 1 && grep -q "/missing.png" "$ROOT/stderr" && cmp -s "$ROOT/stdout" "$ROOT/first"'
run wallpaper -f "${previews[0]}" "${previews[1]}"
check "wallpaper -f still rejects multiple paths" exit_is 2

reset_sandbox
link=$SB/media/preview.png
hashes=$SB/cache/bygones/hashes
rm -rf "$hashes"
ln -s fresh.png "$link"
run wallpaper -p "$link"
cp "$ROOT/stdout" "$ROOT/preview"
run wallpaper -f "$link"
memos=("$hashes"/*)
check "preview and apply share one digest through a symlink" \
    eval 'exit_is 0 && [[ ${#memos[@]} == 1 && -s ${memos[0]} && $(cat "$state/wallpaper/path.txt") == "$SB/media/fresh.png" ]]'
ln -sfn tiny.png "$link"
run wallpaper -p "$link"
cp "$ROOT/stdout" "$ROOT/retargeted"
run wallpaper -p "$SB/media/tiny.png"
check "a retargeted link previews the new file" \
    eval 'exit_is 0 && cmp -s "$ROOT/stdout" "$ROOT/retargeted" && ! cmp -s "$ROOT/preview" "$ROOT/retargeted"'

# A copy of a cached wallpaper has no digest yet, so a helper starts to decode it. Once the digest is known,
# the helper's forks must be killed too, or they keep stdout open. One may finish first, so try a few times.
no_stray_forks() {
    reset_sandbox
    sandbox_run python3 -I - "$CLI" "$SB/walls/pair/current.jpg" << 'PY'
import ctypes, os, subprocess, sys
ctypes.CDLL(None).prctl(36, 1, 0, 0, 0)  # PR_SET_CHILD_SUBREAPER: adopt them
for _ in range(5):
    os.utime(sys.argv[2])
    if subprocess.run([sys.argv[1], "wallpaper", "-p", sys.argv[2]], stdout=subprocess.DEVNULL).returncode != 0: break
    finished = False
    try:
        while True: finished |= os.wait()[1] == 0
    except ChildProcessError: pass
    if not finished: sys.exit(0)
sys.exit(1)
PY
}
check "a cached preview leaves no forks decoding" no_stray_forks

# Ctrl-C must stop the helper and its forks as well, although they are in a group of their own.
interrupted_preview() {
    reset_sandbox
    sandbox_run python3 -I - "$CLI" "$SB/walls/pair/current.jpg" "$SB/cache/bygones/wallpapers" << 'PY'
import ctypes, os, shutil, signal, subprocess, sys, time
ctypes.CDLL(None).prctl(36, 1, 0, 0, 0)  # PR_SET_CHILD_SUBREAPER: adopt them
signal.signal(signal.SIGINT, signal.SIG_DFL)  # Ignored in a background job
shutil.rmtree(sys.argv[3])
forks = 0
for i in range(40):
    os.utime(sys.argv[2])
    p = subprocess.Popen([sys.argv[1], "wallpaper", "-p", sys.argv[2]], stdout=subprocess.DEVNULL)
    time.sleep(0.002 + i % 10 / 1000)
    p.send_signal(signal.SIGINT)
    gone = time.perf_counter()
    if p.wait() != -signal.SIGINT: continue
    try:
        while True:
            forks += 1
            status = os.wait()[1]
            # Killed, or it noticed by itself right at its start. One that goes on dies of SIGPIPE at its end
            if status not in (0, signal.SIGKILL) or time.perf_counter() - gone > 0.015: sys.exit("a fork went on")
    except ChildProcessError: forks -= 1
sys.exit(forks < 5)
PY
}
check "Ctrl-C leaves no forks decoding" interrupted_preview

reset_sandbox
for _ in 1 2 3; do
    sandbox_run "$CLI" scheme set -m dark > /dev/null &
    sandbox_run "$CLI" scheme set -m light > /dev/null &
    wait
    consistent || break
done
check "concurrent scheme set: state and themes match" consistent

reset_sandbox
run wallpaper -r "$SB/walls/pair" -t 0.5
check "wallpaper -r -t works" eval 'exit_is 0 && consistent'
RUN_ENV=(HYPRLAND_INSTANCE_SIGNATURE=)
run wallpaper -r "$SB/walls/pair"
RUN_ENV=()
check "wallpaper -r without Hyprland: clear error" eval 'exit_is 1 && grep -q "use -n" "$ROOT/stderr"'
set_current_wall "$SB/walls/video/current.jpg"
run wallpaper -r "$SB/walls/video"
check "wallpaper -r skips the current wallpaper and ones too small" \
    eval 'exit_is 0 && [[ $(cat "$state/wallpaper/path.txt") == */singularity-cosmic-vortex-moewalls-com.mp4 ]]'
set_current_wall "$SB/walls/only/current.jpg"
run wallpaper -r "$SB/walls/only"
check "wallpaper -r with only the current wallpaper: error" eval 'exit_is 1 && grep -q "empty sequence" "$ROOT/stderr"'

reset_sandbox
small=$SB/walls/small
multi=$SB/walls/multi
mkdir -p "$small" "$multi"
ffmpeg -v error -f lavfi -i color=s=96x64 -frames:v 1 -c:v mpeg4 "$small/test.mp4" || exit 1
ffmpeg -v error -i "$small/test.mp4" -map 0:v -map 0:v -c copy "$multi/test.mp4" || exit 1
memo=$SB/cache/bygones/hashes/$(printf '%s' "$small/test.mp4" | sha256sum | cut -d' ' -f1)
run wallpaper -r "$small"
check "undersized MP4 skipped before hashing or decoding" \
    eval 'exit_is 1 && grep -q "No valid wallpapers" "$ROOT/stderr" && ! grep -q "^ffmpeg " "$LOG" && [[ ! -e $memo ]]'
run wallpaper -r "$multi"
check "multiple video tracks use the decoded frame for size" \
    eval 'exit_is 1 && grep -q "^ffmpeg .*multi/test.mp4" "$LOG" && grep -q "No valid wallpapers" "$ROOT/stderr"'
run wallpaper -r "$small" -t 0
check "lower threshold accepts the same MP4" \
    eval 'exit_is 0 && [[ -s $memo && $(cat "$state/wallpaper/path.txt") == "$small/test.mp4" ]] && consistent'

# A TIFF that is too small is skipped by its header, whichever way it is turned. Others are up to ffmpeg.
reset_sandbox
mkdir "$SB/walls/tiff"
ffmpeg -v error -f lavfi -i testsrc2=s=1500x700 -frames:v 1 "$SB/walls/tiff/small.tif"
run wallpaper -r "$SB/walls/tiff" -t 0.8
small=$(cat "$ROOT/exit") tried=$(grep -c ^ffmpeg "$LOG")
run wallpaper -r "$SB/walls/tiff" -t 0.2
check "undersized TIFF skipped without decoding" \
    eval '[[ $small == 1 && $tried == 0 ]] && exit_is 0 && grep -q ^ffmpeg "$LOG"'

# Some filesystems can't map files. A seccomp filter answers ENODEV like them, for any map of a file.
unmappable() {
    sandbox_run python3 -I - "$CLI" "$@" << 'PY'
import ctypes, os, struct, sys
op = lambda code, jt, jf, k: struct.pack("HBBI", code, jt, jf, k)
code = b"".join([op(0x20, 0, 0, 0), op(0x15, 0, 3, 9), op(0x20, 0, 0, 48), op(0x15, 1, 0, 0xffffffff), op(6, 0, 0, 0x50000 | 19), op(6, 0, 0, 0x7fff0000)])
buf = ctypes.create_string_buffer(code)
prog = struct.pack("HxxxxxxQ", len(code) // 8, ctypes.addressof(buf))
libc = ctypes.CDLL(None)
if libc.prctl(38, 1, 0, 0, 0) or libc.prctl(22, 2, prog): sys.exit("no seccomp")
os.execv(sys.argv[1], sys.argv[1:])
PY
}
if [[ $(uname -m) == x86_64 ]]; then
    reset_sandbox
    mkdir "$SB/walls/webp"
    ffmpeg -v error -i "$SB/walls/pair/current.jpg" -c:v libwebp -quality 100 "$SB/walls/webp/big.webp"
    run wallpaper -p "$SB/walls/webp/big.webp"
    unmappable wallpaper -r "$SB/walls/webp" -t 0.2 2> "$ROOT/stderr"
    check "wallpaper -r reads a file that can't be mapped" \
        eval '[[ $(cat "$state/wallpaper/path.txt") == */big.webp ]]'
fi

reset_sandbox
video=$SB/walls/video/vortex.mp4
vc=$(wall_cache "$video")
run wallpaper -p "$video"
cp "$ROOT/stdout" "$ROOT/video-preview"
cp "$vc/size.txt" "$ROOT/video-size"
rm "$vc/size.txt"
: > "$LOG"
run wallpaper -p "$video"
check "a video preview reuses an older thumbnail without size metadata" \
    eval 'exit_is 0 && cmp -s "$ROOT/stdout" "$ROOT/video-preview" && ! grep -q "^ffmpeg " "$LOG"'
run wallpaper -f "$video"
check "applying the video also skips decoding" eval 'exit_is 0 && ! grep -q "^ffmpeg " "$LOG"'
set_current_wall "$SB/walls/video/current.jpg"
run wallpaper -r "$SB/walls/video"
check "filtered random selection restores the missing video dimensions" \
    eval 'exit_is 0 && cmp -s "$vc/size.txt" "$ROOT/video-size" && grep -q "^ffmpeg -nofind_stream_info " "$LOG"'

# Simulate ffmpeg accepting the option but producing no frame. A normal
# decode must still give the same thumbnail and scheme.
mkdir "$SB/tmp/fallback"
cat > "$SB/tmp/fallback/ffmpeg" <<'SH'
#!/bin/sh
if [ "$1" = -nofind_stream_info ]; then
    echo quick >> "$SHIM_LOG"
    exit 0
fi
echo normal >> "$SHIM_LOG"
exec /usr/bin/ffmpeg "$@"
SH
chmod +x "$SB/tmp/fallback/ffmpeg"
rm "$vc/thumbnail.jpg"
RUN_ENV=(PATH="$SB/tmp/fallback:$BIN:/usr/bin")
run wallpaper -p "$video"
RUN_ENV=()
check "an empty fast decode falls back to normal stream probing" \
    eval 'exit_is 0 && grep -qx quick "$LOG" && grep -qx normal "$LOG" && cmp -s "$ROOT/stdout" "$ROOT/video-preview"'

reset_sandbox
ffmpeg -v error -f lavfi -i testsrc2=s=320x180:d=0.1 -pix_fmt yuv420p10le -c:v ffv1 "$SB/media/10-bit.mkv"
run wallpaper -p "$SB/media/10-bit.mkv"
check "a video with 10 bits per colour gives a preview" eval 'exit_is 0 && stdout_has "\"name\": \"dynamic\""'

reset_sandbox
run scheme set --mod dark
check "abbreviated option: usage error" eval 'exit_is 2 && grep -q "unrecognized arguments: --mod" "$ROOT/stderr"'
run wallpaper -f
check "missing value: usage error" eval 'exit_is 2 && grep -q "expected one argument" "$ROOT/stderr"'
run wallpaper -h
check "wallpaper -h prints help" eval 'exit_is 0 && stdout_has "usage: bygones wallpaper"'
run --version
check "--version" eval 'exit_is 0 && stdout_has "^bygones-cli 1"'
sandbox_run "$CLI" --version > /dev/full 2> "$ROOT/stderr"; echo $? > "$ROOT/exit"
check "output that can't be written: error" eval 'exit_is 1 && grep -q "cannot write the output: No space left" "$ROOT/stderr"'
{ sleep .2; sandbox_run "$CLI" --version 2> "$ROOT/stderr"; echo $? > "$ROOT/exit"; } | true
check "output nobody reads any more: no error" eval 'exit_is 0 && [[ ! -s $ROOT/stderr ]]'

# Of the changes made while a browser is still busy, one more refresh finds the last.
chromium_burst() {
    reset_sandbox
    sandbox_run timeout -k 1 8 unshare --pid --fork --kill-child --mount-proc bash -eu -s -- "$CLI" <<'TEST'
mount -t tmpfs tmpfs /etc
policy=/etc/chromium/policies/managed/bygones.json
mkdir -p "$(dirname $policy)" "$TMPDIR/browser"
echo '{"theme": {"enableTerm": false}}' > "$XDG_CONFIG_HOME/bygones/cli.json"
printf '#!/bin/sh\nshift\nexec "$@"\n' > "$TMPDIR/browser/sudo"
cat > "$TMPDIR/browser/chromium" <<'SH'
#!/bin/sh
cat /etc/chromium/policies/managed/bygones.json > "$TMPDIR/saw.$$"
echo >> "$TMPDIR/starts"
until [ -e "$TMPDIR/release" ]; do sleep .01; done
SH
chmod +x "$TMPDIR"/browser/*
export PATH="$TMPDIR/browser:$PATH"
"$1" scheme set -m light
until [[ -e $TMPDIR/starts ]]; do sleep .01; done
for mode in dark light dark light dark; do "$1" scheme set -m $mode; done
sleep .2
[[ $(wc -l < "$TMPDIR/starts") == 1 ]]
touch "$TMPDIR/release"
while pgrep -f refresh-platform-policy > /dev/null; do sleep .01; done
[[ $(wc -l < "$TMPDIR/starts") == 2 ]]
cmp "$(ls -t "$TMPDIR"/saw.* | head -1)" $policy
TEST
}
check "a burst of scheme changes starts one browser at a time, and the last colour wins" chromium_burst

# If a window is opened meanwhile, the refresh becomes the browser. Later changes must not wait for it.
chromium_stays() {
    reset_sandbox
    sandbox_run timeout -k 1 8 unshare --pid --fork --kill-child --mount-proc bash -eu -s -- "$CLI" <<'TEST'
mount -t tmpfs tmpfs /etc
policy=/etc/chromium/policies/managed/bygones.json
mkdir -p "$(dirname $policy)" "$TMPDIR/browser"
echo '{"theme": {"enableTerm": false}}' > "$XDG_CONFIG_HOME/bygones/cli.json"
printf '#!/bin/sh\nshift\nexec "$@"\n' > "$TMPDIR/browser/sudo"
cat > "$TMPDIR/browser/chromium" <<'SH'
#!/bin/sh
echo >> "$TMPDIR/starts"
[ "$(wc -l < "$TMPDIR/starts")" != 1 ] || exec sleep 60
SH
chmod +x "$TMPDIR"/browser/*
export PATH="$TMPDIR/browser:$PATH"
"$1" scheme set -m light
until [[ -e $TMPDIR/starts ]]; do sleep .01; done
sleep 2.5
for i in 2 3; do
    "$1" scheme set -m $([[ $i == 2 ]] && echo dark || echo light)
    sleep .5
    [[ $(wc -l < "$TMPDIR/starts") == $i ]]
done
TEST
}
check "a browser that stays open doesn't hold up later refreshes" chromium_stays

# A browser that hangs until it is told to go on, with a private /etc for its policy.
chromium_refresh() {
    reset_sandbox
    sandbox_run timeout -k 1 5 unshare --pid --fork --kill-child --mount-proc bash -eu -s -- "$CLI" <<'TEST'
mount -t tmpfs tmpfs /etc
mkdir -p /etc/chromium/policies/managed "$TMPDIR/browser"
echo '{}' > "$XDG_CONFIG_HOME/bygones/cli.json"
mkfifo "$TMPDIR/release" "$TMPDIR/refreshed"
cat > "$TMPDIR/browser/chromium" <<'SH'
#!/bin/sh
read -r _ < "$TMPDIR/release"
echo "$*" > "$TMPDIR/refreshed"
SH
chmod +x "$TMPDIR/browser/chromium"
export PATH="$TMPDIR/browser:$PATH"
# Neither the captured output nor the theme lock may stay with the browser
output=$("$1" scheme set -m light 2>&1)
[[ -z $output ]]
"$1" scheme set -m dark
[[ $(grep -c '^sudo -n tee /etc/chromium/' "$SHIM_LOG") == 2 ]]
echo go > "$TMPDIR/release"
read -r args < "$TMPDIR/refreshed"
[[ $args == "--refresh-platform-policy --no-startup-window" ]]
TEST
}
check "a hanging browser holds up neither this scheme change nor the next" chromium_refresh

# Each of these hangs in its own home, while the next scheme change waits for the same lock.
stuck_tools() {
    reset_sandbox
    sandbox_run timeout -k 1 15 unshare --pid --fork --kill-child --mount-proc bash -eu -s -- "$CLI" <<'TEST'
mkdir "$TMPDIR/stuck"
printf '#!/bin/sh\nexec sleep 60\n' > "$TMPDIR/stuck/dconf"
chmod +x "$TMPDIR/stuck/dconf"
home() {
    export XDG_CONFIG_HOME="$TMPDIR/$1/config" XDG_STATE_HOME="$TMPDIR/$1/state"
    mkdir -p "$XDG_CONFIG_HOME/bygones" "$XDG_STATE_HOME"
    echo "{\"theme\": {\"enableTerm\": false, \"enableChromium\": false$2}}" > "$XDG_CONFIG_HOME/bygones/cli.json"
}
# A hook can take as long as it likes, but not the lock
hook() (
    home hook ', "postHook": "touch $XDG_STATE_HOME/hooked; exec sleep 60"'
    "$1" scheme set -m light &
    until [[ -e $XDG_STATE_HOME/hooked ]]; do sleep .01; done
    home hook ''
    timeout 2 "$1" scheme set -m dark
    kill -0 $!
)
dconf() (
    home dconf ''
    PATH="$TMPDIR/stuck:$PATH" "$1" scheme set -m light 2> "$TMPDIR/dconf.err" &
    sleep .2
    timeout 8 "$1" scheme set -m dark
    wait $!
    grep -q 'apply_gtk().*timed out' "$TMPDIR/dconf.err"
)
# Hyprland's queue is full too, so that not even connecting works
hyprland() (
    home hyprland ''
    export XDG_RUNTIME_DIR="$TMPDIR/rt" HYPRLAND_INSTANCE_SIGNATURE=stuck
    mkdir -p "$XDG_RUNTIME_DIR/hypr/stuck"
    python3 -I - "$XDG_RUNTIME_DIR/hypr/stuck/.socket.sock" <<'PY' &
import socket, sys, time
s = socket.socket(socket.AF_UNIX)
s.bind(sys.argv[1])
s.listen(1)
time.sleep(60)
PY
    until [[ -S $XDG_RUNTIME_DIR/hypr/stuck/.socket.sock ]]; do sleep .01; done
    for mode in light dark light dark; do
        timeout 3 "$1" scheme set -m $mode 2> "$TMPDIR/hyprland.err"
        grep -q 'apply_hypr().*timed out' "$TMPDIR/hyprland.err"
    done
    [[ -e $XDG_CONFIG_HOME/btop/themes/bygones.theme && ! -e $XDG_CONFIG_HOME/hypr/scheme/current.conf ]]
)
hook "$1" & a=$!
dconf "$1" & b=$!
hyprland "$1" & c=$!
wait $a && echo hook; wait $b && echo dconf; wait $c && echo hyprland
TEST
}
# Hooks take turns, in the order of the changes they are for
hooks_in_turn() {
    reset_sandbox
    echo '{"theme": {"enableTerm": false, "enableChromium": false, "postHook": "echo start $SCHEME_MODE >> $TMPDIR/hooks; sleep .3; echo end $SCHEME_MODE >> $TMPDIR/hooks"}}' > "$SB/config/bygones/cli.json"
    sandbox_run "$CLI" scheme set -m light &
    until [[ -e $SB/tmp/hooks ]]; do sleep .01; done
    sandbox_run "$CLI" scheme set -m dark &
    wait
    [[ $(cat "$SB/tmp/hooks") == $'start light\nend light\nstart dark\nend dark' ]]
}
check "the hooks of two quick changes don't overlap" hooks_in_turn
check "a stuck hook, dconf or Hyprland doesn't hold up the next scheme change" \
    eval '[[ $(stuck_tools) == $'"'"'hook\ndconf\nhyprland'"'"' ]]'

# A private PID namespace keeps the recorder lookup away from real processes.
record_start() {
    sandbox_run timeout -k 1 5 unshare --pid --fork --kill-child --mount-proc bash -eu -s -- "$CLI" <<'TEST'
mkdir "$TMPDIR/start"
export PATH="$TMPDIR/start:$PATH"
cd "$TMPDIR/start"
mkfifo release failure
cat > gpu-screen-recorder <<'SH'
#!/bin/sh
read -r _ < release
exit 23
SH
cat > notify-send <<'SH'
#!/bin/sh
case "$*" in
    *"Recording failed"*) echo "$*" > failure ;;
    *) echo 42 ;;
esac
SH
ln -s /usr/bin/true gdbus
chmod +x gpu-screen-recorder notify-send
# The child must not keep the command substitution open. Signal a failure
# only after the CLI has returned and saved the start notification ID.
output=$(PATH="$TMPDIR/start" "$1" record -r 320x240+0+0 2>&1)
[[ -z $output && $(cat "$XDG_STATE_HOME/bygones/record/notifid.txt") == 42 ]]
echo go > release
read -r message < failure
[[ $message == *"exit code 23"* ]]
# The portal picker must still be able to read a request after the initial launch.
cat > gpu-screen-recorder <<'SH'
#!/bin/sh
/usr/bin/sleep .05
/usr/bin/cat "$XDG_STATE_HOME/bygones/record/portal-target" > picked
SH
PATH="$TMPDIR/start" "$1" record -W test-workspace
[[ $(cat picked) == workspace:test-workspace && ! -e $XDG_STATE_HOME/bygones/record/portal-target ]]
# The desktop picker removes the request after reading it. The CLI should
# return at that point, while the supervisor can still report a failure.
cat > gpu-screen-recorder <<'SH'
#!/bin/sh
request="$XDG_STATE_HOME/bygones/record/portal-target"
/usr/bin/sleep .05
/usr/bin/cat "$request" > picked
/usr/bin/rm "$request"
read -r _ < release
exit 24
SH
output=$(PATH="$TMPDIR/start" /usr/bin/timeout .75 "$1" record -w 0x2a 2>&1)
[[ -z $output && $(cat picked) == window:0x2a && ! -e $XDG_STATE_HOME/bygones/record/portal-target ]]
echo go > release
read -r message < failure
[[ $message == *"exit code 24"* ]]
# Failure to exec the recorder still needs to propagate to the caller.
rm gpu-screen-recorder
if PATH="$TMPDIR/start" "$1" record -r 320x240+0+0 2>err; then exit 1; fi
grep -q 'cannot run gpu-screen-recorder' err
if PATH="$TMPDIR/start" "$1" record -W test-workspace 2>err; then exit 1; fi
grep -q 'cannot run gpu-screen-recorder' err
[[ ! -e $XDG_STATE_HOME/bygones/record/portal-target ]]
TEST
}
check "record reports launch errors and watches early failures after returning" record_start

# With Videos on another filesystem, saving copies the file. A recording that starts meanwhile writes to the
# usual place.
record_overlap() {
    reset_sandbox
    sandbox_run timeout -k 1 20 unshare --pid --fork --kill-child --mount-proc bash -eu -s -- "$CLI" <<'TEST'
export PATH="$TMPDIR:$PATH" BYGONES_RECORDINGS_DIR="$TMPDIR/videos"
state="$XDG_STATE_HOME/bygones/record"
mkdir -p "$state" "$BYGONES_RECORDINGS_DIR"
mount -t tmpfs tmpfs "$BYGONES_RECORDINGS_DIR"
printf '#!/bin/sh\necho 42\n' > "$TMPDIR/notify-send"
printf '#!/bin/sh\nfor id; do :; done; echo "$id" >> "$TMPDIR/closed"\n' > "$TMPDIR/gdbus"
chmod +x "$TMPDIR/notify-send" "$TMPDIR/gdbus"
mkfifo "$TMPDIR/ready"
head -c 300M /dev/zero > "$state/recording.mp4"
echo 1 > "$state/notifid.txt"
bash -c 'exec -a gpu-screen-recorder bash -c "$1"' _ '
    trap "exit 0" TERM
    echo ready > "$TMPDIR/ready"
    while :; do sleep 0.01; done
' &
read -r _ < "$TMPDIR/ready"
"$1" record &
until [[ $(ls -A "$BYGONES_RECORDINGS_DIR") ]]; do :; done
echo second > "$state/recording.mp4"
echo 2 > "$state/notifid.txt"
wait $!
# Only the first recording's notification is closed
[[ $(cat "$TMPDIR/closed") == 1 ]]
files=("$BYGONES_RECORDINGS_DIR"/*.mp4)
[[ $(stat -c %s "${files[0]}") == $((300 << 20)) && $(cat "$state/recording.mp4") == second ]]
[[ $(ls "$state"/*.mp4) == "$state/recording.mp4" ]]
# If the copy fails, the message says where the recording is
mount -t tmpfs -o size=1M tmpfs "$BYGONES_RECORDINGS_DIR"
head -c 9M /dev/zero > "$state/recording.mp4"
bash -c 'exec -a gpu-screen-recorder bash -c "$1"' _ 'trap "exit 0" TERM; echo ready > "$TMPDIR/ready"; while :; do sleep 0.01; done' &
read -r _ < "$TMPDIR/ready"
if "$1" record 2> "$TMPDIR/err"; then exit 1; fi
kept=$(sed -n 's/.*No space left on device.*It is still at //p' "$TMPDIR/err")
[[ $(stat -c %s "$kept") == $((9 << 20)) && ! $(ls -A "$BYGONES_RECORDINGS_DIR") ]]
TEST
}
check "a recording that starts while the last one is copied loses neither" record_overlap

# Block the notification action on a FIFO until the foreground command has exited.
record_stop() {
    reset_sandbox
    sandbox_run timeout -k 1 5 unshare --pid --fork --kill-child --mount-proc bash -eu -s -- "$CLI" "$@" <<'TEST'
export PATH="$TMPDIR:$PATH"
export BYGONES_RECORDINGS_DIR="$TMPDIR/saved videos"
export RECORDING="$XDG_STATE_HOME/bygones/record/recording.mp4"
mkdir -p "$(dirname "$RECORDING")"
ln -s /usr/bin/false "$TMPDIR/gpu-screen-recorder"
mkfifo "$TMPDIR/action" "$TMPDIR/opened" "$TMPDIR/ready"
cat > "$TMPDIR/notify-send" <<'SH'
#!/bin/sh
echo 42
cat "$TMPDIR/action"
SH
cat > "$TMPDIR/xdg-open" <<'SH'
#!/bin/sh
echo "$1" > "$TMPDIR/opened"
SH
chmod +x "$TMPDIR/notify-send" "$TMPDIR/xdg-open"
bash -c 'exec -a gpu-screen-recorder bash -c "$1"' _ '
    trap "echo complete >> \"$RECORDING\"; exit 0" TERM
    echo ready > "$TMPDIR/ready"
    while :; do sleep 0.01; done
' &
read -r _ < "$TMPDIR/ready"
"$1" record "${@:2}"
files=("$BYGONES_RECORDINGS_DIR"/*.mp4)
[[ $(cat "${files[0]}") == complete ]]
expected=
if [[ ${2:-} == --clipboard ]]; then
    printf -v expected 'wl-copy --type text/uri-list <<< %q' "file://${files[0]// /%20}"$'\n'
fi
[[ $(grep '^wl-copy ' "$SHIM_LOG") == "$expected" ]]
echo watch > "$TMPDIR/action"
read -r opened < "$TMPDIR/opened"
[[ $opened == "${files[0]}" ]]
TEST
}
check "record waits for file finalization and handles Watch after returning" record_stop
check "record --clipboard copies the saved file URI on stop" record_stop --clipboard

# No notification service, or one that never answers. $1: missing, or stuck at the start or at the stop.
record_silently() {
    sandbox_run timeout -k 1 12 unshare --pid --fork --kill-child --mount-proc bash -eu -s -- "$CLI" "$1" <<'TEST'
export HOME_="$TMPDIR/silent-$2" XDG_STATE_HOME="$TMPDIR/silent-$2/state" BYGONES_RECORDINGS_DIR="$TMPDIR/silent-$2/videos"
state="$XDG_STATE_HOME/bygones/record"
mkdir -p "$state" "$HOME_/bin"
export PATH="$HOME_/bin:$PATH"
if [[ $2 == missing ]]; then printf '#!/bin/sh\nexit 1\n'; else printf '#!/bin/sh\nexec sleep 60\n'; fi > "$HOME_/bin/notify-send"
cat > "$HOME_/bin/gpu-screen-recorder" <<'SH'
#!/bin/bash
exec -a gpu-screen-recorder bash -c 'trap "echo complete > \"\$XDG_STATE_HOME/bygones/record/recording.mp4\"; exit 0" TERM
    echo running > "$HOME_/running"; while :; do sleep 0.01; done'
SH
chmod +x "$HOME_"/bin/*
if [[ $2 == stop ]]; then
    gpu-screen-recorder &
    until [[ -e $HOME_/running ]]; do sleep .01; done
    if "$1" record 2> "$HOME_/err"; then exit 1; fi
    grep -q 'the recording is saved in .*notify-send' "$HOME_/err"
    [[ $(cat "$BYGONES_RECORDINGS_DIR"/*.mp4) == complete ]]
else
    echo 41 > "$state/notifid.txt"
    "$1" record -r 320x240+0+0
    # Another notification may have the old number by now
    [[ ! -e $state/notifid.txt ]]
    until [[ -e $HOME_/running ]]; do sleep .01; done
    pkill -f '^gpu-screen-recorder'
fi
echo "$2"
TEST
}
record_unnotified() {
    reset_sandbox
    for c in missing start stop; do record_silently $c > "$ROOT/silent-$c" & done
    wait
    [[ $(cat "$ROOT"/silent-{missing,start,stop}) == $'missing\nstart\nstop' ]]
}
check "record works without a notification service, and with a stuck one" record_unnotified

echo
echo "passed: $pass  failed: $fail"
exit $((fail > 0))
