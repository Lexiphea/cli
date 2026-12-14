#!/bin/bash
# Median wall time of the caelestia binary for the hot commands, with warm caches. Runs inside the sandbox.
# Usage: rs/bench.sh [runs] [binary]   (default 21 runs, rs/target/release/caelestia)
set -euo pipefail
source "$(dirname "$0")/sandbox.sh"
RUNS=${1:-21}
RS=${2:-$RS_BIN}
ensure_template
reset_sandbox

# Two random draws don't warm a whole directory. Prime every candidate, including
# the file stamps that let the CLI reuse a thumbnail without hashing the source.
sandbox_run bash -eu -c '
    shopt -s nocasematch
    while IFS= read -r -d "" file; do
        case "$file" in
            *.jpg|*.jpeg|*.png|*.webp|*.tif|*.tiff|*.gif|*.mp4|*.mkv|*.webm|*.mov|*.avi)
                "$1" wallpaper -p "$file" >/dev/null ;;
        esac
    done < <(find "$2" "$3" -xtype f -print0)
' bash "$RS" "$WALLS" "$SB/walls/pair"

cmds=(
    "scheme get"
    "scheme list"
    "scheme set --notify -m dark"
    "wallpaper -p $WALLS/wallhaven-rq6qp7.jpg"
    "wallpaper -f $WALLS/wallhaven-rq6qp7.jpg"
    "wallpaper -f $WALLS/Live/singularity-cosmic-vortex-moewalls-com.mp4"
    "wallpaper -r $SB/walls/pair -n"
    "wallpaper -r $WALLS"
)

# Timer runs inside the namespace, so the spawn floor is measured the same way.
# It prints the median of RUNS runs in ms, after 2 untimed warm-up runs.
timer='
import subprocess, sys, time, statistics
runs, cmd = int(sys.argv[1]), sys.argv[2:]
ts = []
for i in range(runs + 2):
    t = time.perf_counter_ns()
    subprocess.run(cmd, stdout=subprocess.DEVNULL, check=True)
    if i >= 2:
        ts.append((time.perf_counter_ns() - t) / 1e6)
print(f"{statistics.median(ts):.2f}")
'
median() { sandbox_run python3 -I -c "$timer" "$RUNS" "$@"; }

printf '%-62s %8s\n' command ms
printf '%-62s %8s\n' "(spawn floor: /usr/bin/true)" "$(median /usr/bin/true)"
for c in "${cmds[@]}"; do
    # shellcheck disable=SC2086
    elapsed=$(median "$RS" $c)
    printf '%-62s %8s\n' "${c/$WALLS\//}" "$elapsed"
done
