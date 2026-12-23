# Boss Route

An Elden Ring mod that shows, on top of the game:

- your deaths, in-game time and boss count
- the next boss and where it is
- a checklist of every boss you still have to beat, 165 in the base game and 42 in Shadow of the
  Erdtree, in an order that never locks you out of one

The checklist ticks itself, because it reads the same event flags the game saves when a boss dies.
On the world map, the mod marks the next boss and the entrance of the cave, dungeon or castle it is
in. It can also unlock the whole map.

![The boss list, and the two markers on the map](docs/screenshot.png)

**[Download the latest release](https://github.com/Kesuhi/elden-ring-checklist-mod/releases/latest)**

**Offline only.** Mods need the game to run without Easy Anti-Cheat. Never load this mod with
anti-cheat on, or you risk a ban.

## What you need

- Elden Ring on PC. Tested with version 1.17.2. Shadow of the Erdtree is optional.
- One of these mod loaders:

| Loader | Download | Notes |
|---|---|---|
| **me3** (recommended) | [Installer](https://github.com/garyttierney/me3/releases/latest) · [Guide](https://me3.help/en/latest/) | Tested with 0.14.0. Starts the game without anti-cheat |
| Elden Mod Loader | [Nexus](https://www.nexusmods.com/eldenring/mods/117) · [GitHub](https://github.com/techiew/EldenRingModLoader) | Not tested with 1.17.2. Also needs a way to [turn anti-cheat off](https://www.nexusmods.com/eldenring/mods/90) |
| Mod Engine 2 | [GitHub](https://github.com/soulsmods/ModEngine2/releases/latest) | Not tested with 1.17.2, and no longer developed |

Nothing else has to be installed.

## Install

Unpack the zip from the [latest release](https://github.com/Kesuhi/elden-ring-checklist-mod/releases/latest),
then follow the steps for your loader. The mod does not change any game files. It is a good idea to
back up your saves in `%APPDATA%\EldenRing` first, as with any mod.

### me3

1. Install me3.
2. Keep `boss_route.me3`, `boss_route.dll` and `boss_route.toml` together in one folder.
3. Double-click `boss_route.me3`.

To play on a copy of your save, remove the `#` in front of `savefile` in `boss_route.me3`.

If the game crashes at startup: me3 0.14.0 has a
[known problem with Elden Ring 1.17](https://github.com/garyttierney/me3/issues/877), even with no
mods. The profile works around it with `disable_arxan = true`, which turns off the game's own code
protection. That fixed it in our tests, but some players report that it does not help them.

### Elden Mod Loader

Put `boss_route.dll` and `boss_route.toml` into `Game\mods`. This loader does not turn anti-cheat
off, so you have to do that yourself.

### Mod Engine 2

Put the files next to `config_eldenring.toml` and set `external_dlls = [ "boss_route.dll" ]`.

## Keys

| Key | What it does |
|---|---|
| `=` (the `+` key on a German keyboard) | Open or close the boss list |
| `-` | With the list open: open the next region. With the mouse on the overlay: click there |
| Page Up, Page Down | Scroll the list |
| Ctrl+`=`, Ctrl+`-` | Make the overlay bigger or smaller |
| F6 | Show or hide the overlay |
| F8 | Point the markers at the following boss instead |
| Shift+F8 | Back to the first boss left in the route |
| F9, then F9 again | Unlock the whole map |
| F7 | Change the keys |

The region of the next boss opens by itself. While you play, the game holds the mouse in the middle
of the screen, so use `-` to go through the other regions one by one.

In menus and on the map the mouse is free. Point at the stats to open or close the list, or at a
region to open or close it, and press `-`. A normal click works too, but the game also reacts to it
and may close its menu.

Unlocking the map is saved in your save file and cannot be undone. It does not collect the map
fragments or change anything else.

### Change the keys

Press F7 in the game to see every key. Page Up and Page Down choose one, `-` changes it, and then
you press the new key, with Ctrl, Shift or Alt if you like. Mouse buttons 3 to 5 work too. Esc keeps
the old key, and F7 closes the list. In menus and on the map you can also point at a key with the
mouse and press `-`.

- The keys are saved at once and stay for the next start.
- If another action already has the key, the two swap.
- "Reset every key" at the end brings the defaults back.
- The mod never blocks a key, so the game reacts to it as well. Pick keys the game does not use.

## Settings

The size goes from 50 % to 300 % in steps of 10 %, and the mod remembers it. It is the `scale` in
`boss_route.toml`, where you can also change the corner, the opacity and more.

## Map markers

- The round red pin is the boss. Its label is the boss's name.
- The doorway is the way in, for bosses inside something. Its label is the name of the place. For a
  legacy dungeon or an underground area, it is the site of grace at the entrance.
- Bosses in the open have no doorway.
- If you pick another boss while the map is open, close and reopen the map to see the pins move.
- Turn the pins off with `marker = false` or `entrance_marker = false`.

## Good to know

- The overlay appears once a character is loaded, and hides on loading screens.
- During a boss fight only time, bosses and deaths stay. Turn that off with
  `only_stats_in_boss_fights = false`.
- If something does not work, look at `boss_route.log` next to the DLL. After a game patch, only
  the features whose code the mod can no longer find are switched off.

## Build

Needs [Rust](https://rustup.rs) and the
[Visual Studio C++ build tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/).

    cargo test
    powershell -ExecutionPolicy Bypass -File tools\package.ps1

The result is in `dist`. The route is in `data/route.txt`, and can be edited by hand. The places and
text ids in `data/positions.csv` and `data/entrances.csv` were read from the game's own files,
version 1.17.2.

## Built with

- [hudhook](https://github.com/veeenu/hudhook), [imgui-rs](https://github.com/imgui-rs/imgui-rs) and
  [Dear ImGui](https://github.com/ocornut/imgui) draw the overlay.
  [MinHook](https://github.com/TsudaKageyu/minhook) comes with hudhook.
- [Open Sans](https://github.com/googlefonts/opensans) is the font.
- [EROverlay](https://github.com/soarqin/EROverlay) is the source of the boss flags.
- [MapForGoblins](https://github.com/VirusAlex/ERR-MapForGoblins-DLL) helped to understand the map
  markers.
- The look is modelled on the overlay in The Nightmare Seed, and was written from scratch.

The libraries and the font are part of the DLL, so there is nothing to download. Their licences are in
[THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).

## Licence

[MIT](LICENSE). This is a fan project, not connected to FromSoftware or Bandai Namco.
