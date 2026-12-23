# caelestia in Blood

An experimental port of `../rs` to [Blood](https://blood-lang.org) 0.0.19. One machine runs it as a trial.

    blood pkg lock
    BLOOD_CC=$PWD/static-cc blood build -o target/caelestia   # finds ../src/caelestia/data from its own path
    blood test
    ./parity.sh; ./parity.sh -c                         # same output, files and commands as rs? -c: empty caches
    RS_BIN=$PWD/target/caelestia ../rs/test.sh

TIFFs decode through ffmpeg, and 16-bit PNGs drop the low byte where `rs` rounds. `parity.sh` should
show no other differences.
The main help says "Powered by Blood", which `parity.sh` ignores.

`hct`, `material` and `quantize` are ported from the material-colors crate (`material-colors.LICENSE`).
