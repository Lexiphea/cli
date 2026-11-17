# caelestia CLI (Rust) blueprint

Rust port of the caelestia CLI, installed as `caelestia`. The Python CLI is gone.
Follows the applicable stages of Google's `migrate-to-rust` skill; see "Skill stages" at the end.

**Current state.** Rust runs every command (schemes, wallpapers, app themes, `shell`, `record`) and
fills the colour caches itself (first frame, thumbnail, `smart.json`, best colour, scheme JSON).
Only `src/caelestia/data` (templates and static schemes) is left of the Python tree; the binary
reads it from this checkout at runtime. Sections 3 to 6 describe how the port was built and checked
against Python; `parity.sh` is retired and `test.sh` replaces it. Changes since the switch:

- Odd command lines (`-h`, abbreviations, missing values), odd state and config, and "no Hyprland"
  are now Rust errors (exit 2 for usage, 1 otherwise) instead of fallbacks.
- Bugs 1 and 4 below are fixed. `-t` parses as a float. Commands that change the scheme or
  wallpaper hold `theme.lock` (blocking) from before they read state until they exit, and never
  delete it. That also fixes a race: two `scheme set` at once used to leave `scheme.json` on one
  scheme and the apps on the other, because the run that found the lock busy skipped applying.
- `wallpaper -p` on a GIF or video uses the same cache dir as `-f` (the first frame's hash).
- `shell` and `record` call `qs`, `gpu-screen-recorder` and friends directly, as Python did.
  Failures are short `caelestia: ...` errors instead of tracebacks, and `record -r` passes slurp's
  region without its trailing newline.
- Colours come from the `material-colors` crate, not Python's `materialyoucolor`. They are close,
  not identical (see "Colour generation" below). Caches Python wrote (`score.json`, scheme JSON) are
  reused, so wallpapers cached before the switch keep their colours.

## 1. Audit and baseline

Ported Python (about 1,300 lines): `parser.py`, `subcommands/{scheme,wallpaper}.py`,
`utils/{scheme,wallpaper,theme,paths,colour,hypr,notify,material/__init__}.py`.

Baseline (sandbox, median of 15, `rs/bench.sh`), before any Rust existed:

| command | Python ms |
| --- | --- |
| spawn floor (`/usr/bin/true`) | 0.28 |
| `scheme get` | 35.6 |
| `scheme list` | 37.6 |
| `scheme set --notify -m dark` | 51.7 |
| `wallpaper -p <jpg>` | 38.5 |
| `wallpaper -f <jpg>` | 53.9 |
| `wallpaper -f <mp4>` | 59.5 |
| `wallpaper -r <dir> -n` | 53.8 |

External floor: `sass` (Discord theme) takes about 9 ms and `dconf` about 2.5 ms. Both run on every
theme apply, so `scheme set` and `wallpaper -f` can't go below about 10 ms in any language.
(Later the Rust build dropped `sass` and skips an unchanged `dconf`; see Results.)

Latent bugs found in the Python (ported as-is, not fixed):

1. `wallpaper -r -t X` without `-n` crashes. `--threshold` has no `type=float`, so
   `filter_size[0] * threshold` is `int * str` (string repetition) and the `>=` comparison raises
   `TypeError` (`utils/wallpaper.py` `check_wall`). The shell never passes `-t`.
2. `scheme set --notify -n <bad>` never notifies. argparse `choices` rejects the name (exit 2)
   before the `name` setter's notify branch can run.
3. `set_random`: the `ValueError("Only valid wallpaper is current")` is caught by its own
   `except ValueError`, so it ends in `random.choice([])` → `IndexError` instead.
4. `apply_colours`: when the lock is busy, the `finally` still unlinks `theme.lock`, deleting the
   holder's lock file, so a third concurrent run can take a fresh lock.
5. `wallpaper -r` compares unresolved `rglob` paths with the resolved `path.txt`, so the current
   wallpaper is not skipped when it is reached through a symlink or a relative directory.
6. `scheme list` gives both dynamic flavours the same colours: `get_colours_for_image()` uses the
   global scheme, not the per-flavour one.

## 2. Architecture and mapping

One binary crate, `rs/` (edition 2024). Deps: `serde_json` (`preserve_order`, parsing only),
`sha2` (SHA-NI file hashing for cache keys), `imagesize` (image headers for the `-r` size filter),
`image` (decoding), `jpeg-encoder` (thumbnails) and `material-colors` (quantizer, scoring, dynamic schemes).
No clap (hand-rolled argv, about 100 lines). `unsafe`: only `setsid()` (`util::new_session`) for
the detached papirus-folders, recorder and xdg-open calls. The flock uses std's `File::lock`.

| Python | Rust |
| --- | --- |
| `parser.py`, `__init__.main` | `main.rs`: argv subset parser, dispatch, stdout buffering |
| `subcommands/shell.py`, `subcommands/record.py` | `shell.rs`, `record.rs` |
| `utils/paths.py` | `util.rs::Paths`, `atomic_write`, `hash_file` |
| `utils/scheme.py::Scheme` + `subcommands/scheme.py` | `scheme.rs` |
| `utils/material/` (generator, score) | `colours.rs`, called from `scheme.rs::Ctx::image_colours` |
| `utils/wallpaper.py` + `subcommands/wallpaper.py` + `utils/colourfulness.py` | `wallpaper.rs` |
| `utils/theme.py`, `utils/colour.py` | `theme.rs` |
| `utils/hypr.py` (`message`, `is_lua_config`), `utils/notify.py` | `util.rs` |
| `json.dumps` | `util.rs::dumps` (Python separators, `ensure_ascii`) |

## 3. Call-site design: plan, then act

Python mutates state as it goes (each `Scheme` setter saves `scheme.json`), so a Python fallback
halfway through would redo half-done work. Rust runs every command in two phases:

```
main.rs
  -> parse argv            (unknown or unported shape -> exec Python)
  -> plan: scheme/wallpaper logic with no side effects;
           records effects (writes, symlinks, saves, notifications) in order
           any missing cache, thumbnail, smart.json, first frame, odd JSON -> Stop::Fallback
  -> Fallback: drop the plan, exec Python with the same argv
  -> else: run the effects, then apply_colours / post hooks, flush stdout
```

`Stop::Fail` models Python's uncaught exceptions (exit 1) and runs the effects recorded before it,
as Python would have.

## 4. Parity strategy

`rs/parity.sh` (A/B, no unit or property suite; the harness is the test). For each case:
fresh sandbox copy at the same path → run Python → snapshot → fresh copy → run Rust → snapshot.
Compares stdout, exit code, every file under the sandbox (type, mode, symlink target, sha256),
the fake `/dev/pts` contents, and the sorted shim command log (sass temp dir names normalised).
A wrapper on `CAELESTIA_PY` records whether Rust fell back. Random cases (`scheme set -r`,
`wallpaper -r` with several candidates) are compared on exit code and shape only.

## 5. Benchmarks and PGO

Python vs Rust medians through `rs/bench.sh`. Then release with fat LTO plus `codegen-units=1`
plus `panic=abort`, and an `llvm-profdata` PGO build, kept only if it measurably beats plain release.

## 6. Roadmap

1. Sandbox, shims, baseline (done above).
2. `util.rs`, `scheme.rs` (get/list/set), `theme.rs`, `wallpaper.rs`, `main.rs`.
3. `parity.sh`. Iterate on diffs, logging each iteration below.
4. `bench.sh`, then PGO.

## Parity iteration log

| # | Result | Cause | Fix |
| --- | --- | --- | --- |
| 1 | 77/78 | `list-static-current` fell back where I expected native. With a static current scheme (`gruvbox medium`), `scheme list` asks for dynamic colours under flavour `medium`, which is never cached, and Python *generates and writes* that cache. Fallback is the correct behaviour. | Expectation fixed. Added `list-static-flavour-miss` (fallback) and made `list-static-current` use `caelestia default`, which is cached. |
| 2 | mutation check | Built a deliberately broken binary (Lua theme spacing, dconf `gtk-theme`). The harness flagged `commands files` on `set-latte`, so it does catch diffs. It also showed two harness bugs: the native/fallback counter (`((x++))` returns false at 0) and the content-diff column. | Both fixed in `parity.sh`. |
| 3 | 79/79 | 66 native, 13 fallback, every expectation met. | none |

Extra check: `imagesize` (used for the `-r` size filter) and Pillow give identical sizes for all
67 images in `~/Pictures/Wallpapers`.

## Results

`rs/bench.sh 21`, sandbox, median ms, warm caches. "Original" is upstream's Python as first vendored;
"tuned" is the last pure-Python version (lazy imports, parallel theme writes, no fsync). "First
Rust" is the straight port; "Rust" adds the optimizations below.

| command | original Python | tuned Python | first Rust | Rust | vs original |
| --- | --- | --- | --- | --- | --- |
| spawn floor | 0.31 | 0.27 | 0.28 | 0.31 | |
| `scheme get` | 50.8 | 30.8 | 0.60 | 0.60 | 85x |
| `scheme list` | 52.9 | 31.6 | 1.8 | 1.8 | 29x |
| `scheme set --notify -m dark` | 75.5 | 42.8 | 7.5 | 2.2 | 34x |
| `wallpaper -p <jpg>` | 52.4 | 32.8 | 2.0 | 0.64 | 82x |
| `wallpaper -f <jpg>` | 77.9 | 44.8 | 9.0 | 2.2 | 36x |
| `wallpaper -f <mp4>` | not supported | 51.0 | 15.0 | 2.3 | 23x vs tuned |
| `wallpaper -r <dir> -n` | 76.8 | 45.0 | 9.0 | 2.2 | 34x |

Optimizations after the port:

- The Discord theme is a plain CSS template (`templates/discord.css`) filled in Rust, instead of a
  `sass` run (about 5 ms). Its lightness and alpha fields follow Sass's `color.scale` and
  `color.change`; values land within half a step of Sass's (Sass printed percentages, Rust rounds
  to hex). `dart-sass` is no longer a dependency.
- `dconf load` only runs when its input (mode, icon theme) differs from the last successful load,
  remembered in `~/.local/state/caelestia/dconf.txt`. A real load costs about 2.7 ms. If something
  else changes those GNOME settings, delete that file to have the next apply load them again.
- Wallpaper hashes are remembered in `~/.cache/caelestia/hashes/`, one file per path, keyed on
  device, inode, size, mtime and ctime. Warm `-p` on a 180 MB video: 84 → 0.8 ms.
- Thumbnails sample the decoded image directly instead of converting all of it to RGB first, and
  `rs/.cargo/config.toml` builds for the local CPU (`target-cpu=native`). Thumbnails, smart options
  and schemes stayed byte-identical on all 67 still wallpapers. New wallpapers save 5-7 ms (rq6qp7
  116 → 109, 1351642.png 54 → 50, 914314.jpg 26 → 20 ms); decoding dominates the rest.
- `wallpaper -r` draws a wallpaper first and checks only that one's size, drawing again if it is too
  small, instead of measuring every wallpaper up front. A video's size takes an `ffprobe` run (55-85
  ms each), so with 5 videos among 74 wallpapers: 345 → 8 ms.
- A video's first frame comes from `ffmpeg` as raw pixels over a pipe, decoded on one thread. Before,
  it was saved as a PNG that was then hashed and decoded again. A video's cache entry now goes by the
  video's own hash. Same thumbnail and scheme on all 5 videos. New video, `wallpaper -p`: 196-454 →
  110-287 ms.
- A video's size is saved in its cache entry (`size.txt`) when its frame is read, so the `-r` size
  filter no longer runs `ffprobe`. Over 300 `wallpaper -r` runs on the real folder, runs over 40 ms
  went 21 → 0 and the slowest 95 → 9 ms. A never-seen video that is too small costs one frame (about
  110 ms) instead of one `ffprobe` (56 ms), once.
- The reload signals for btop and cava (`killall -USR2`) are sent without waiting for `killall`,
  which takes about 4 ms. With the real `killall`, `scheme set`, `wallpaper -f` and `wallpaper -r`:
  5.3 → 1.5 ms. `bench.sh` does not show this, since its `killall` is a shim.

New wallpaper (empty cache, `wallpaper -p`, median of 5, ms): 4K PNG 198 / 184 / 34; 2000x1366
JPEG 118 / 104 / 33; MP4 not supported / 967 / 831 (ffmpeg's first frame dominates).

What's left on `set`/`-f`/`-r` is mostly writing about 20 theme files and spawning the notify,
reload and hook processes.

PGO (`-Cprofile-generate`, 30 representative runs, `llvm-profdata merge`, `-Cprofile-use`): no
measurable gain. Two interleaved rounds of 31 runs each landed within ±0.2 ms of the plain build
on every command, about the run-to-run noise. Startup and external processes dominate, so the
plain release build is kept and PGO isn't wired in.

## Colour generation

Checked with `.docs/compare-colours.py` on the 75 wallpapers under `~/Pictures` (9 variants x 2
flavours x 2 modes each):

- Same thumbnail and best colour as Python: every colour the templates or shell use matches, except
  expressive dark's primary family. The crate uses `t_min_c` for its `primaryContainer` tone where
  Python uses `t_max_c`, so that scheme gets a dark container instead of a light one. The four Dim
  colours also differ on 2021-spec variants (the crate uses the newer `Darker` pair rule); nothing
  uses them.
- From an empty cache: thumbnails are saved like Pillow saves them (quality 75, chroma averaged
  over 2x2 blocks, via `jpeg-encoder`). With full-resolution chroma, 8 of 75 wallpapers picked a
  different dominant colour, because Pillow's averaging is what tips those picks. Now: smart options
  match for 75/75, median hue shift 1.5 degrees, 4 of 75 pick another colour. Those 4 flip on
  the quantizer (the crate's vs Python's C++ one) or on DCT rounding in the JPEG; Python flips on
  inputs that small too (up to 121 degrees when the thumbnail is decoded by Pillow instead of stb).
- Speed: a new still wallpaper takes 0.03-0.04 s (Python: 0.08-0.15 s plus interpreter startup).

## Skill stages

| Stage | Done? |
| --- | --- |
| 0 Baseline before porting | Yes: Python medians in the sandbox (section 1). No repo clone or confirmation gate (local code). |
| 1 Audit + blueprint, latent bugs | Yes: this file, 6 sections, 6 latent bugs. |
| 2.1 `#![forbid(unsafe_code)]` | Replaced per the brief: `unsafe` only for `setsid()`. flock uses safe `File::lock`. |
| 2.2 SoA/SIMD kernels, 400 LOC/file | SoA/SIMD skipped (I/O-bound CLI). Files are 200 to 660 lines; `theme.rs` is over 400 because it mirrors one 490-line Python module. |
| 2.3 Unit/doc/proptest, 95% coverage | Skipped per the brief: the A/B parity harness is the test. |
| 2.4 A/B parity with logged iterations | Yes: `parity.sh`, 79 cases, log above. Retired once Python's versions were deleted. |
| 2.5 PGO + final benchmarks | Yes: measured, no gain, not kept. |
| Telemetry JSON, HTML infographic | Skipped (optional; not cheap to wire in). |

## Running it

```
cd rs && cargo build --release
./test.sh                    # end-to-end checks; REBUILD=1 rebuilds the sandbox under /tmp/caelestia-cli-sandbox
./bench.sh [runs] [binary]   # warm-cache timings
```
