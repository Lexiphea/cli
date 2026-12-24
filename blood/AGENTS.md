This is a Blood package (`package.blood` + `.blood` files).
Run `blood guide` for syntax/laws, `blood guide std` for typed stdlib signatures, and `blood guide list` for all topics.
Run `blood check` and `blood test` after edits (both auto-sync disk).

## This port

- Setup, build and test commands are in `README.md`.
- Output, exit codes, error text and cache files must stay identical to `../rs`: both share
  one cache, and a thumbnail's bytes name its scheme cache. Known differences are in `README.md`.
- `target/caelestia` is the live binary (`~/.local/bin/caelestia` links to it). Build
  experiments with `-o target/new`. `parity.sh` always tests `target/caelestia`.
- Leave `XDG_CACHE_HOME` unset when building, or `package.lock` fails to verify.
- After a change, run `blood test`, `blood test --release`, `./parity.sh`, `./parity.sh -c`,
  `./toggle_test.sh` and `../rs/test.sh`. `parity.sh` needs a release build of `../rs`.
- `png` and `jpeg_thumb` must answer `.None` for anything unsupported or damaged, so the
  `image` package decodes it or reports the error. Test changes with damaged files too.
- Only fork while there are no other threads. Batch previews run on threads.

## Blood traps

- `let x: Option<T> = try …` hides every kind of failure, not just the one you expect.
- A new C function needs an entry in `package.blood`'s `ffi` symbols as well.
- Top-level names are shared by all files in the package.
- In `@overflow(wrap)` functions, check that subtractions and shifts can't wrap.
