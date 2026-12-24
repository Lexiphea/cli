# caelestia in Blood

An experimental port of `../rs` to [Blood](https://blood-lang.org) 0.0.19. One machine runs it as a trial.

    blood pkg lock
    BLOOD_CC=$PWD/static-cc blood build -o target/caelestia   # finds ../src/caelestia/data from its own path
    blood test
    ./parity.sh; ./parity.sh -c                         # same output, files and commands as rs? -c: empty caches
    RS_BIN=$PWD/target/caelestia ../rs/test.sh
    ./toggle_test.sh                                    # `caelestia toggle`, away from the real desktop

TIFFs decode through ffmpeg, 16-bit PNGs drop the low byte where `rs` rounds, and ffmpeg gets only the
first packet of an H.264 MP4 that is still to be hashed. `parity.sh` should show no other differences.

`png` and `jpeg_thumb` decode only the pixels a thumbnail needs. They leave any file they don't fully
support, or that is damaged, to the `image` package.

The main help says "Powered by Blood", and `caelestia toggle` switches between the Rust shell
(`~/.local/bin/bygones-shell`) and Quickshell. `rs` has neither, so `parity.sh` ignores them.
The choice is a drop-in for `caelestia-shell.service`, `60-quickshell.conf`: there means Quickshell.

`hct`, `material` and `quantize` are ported from the material-colors crate (`material-colors.LICENSE`).
