"""Measure the cost of rehashing a wallpaper with its thumbnail and colours cached.

Run after building the release binary, for example
    uv run --no-project rs/bench-hashes.py ~/Pictures/Wallpapers/Live/*.mp4
"""

import argparse
import os
import subprocess
from dataclasses import dataclass, field
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory
from time import perf_counter_ns

TARGET = Path(__file__).resolve().parent / "target"


@dataclass
class Args(argparse.Namespace):
    binary: Path = TARGET / "release/caelestia"
    runs: int = 31
    files: list[Path] = field(default_factory=list)


def measure(binary: Path, wall: Path, runs: int) -> tuple[float, float]:
    TARGET.mkdir(exist_ok=True)
    with TemporaryDirectory(dir=TARGET) as tmp:
        env = dict(os.environ, XDG_CACHE_HOME=tmp, XDG_STATE_HOME=tmp)
        cmd = [binary, "wallpaper", "-p", wall]
        expected = subprocess.check_output(cmd, env=env)
        # One input per cache. Leave the thumbnail, smart options and scheme intact.
        (memo,) = (Path(tmp) / "caelestia/hashes").iterdir()
        stamp = memo.read_bytes()
        times: tuple[list[float], list[float]] = ([], [])
        for i in range(runs):
            for hit in (i % 2, 1 - i % 2):
                if not hit:
                    memo.unlink()
                start = perf_counter_ns()
                output = subprocess.check_output(cmd, env=env)
                times[hit].append((perf_counter_ns() - start) / 1e6)
                if output != expected or memo.read_bytes() != stamp:
                    raise RuntimeError(
                        f"Preview or file changed during benchmark: {wall}"
                    )
        return median(times[0]), median(times[1])


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    _ = parser.add_argument("--binary", type=Path)
    _ = parser.add_argument("--runs", type=int)
    _ = parser.add_argument("files", nargs="+", type=Path)
    args = parser.parse_args(namespace=Args())
    if args.runs < 1:
        parser.error("--runs must be positive")
    print(f"Median of {args.runs} runs per case")
    print(" rehash ms   cached ms   speedup   wallpaper")
    for wall in args.files:
        miss, hit = measure(args.binary, wall, args.runs)
        print(f"{miss:10.2f}  {hit:10.2f}  {miss / hit:7.1f}x   {wall.name}")


if __name__ == "__main__":
    main()
