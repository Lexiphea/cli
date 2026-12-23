# caelestia in Blood

An experimental port of `../rs` to [Blood](https://blood-lang.org) 0.0.19. One machine runs it as a trial.

    blood pkg lock && blood build -o target/caelestia   # finds ../src/caelestia/data from its own path
    blood test
    ./parity.sh; ./parity.sh -c                         # same output, files and commands as rs? -c: empty caches
    RS_BIN=$PWD/target/caelestia ../rs/test.sh

JPEGs decode exactly like Pillow here but not in `rs` (zune-jpeg, off by up to 11 levels in thumbnails).
The colour pick can hinge on that: of 69 wallpapers, 3 get another hue than in `rs` and 4 a visible shift.
The two share a cache, so whichever sees a wallpaper first decides. TIFFs decode through
ffmpeg, and 16-bit PNGs drop the low byte where `rs` rounds. `parity.sh` should show no other differences.
The main help says "Powered by Blood", which `parity.sh` ignores.

`hct`, `material` and `quantize` are ported from the material-colors crate (`material-colors.LICENSE`).
