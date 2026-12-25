This is a Blood package (`package.blood` + `.blood` files).
Run `blood guide` for syntax/laws, `blood guide std` for typed stdlib signatures, and `blood guide list` for all topics.
Run `blood check` and `blood test` after edits (both auto-sync disk).

## This package

- Code is in `src/`: subcommands in `commands/`, app themes and templating in `theme/`, colour maths
  and scheme generation in `colour/`, JPEG and PNG code for thumbnails in `thumbnail/`, and the rest
  at the top. Schemes and app templates are in `src/data/`, setup and test commands in `README.md`.
- Output, exit codes, error text and cache files are used by the shells and by caches on disk, and a
  thumbnail's bytes name its scheme cache. Don't change them by accident.
- `target/bygones` is the live binary (`~/.local/bin/bygones` links to it) and `./build` replaces it.
  `.envrc` runs `./build` through direnv, so edits go live at the next prompt of a shell in this folder.
  Build experiments with `BLOOD_CC=$PWD/static-cc blood build -o target/new`, and test one with
  `CLI=$PWD/target/new` before `tests/test.sh` or `tests/compare.sh`.
- Leave `XDG_CACHE_HOME` unset when building, or `package.lock` fails to verify.
- After a change, run `blood test`, `blood test --release`, `tests/test.sh`, and
  `tests/compare.sh` with and without `-c`, with `OLD` set to a build from before the change.
- `png` and `jpeg_thumb` must answer `.None` for anything unsupported or damaged, so the
  `image` package decodes it or reports the error. Test changes with damaged files too.
- Only fork while there are no other threads. Batch previews run on threads.

## Blood traps

- `let x: Option<T> = try …` hides every kind of failure, not just the one you expect.
- A new C function needs an entry in `package.blood`'s `ffi` symbols as well.
- Top-level names are shared by all files in the package.
- In `@overflow(wrap)` functions, check that subtractions and shifts can't wrap.
