function __bygones_seen
    set -l words (commandline -pxc)[2..]
    for word in $argv
        contains -- $word $words; and return 0
    end
    return 1
end
set -l seen __bygones_seen

set -l commands shell scheme record wallpaper toggle
set -l not_seen "not $seen $commands"

# Disable file completions
complete -c bygones -f

# Add help for any command
complete -c bygones -s 'h' -l 'help' -d 'Show help'

# Subcommands
complete -c bygones -n $not_seen -a 'shell' -d 'Start the shell or message it'
complete -c bygones -n $not_seen -a 'scheme' -d 'Manage the colour scheme'
complete -c bygones -n $not_seen -a 'record' -d 'Start a screen recording'
complete -c bygones -n $not_seen -a 'wallpaper' -d 'Manage the wallpaper'
complete -c bygones -n $not_seen -a 'toggle' -d 'Switch between the Rust shell and Quickshell'

# Shell
set -l commands mpris drawers wallpaper notifs
set -l not_seen "$seen shell && not $seen $commands"
complete -c bygones -n $not_seen -s 'd' -l 'daemon' -d 'Start the shell detached'
complete -c bygones -n $not_seen -s 'r' -l 'restart' -d 'Kill and restart the shell'
complete -c bygones -n $not_seen -s 's' -l 'show' -d 'Print all IPC commands'
complete -c bygones -n $not_seen -s 'l' -l 'log' -d 'Print the shell log'
complete -c bygones -n $not_seen -l 'log-rules' -d 'Log rules to apply'
complete -c bygones -n $not_seen -a 'mpris' -d 'Mpris control'
complete -c bygones -n $not_seen -a 'drawers' -d 'Toggle drawers'
complete -c bygones -n $not_seen -a 'wallpaper' -d 'Wallpaper control (for internal use)'
complete -c bygones -n $not_seen -a 'notifs' -d 'Notification control'

set -l commands getActive play pause playPause stop next previous list
set -l not_seen "$seen shell && $seen mpris && not $seen $commands"
complete -c bygones -n $not_seen -a 'play' -d 'Play media'
complete -c bygones -n $not_seen -a 'pause' -d 'Pause media'
complete -c bygones -n $not_seen -a 'playPause' -d 'Play/pause media'
complete -c bygones -n $not_seen -a 'next' -d 'Skip to next song'
complete -c bygones -n $not_seen -a 'previous' -d 'Go to previous song'
complete -c bygones -n $not_seen -a 'stop' -d 'Stop media'
complete -c bygones -n $not_seen -a 'list' -d 'List media players'
complete -c bygones -n $not_seen -a 'getActive' -d 'Get a property from the active MPRIS player'

set -l commands trackTitle trackArtist trackAlbum position length identity
set -l not_seen "$seen shell && $seen mpris && $seen getActive && not $seen $commands"
complete -c bygones -n $not_seen -a 'trackTitle' -d 'Track title'
complete -c bygones -n $not_seen -a 'trackArtist' -d 'Track artist'
complete -c bygones -n $not_seen -a 'trackAlbum' -d 'Track album'
complete -c bygones -n $not_seen -a 'position' -d 'Track position'
complete -c bygones -n $not_seen -a 'length' -d 'Track length'
complete -c bygones -n $not_seen -a 'identity' -d 'Player identity'

set -l commands list toggle
set -l not_seen "$seen shell && $seen drawers && not $seen $commands"
complete -c bygones -n $not_seen -a 'list' -d 'List togglable drawers'
complete -c bygones -n $not_seen -a 'toggle' -d 'Toggle a drawer'

# Query the running shell only when completing the drawer name.
function __bygones_drawers
    # qs writes diagnostics to stdout when no shell is running.
    set -l drawers (bygones shell drawers list 2>/dev/null)
    and printf '%s\n' $drawers
end
complete -c bygones -n "$seen shell && $seen drawers && $seen toggle && __fish_is_nth_token 4" -a '(__bygones_drawers)' -d 'drawer'

set -l commands list get set
set -l not_seen "$seen shell && $seen wallpaper && not $seen $commands"
complete -c bygones -n $not_seen -a 'list' -d 'List wallpapers'
complete -c bygones -n $not_seen -a 'get' -d 'Get current wallpaper path'
complete -c bygones -n $not_seen -a 'set' -d 'Change wallpaper'
complete -c bygones -n "$seen shell && $seen wallpaper && $seen set" -F

complete -c bygones -n "$seen shell && $seen notifs && not $seen clear" -a 'clear' -d 'Clear popup notifications'

# Scheme
set -l commands list get set
set -l not_seen "$seen scheme && not $seen $commands"
complete -c bygones -n $not_seen -a 'list' -d 'List available schemes'
complete -c bygones -n $not_seen -a 'get' -d 'Get scheme properties'
complete -c bygones -n $not_seen -a 'set' -d 'Set the current scheme'

complete -c bygones -n "$seen scheme && $seen list" -s 'n' -l 'names' -d 'List scheme names'
complete -c bygones -n "$seen scheme && $seen list" -s 'f' -l 'flavours' -d 'List scheme flavours'
complete -c bygones -n "$seen scheme && $seen list" -s 'm' -l 'modes' -d 'List scheme modes'
complete -c bygones -n "$seen scheme && $seen list" -s 'v' -l 'variants' -d 'List scheme variants'

complete -c bygones -n "$seen scheme && $seen get" -s 'n' -l 'name' -d 'Get scheme name'
complete -c bygones -n "$seen scheme && $seen get" -s 'f' -l 'flavour' -d 'Get scheme flavour'
complete -c bygones -n "$seen scheme && $seen get" -s 'm' -l 'mode' -d 'Get scheme mode'
complete -c bygones -n "$seen scheme && $seen get" -s 'v' -l 'variant' -d 'Get scheme variant'

complete -c bygones -n "$seen scheme && $seen set" -l 'notify' -d 'Send a notification on error'
complete -c bygones -n "$seen scheme && $seen set" -s 'r' -l 'random' -d 'Switch to a random scheme'
complete -c bygones -n "$seen scheme && $seen set" -s 'n' -l 'name' -d 'Set scheme name' -a '(bygones scheme list -n)' -r
complete -c bygones -n "$seen scheme && $seen set" -s 'f' -l 'flavour' -d 'Set scheme flavour' -a '(bygones scheme list -f)' -r
complete -c bygones -n "$seen scheme && $seen set" -s 'm' -l 'mode' -d 'Set scheme mode' -a '(bygones scheme list -m)' -r
complete -c bygones -n "$seen scheme && $seen set" -s 'v' -l 'variant' -d 'Set scheme variant' -a '(bygones scheme list -v)' -r

# Record
complete -c bygones -n "$seen record" -s 'r' -l 'region' -d 'Capture region'
complete -c bygones -n "$seen record" -s 'w' -l 'window' -r -d 'Capture a window by address, even off screen'
complete -c bygones -n "$seen record" -s 'W' -l 'workspace' -r -d 'Capture a workspace by name, even off screen'
complete -c bygones -n "$seen record" -s 's' -l 'sound' -d 'Capture sound'
complete -c bygones -n "$seen record" -s 'c' -l 'clipboard' -d 'Copy recording path to clipboard'

# Wallpaper
complete -c bygones -n "$seen wallpaper" -s 'p' -l 'print' -d 'Print one scheme per wallpaper' -F
complete -c bygones -n "$seen wallpaper && $seen -p --print" -F
complete -c bygones -n "$seen wallpaper" -s 'r' -l 'random' -d 'Switch to a random wallpaper' -rF
complete -c bygones -n "$seen wallpaper" -s 'f' -l 'file' -d 'The file to switch to' -rF
complete -c bygones -n "$seen wallpaper" -s 'n' -l 'no-filter' -d 'Do not filter by size'
complete -c bygones -n "$seen wallpaper" -s 't' -l 'threshold' -d 'The threshold to filter by' -r
complete -c bygones -n "$seen wallpaper" -s 'N' -l 'no-smart' -d 'Disable smart mode switching'
