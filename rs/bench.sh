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
mapfile -d '' -t previews < <(find "$WALLS" -regextype posix-extended -xtype f \
    -iregex '.*\.(jpe?g|png|webp|tiff?|gif|mp4|mkv|webm|mov|avi)' -print0)
# Allow comparisons against older single-file binaries. Keep each invocation
# below the system argument limit even for unusually large collections.
batch=1
if [[ $(sandbox_run "$RS" wallpaper -h) == *'PATH ...'* ]]; then batch=128; fi
printf '%s\0' "${previews[@]}" "$SB/walls/pair/"*.jpg |
    sandbox_run xargs -0 -n "$batch" "$RS" wallpaper -p >/dev/null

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
median() { sandbox_run uv run --no-project --offline python -I -c "$timer" "$RUNS" "$@"; }

printf '%-62s %8s\n' command ms
printf '%-62s %8s\n' "(spawn floor: /usr/bin/true)" "$(median /usr/bin/true)"
if ((batch > 1 && ${#previews[@]} > 1)); then
    # Use the same files for both timings and check every JSON line.
    sandbox_run uv run --no-project --offline python -I - "$RUNS" "$RS" "${previews[@]:0:batch}" <<'PY'
import statistics
import subprocess
import sys
import time

runs, binary, *paths = sys.argv[1:]


def preview(*files: str) -> bytes:
    return subprocess.check_output([binary, "wallpaper", "-p", *files])


times: list[list[float]] = [[], []]
for i in range(int(runs) + 1):
    results = [b"", b""]
    for batch in (i % 2, 1 - i % 2):
        start = time.perf_counter_ns()
        results[batch] = preview(*paths) if batch else b"".join(preview(p) for p in paths)
        if i:
            times[batch].append((time.perf_counter_ns() - start) / 1e6)
    if results[0] != results[1]:
        sys.exit("Batch previews differ from individual previews")
for label, samples in zip(("separate calls", "one batch"), times):
    print(f"wallpaper -p {len(paths)} files, {label}".ljust(62), f"{statistics.median(samples):8.2f}")
PY
fi
for c in "${cmds[@]}"; do
    # shellcheck disable=SC2086
    elapsed=$(median "$RS" $c)
    printf '%-62s %8s\n' "${c/$WALLS\//}" "$elapsed"
done
