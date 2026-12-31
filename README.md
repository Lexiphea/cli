# bygones-cli

A fork of [caelestia-dots/cli](https://github.com/caelestia-dots/cli) written in [Blood](https://blood-lang.org). It builds the `bygones` command for the desktop in [Lexiphea/lexiphea-dotfiles](https://github.com/Lexiphea/lexiphea-dotfiles), where it is a git submodule.

`bygones` controls the shell, wallpapers, their colours in dark or light mode, and screen recordings.

## Installation

Install [`blood`](https://blood-lang.org) 0.0.26, `clang`, glibc's static libraries, and the [runtime dependencies](#dependencies). Then clone the repository, build the binary, and link it onto your `PATH`:

```sh
git clone https://github.com/Lexiphea/cli.git bygones-cli && cd bygones-cli
./build
ln -s "$PWD/target/bygones" ~/.local/bin/bygones
sudo cp completions/bygones.fish /usr/share/fish/vendor_completions.d/bygones.fish
```

The binary reads app templates from `src/data` in this checkout. Keep `target/bygones` where `./build` puts it and symlink to it instead of moving it.

In [Lexiphea/lexiphea-dotfiles](https://github.com/Lexiphea/lexiphea-dotfiles), `setup-dotfiles.sh` installs the packages, builds the binary, links it along with the fish completions, and allows its `.envrc`.

With [`direnv`](https://direnv.net), the `.envrc` runs `./build` when you enter this folder, and again at the next prompt after the code changes. Run `direnv allow` once to turn it on. After you pull the dotfiles, run `git submodule update` and enter this folder to rebuild.

### Dependencies

- [`libnotify`](https://gitlab.gnome.org/GNOME/libnotify) sends desktop notifications.
- `glib2` closes notifications through `gdbus`.
- [`slurp`](https://github.com/emersion/slurp) selects a recording region.
- [`gpu-screen-recorder`](https://git.dec05eba.com/gpu-screen-recorder/about) records the screen.
- [`ffmpeg`](https://ffmpeg.org) extracts video wallpaper frames and decodes TIFF images.

### Optional theming

#### Papirus folder icons

To sync Papirus folder icon colours with the active scheme, install [`papirus-folders`](https://github.com/PapirusDevelopmentTeam/papirus-folders) and allow it to run with `sudo` without a password prompt:

```sh
echo "$USER ALL=(ALL) NOPASSWD: $(which papirus-folders)" | sudo tee /etc/sudoers.d/papirus-folders
sudo chmod 440 /etc/sudoers.d/papirus-folders
```

#### Chromium-based browsers

To theme Chromium, Brave, or Chrome live, allow `bygones` to create managed policy directories in `/etc` and write `bygones.json` with `sudo` without a password prompt.

In Fish:

```fish
for dir in /etc/chromium/policies/managed /etc/brave/policies/managed /etc/opt/chrome/policies/managed
    echo "$USER ALL=(ALL) NOPASSWD: $(which mkdir) -p $dir" | sudo tee -a /etc/sudoers.d/bygones-chromium
    echo "$USER ALL=(ALL) NOPASSWD: $(which tee) $dir/bygones.json" | sudo tee -a /etc/sudoers.d/bygones-chromium
end
sudo chmod 440 /etc/sudoers.d/bygones-chromium
```

In Bash or POSIX sh:

```sh
for dir in /etc/chromium/policies/managed /etc/brave/policies/managed /etc/opt/chrome/policies/managed; do
    echo "$USER ALL=(ALL) NOPASSWD: $(which mkdir) -p $dir" | sudo tee -a /etc/sudoers.d/bygones-chromium
    echo "$USER ALL=(ALL) NOPASSWD: $(which tee) $dir/bygones.json" | sudo tee -a /etc/sudoers.d/bygones-chromium
done
sudo chmod 440 /etc/sudoers.d/bygones-chromium
```

#### T3 Code

`bygones` writes a T3 Code theme for this machine. Select it once so T3 Code follows later scheme changes:

```sh
t3 theme set bygones
```

## Usage

Run `bygones -h` or `bygones <subcommand> -h` to see all options.

```
usage: bygones [-h] [-v] COMMAND ...

Powered by Blood
Main control script for the Bygones desktop

options:
  -h, --help     show this help message and exit
  -v, --version  print the current version

subcommands:
  valid subcommands

  COMMAND        the subcommand to run
    shell        start or message the shell
    scheme       manage the colour scheme
    wallpaper    manage the wallpaper
    record       start a screen recording
```

### Dark and light mode

Colours follow the wallpaper. Setting a wallpaper also picks the mode that suits it, unless you pass `-N`. To switch modes yourself:

```sh
bygones scheme set -m light
```

Until you set a wallpaper, `bygones` uses a default indigo.

### Wallpaper previews

Pass multiple paths to `-p` to preview them in one process. This command previews every `.jpg` file in the wallpaper directory:

```sh
bygones wallpaper -p ~/Pictures/Wallpapers/*.jpg
```

`bygones` reads the current scheme once and prints one JSON object per path in argument order. Pass `-N` to keep the current mode and variant for every preview. If a path fails, `bygones` prints the results for earlier paths and exits with an error. With no paths, `-p` previews the current wallpaper.

### Screen recording

When starting a monitor or region capture, `bygones record` returns once it launches the recorder and saves the start notification ID. A background process watches for startup failures for one second and reports them by notification. The first frame may still be pending when the command returns. Window and workspace captures also wait for the portal picker to read and remove the target request. If the request remains, `bygones` removes it after one second or when the recorder exits.

When stopping a recording, `bygones record` waits for the recorder to finish writing, saves the file, and waits for the desktop to accept the notification. You can start a new recording while the previous notification is still visible. Watch, Open, and Delete run in the background, so later action failures cannot change the exit status.

To copy the saved recording's file URI to the clipboard, stop with `bygones record -c` or `bygones record --clipboard`. Only this option needs `wl-copy` from `wl-clipboard`.

## Configuration

Configure `bygones` in `~/.config/bygones/cli.json`.

<details><summary>Example configuration</summary>

```json
{
    "record": {
        "extraArgs": []
    },
    "wallpaper": {
        "postHook": "echo $WALLPAPER_PATH $SCHEME_NAME $SCHEME_FLAVOUR $SCHEME_MODE $SCHEME_VARIANT $SCHEME_COLOURS"
    },
    "theme": {
        "enableTerm": true,
        "enableHypr": true,
        "enableDiscord": true,
        "discordClients": ["Equicord", "Vencord", "BetterDiscord", "equibop", "vesktop", "legcord"],
        "enableSpicetify": true,
        "enablePandora": true,
        "enableFuzzel": true,
        "enableBtop": true,
        "enableNvtop": true,
        "enableHtop": true,
        "enableGtk": true,
        "enableQt": true,
        "enableWarp": true,
        "enableChromium": true,
        "enableZed": true,
        "enableT3code": true,
        "enableCava": true,
        "iconTheme": "Papirus-Dark",
        "iconThemeLight": "Papirus-Light",
        "iconThemeDark": "Papirus-Dark",
        "postHook": "echo $SCHEME_NAME $SCHEME_FLAVOUR $SCHEME_MODE $SCHEME_VARIANT $SCHEME_COLOURS"
    }
}
```

</details>

### User templates

Put custom templates in `~/.config/bygones/templates/`. `bygones` writes the rendered files to `~/.local/state/bygones/theme/`. You can symlink those files wherever you need them.

Templates support `{{ <colour>.<format> }}` and `{{ mode }}`:

- `<colour>` is a Material You colour role from the active scheme, such as `primary`, `secondary`, or `background`.
- `<format>` is `hex`, `hexalpha`, `rgb`, `rgbalpha`, `hsl`, or a single channel: `red`, `green`, `blue`, `hue`, `saturation`, or `lightness`.
- `{{ mode }}` expands to `dark` or `light`.

Examples:

- `{{ primary.hex }}` outputs `c184cf`
- `{{ primary.rgb }}` outputs `rgb(193,132,207)`
- `{{ primary.red }}` outputs `193`
- `{{ primary.hsl }}` outputs `hsl(289,44%,66%)`
- `{{ primary.hue }}` outputs `289`

## Development

Run checks, tests, and benchmarks from the repository root:

```sh
blood check && blood test
tests/test.sh
OLD=target/before tests/compare.sh
OLD=target/before tests/compare.sh -c
tests/bench.sh
```

- `tests/test.sh` runs end-to-end checks on the binary inside a sandbox.
- `tests/compare.sh` checks that stdout, stderr, exit codes, files, and external commands match an earlier build. Pass `-c` to start with empty caches.
- `tests/bench.sh` measures median run times for common commands.

### Implementation notes

- `png` and `jpeg_thumb` decode only the pixels a thumbnail needs. They return `.None` for unsupported or damaged files so the `image` package decodes them or reports the error.
- `ffmpeg` decodes TIFF images and video wallpaper frames.
- `hct`, `material`, and `quantize` are ported from the `material-colors` crate. See [src/colour/material-colors.LICENSE](src/colour/material-colors.LICENSE).
