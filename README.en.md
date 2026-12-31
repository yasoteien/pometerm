# pometerm

A terminal for Debian on the King Jim Pomera DM250, with tabs, Japanese input and translucent wallpapers. Sessions go on when you detach. [日本語](README.md)

![pometerm with three tabs, text over a picture of a study](docs/console.png)

- **Tabs** for several shells.
- **Detach and attach**: leave without ending anything, and go on later, as with GNU screen or tmux.
- **Over ssh, too**: attach from a PC to the session you began on the Pomera.
- **Japanese input** with Mozc. Ctrl+Space stays with Emacs.
- **Wallpapers**: six come with it, or use your own JPEG and PNG files.
- **Five font sizes**, from 16 to 24.
- The display controller of the SoC lays the text over the wallpaper. The GPU is not used.

If fbterm and screen are enough for you, there is no need to change.

## What you need

A Pomera DM250 with Debian 13 or 14 (armhf). [pomera-kernel](https://github.com/yasoteien/pomera-kernel) 2026.12.29 or later is recommended: with it, the hardware decodes JPEG wallpapers.

It was tested on Debian 13, and not yet on Debian 14.

## Installation

With the apt repository of pomera-kernel set up (the [SD image](https://github.com/yasoteien/pomera-dm250-image/releases/latest) has it):

```sh
sudo apt update
sudo apt install pometerm
```

## Use

Log in on the console and run `pometerm`.

| Action | On the Pomera: menu, then | Over ssh or in X: Ctrl+a, then |
|---|---|---|
| New tab | `c` | `c` |
| Tab by number | `F1`–`F10`, `1`–`9`, `0` | `1`–`9`, `0` |
| Next, previous tab | `→` `←`, `n` `p` | `n` `p` |
| Last tab | `Tab` | `Ctrl+a` |
| List of tabs | `w`, `"` | `w`, `"` |
| Rename, close a tab | `A`, `k` | `A`, `k` |
| Detach | `d` | `d` |
| Scrollback and copy, paste | `[`, `]` | `[`, `]` |
| Wallpaper, its brightness | `b`, `+` `-` | — |
| Font size | `↑` `↓` | — |
| List of keys | `?` | `?` |

Hold the menu key, or press and release it to see the keys at the bottom first.

`pometerm -r` attaches again, `pometerm -d -r` takes a session over from another terminal, and `pometerm -ls` lists the sessions.

Programs that draw on the whole screen, such as FDTP, the stock editor, rmp-jukebox and the games, can be started in a tab as usual. When they end, you are back in the tab.

`man pometerm` has all the options and settings.

### What fits on the screen

Without the row of the tabs; a Japanese character takes two columns.

| Font size | Columns | Rows |
|---|---|---|
| 16 | 128 | 32 |
| 18 | 113 | 29 |
| 20 | 102 | 26 |
| 22 | 93 | 24 |
| 24 | 85 | 22 |

### Split screen

pometerm does not split the screen, but Emacs in a tab does: `C-x 2` (above and below), `C-x 3` (side by side). With `M-x shell`, one of the parts can run commands.

## Settings

In `~/.config/pometerm/config`:

```ini
wallpaper = study
font_size = 20

[window emacs]
wallpaper = ~/Pictures/sea.jpg
wallpaper_brightness = 25
```

The wallpapers are `study` (the default), `fantasy`, `japan`, `castle`, `forest` and `sky`. With `wallpaper = rotate` each tab has another one.

JPEG is recommended for your own pictures. The Pomera has a hardware decoder for it: a picture of 1024×600 takes about 9 ms, and about 130 ms as PNG.

To use Claude Code or the like on another machine, set `claude_command = ssh -t user@host claude` and run `pometerm claude`. Claude Code does not run on the Pomera itself.

## Measured

On a Pomera DM250 with Debian 13 and kernel 7.3.11:

- 10,000 keys under each of seven conditions (much output, all CPUs busy, writing to the SD card, all at once, and others): none was lost.
- From a key to the new picture: 11.9 ms (median), 26.6 ms (longest of 200).
- CPU time in 20 seconds of doing nothing: 20 ms or less.

## Known problems

- With Emacs themes and the like that set a background colour, text can be hard to read over the bright parts of a wallpaper. Make the wallpaper darker (menu, then `-`), or set `tint = off`.
- No split screen, and no pictures (sixel).
- Lines are not wrapped again when the width changes.

This is the first release. Please report problems in the [issues](https://github.com/yasoteien/pometerm/issues).

## Building

See [docs/BUILD.md](docs/BUILD.md).

## License

GPL-2.0-or-later. [NOTICE.md](NOTICE.md) lists the parts. This is unofficial, private work without any warranty, and has no connection with King Jim Co., Ltd.
