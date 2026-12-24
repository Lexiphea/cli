# bygones-cli

A fork of [caelestia-dots/cli](https://github.com/caelestia-dots/cli) in [Blood](https://blood-lang.org): the main
control script for the desktop in [Lexiphea/lexiphea-dotfiles](https://github.com/Lexiphea/lexiphea-dotfiles), where
it lives as a submodule. The command is still called `caelestia`, with the same commands, config and templates.

<details><summary id="dependencies">External dependencies</summary>

- [`libnotify`](https://gitlab.gnome.org/GNOME/libnotify) - sending notifications
- [`wl-clipboard`](https://github.com/bugaevc/wl-clipboard) - copying to clipboard
- [`slurp`](https://github.com/emersion/slurp) - selecting a recording area
- [`gpu-screen-recorder`](https://git.dec05eba.com/gpu-screen-recorder/about) - screen recording
- `glib2` - closing notifications
- [`ffmpeg`](https://ffmpeg.org) - video wallpaper detection and colour generation

</details>

## Installation

Install [`blood`](https://blood-lang.org) 0.0.19, `clang`, glibc's static libraries and the
[dependencies](#dependencies), then build it and link the binary onto your `PATH`:

```sh
git clone https://github.com/Lexiphea/cli.git bygones-cli && cd bygones-cli
./build
ln -s "$PWD/target/caelestia" ~/.local/bin/caelestia
sudo cp completions/caelestia.fish /usr/share/fish/vendor_completions.d/caelestia.fish
```

The binary reads its colour schemes and templates from `data` in this checkout, so keep it where it was built.
In the dotfiles, `setup-dotfiles.sh` does all of this, and its git hook rebuilds the binary after pulls
that move this submodule.

### Additional steps

#### Auto folder colour theming

For automatic Papirus folder icon colour syncing, you must have [`papirus-folders`](https://github.com/PapirusDevelopmentTeam/papirus-folders)
installed, and `papirus-folders` must to be able to run with `sudo` without a password prompt.

You can allow this by creating a sudoers file:

```sh
echo "$USER ALL=(ALL) NOPASSWD: $(which papirus-folders)" | sudo tee /etc/sudoers.d/papirus-folders
sudo chmod 440 /etc/sudoers.d/papirus-folders
```

#### Chromium-based browser theming

For live Chromium-based browser theming, the CLI must be allowed to create certain directories in `/etc`
and write to them via `sudo` without a password prompt.

You can allow this by creating a sudoers file:

```fish
# Fish shell
for dir in /etc/chromium/policies/managed /etc/brave/policies/managed /etc/opt/chrome/policies/managed
    echo "$USER ALL=(ALL) NOPASSWD: $(which mkdir) -p $dir" | sudo tee -a /etc/sudoers.d/caelestia-chromium
    echo "$USER ALL=(ALL) NOPASSWD: $(which tee) $dir/caelestia.json" | sudo tee -a /etc/sudoers.d/caelestia-chromium
end
sudo chmod 440 /etc/sudoers.d/caelestia-chromium
```

```sh
# Bash/other shells
for dir in /etc/chromium/policies/managed /etc/brave/policies/managed /etc/opt/chrome/policies/managed; do
    echo "$USER ALL=(ALL) NOPASSWD: $(which mkdir) -p $dir" | sudo tee -a /etc/sudoers.d/caelestia-chromium
    echo "$USER ALL=(ALL) NOPASSWD: $(which tee) $dir/caelestia.json" | sudo tee -a /etc/sudoers.d/caelestia-chromium
done
sudo chmod 440 /etc/sudoers.d/caelestia-chromium
```

## Usage

All subcommands/options can be explored via the help flag.

```
$ caelestia -h
usage: caelestia [-h] [-v] COMMAND ...

Powered by Blood
Main control script for the Caelestia dotfiles

options:
  -h, --help     show this help message and exit
  -v, --version  print the current version

subcommands:
  valid subcommands

  COMMAND        the subcommand to run
    shell        start or message the shell
    toggle       switch between the Rust shell and Quickshell
    scheme       manage the colour scheme
    wallpaper    manage the wallpaper
    record       start a screen recording
```

### Wallpaper previews

Pass several paths to `-p` to preview them in one process. This example previews
all JPEGs with a `.jpg` extension in the wallpaper directory.

```sh
caelestia wallpaper -p ~/Pictures/Wallpapers/*.jpg
```

The CLI reads the current scheme once and prints one JSON object per path in order.
Use `-N` to keep the current mode and variant for every preview. If a path fails, the
CLI prints the successful results before it and exits with an error. With no paths,
`-p` still previews the current wallpaper.

### Shell messages

On Wayland, `caelestia shell -s` and commands such as `caelestia shell wallpaper get` can
talk directly to a running Quickshell 0.3 instance. The CLI checks the display, config,
executable and function signature first. It uses `qs` when it cannot confirm a unique
match or needs argument conversion. Starting, stopping and logging still use `qs`.

If a connection drops after a call starts, the CLI reports an error. It never retries a
sent call, since repeating a toggle could undo it.

### Screen recording

For monitor and region captures, `caelestia record` returns once it launches the
recorder and saves the start notification ID. A background process watches for
startup failures for one second and reports them by notification. The first frame
may still be pending when the command returns. Window and workspace captures
also wait for the portal picker to read and remove the target request. If the
request remains, the CLI cleans it up after one second or when the recorder exits.

When stopping a recording, `caelestia record` waits for the recorder to finish writing,
saves the file and waits for the desktop to accept the notification. You can start a
new recording while the previous notification is still visible. Watch, Open and Delete
run in the background, so later action failures cannot change the command's exit status.

### User templates

Custom user templates can be defined in `~/.config/caelestia/templates/`.

#### Template syntax

`{{ <color>.<format> }}`

- `<color>` is a theme color role derived from the Material You color system (e.g. `primary`, `secondary`, `background`)
- `<format>` is the output format: `hex`, `rgb`, `hsl`, or a single channel (`red`, `green`, `blue`, `hue`, `saturation`, `lightness`)

#### Examples

- `{{ primary.hex }}` outputs `3f4ba2`
- `{{ primary.rgb }}` outputs `rgb(193, 132, 207)`
- `{{ primary.red }}` outputs `193`
- `{{ primary.hsl }}` outputs `hsl(268,41%,66%)`
- `{{ primary.hue }}` outputs `268`

Output files are written to `~/.local/state/caelestia/theme/`. You can symlink them to your desired locations.

## Configuring

All configuration options are in `~/.config/caelestia/cli.json`.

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
        "enableCava": true,
        "iconTheme": "Papirus-Dark",
        "iconThemeLight": "Papirus-Light",
        "iconThemeDark": "Papirus-Dark",
        "postHook": "echo $SCHEME_NAME $SCHEME_FLAVOUR $SCHEME_MODE $SCHEME_VARIANT $SCHEME_COLOURS"
    }
}
```

</details>

## Development

```sh
blood check && blood test
tests/test.sh                          # the binary itself, in a sandbox
tests/toggle.sh                        # `caelestia toggle`, away from the real desktop
OLD=target/before tests/compare.sh     # same output, files and commands as an earlier build? -c: empty caches
tests/bench.sh                         # how long the usual commands take
```

`png` and `jpeg_thumb` decode only the pixels a thumbnail needs. They leave any file they don't fully support, or
that is damaged, to the `image` package. TIFFs decode through ffmpeg. `hct`, `material` and `quantize` are ported
from the material-colors crate ([license](material-colors.LICENSE)).

`caelestia toggle` switches with a drop-in for `caelestia-shell.service`, `60-quickshell.conf`: there means Quickshell.
