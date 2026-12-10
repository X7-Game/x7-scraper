# X7 Game Scraper

Cartridge and disc stickers for [X7 Game](https://github.com/MarsInsanity/X7Game)
SD cards, from [ScreenScraper.fr](https://www.screenscraper.fr).

The X7 Game frontend shows each game as a 3D cartridge (or disc, card or
board) with the game's label on it. X7 Game Scraper makes those labels. Put
the SD card in your computer, open the app, and press START. The app writes
the stickers and game names straight onto the card, in the formats the
console reads, so they show up the next time the console starts.

The window looks and works like the console: a carousel of 3D consoles, then
the system's games as cartridges with their stickers. It runs on Windows,
macOS and Linux.

## Install

There is nothing to install. Download the app for your system from the
[Releases](https://github.com/X7-Game/x7-scraper/releases) page, put it
anywhere and run it:

| System | File | |
|---|---|---|
| Windows 10 and 11 | `X7-Game-Scraper-…-windows-x64.zip` | Unzip it and run *X7 Game Scraper.exe*. |
| macOS (Intel and Apple silicon) | `X7-Game-Scraper-…-macos-universal.zip` | Unzip it and open *X7 Game Scraper*. Move it to *Applications* if you like. |
| Linux (x86-64) | `X7-Game-Scraper-…-linux-x86_64.AppImage` | Make it executable (`chmod +x`) and run it. |

To update, replace the file with the new one. To remove the app, delete it,
and its settings folder if you like (see [Your data](#your-data)).

The builds are not signed, so your system warns you the first time:
- **Windows:** in the SmartScreen dialog, choose *More info*, then *Run anyway*.
  The app uses Microsoft's WebView2, which comes with Windows 11 and current
  Windows 10. If the app does not open, get the
  [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)
  from Microsoft.
- **macOS:** macOS says it cannot check the developer. Open *System Settings >
  Privacy & Security* and choose *Open Anyway* (on macOS 14 and older you can
  also right-click the app and choose *Open*).
- **Linux:** the AppImage needs WebKitGTK 4.1, which most current
  distributions include.

## Use

1. Put the X7 Game SD card in your computer. The app finds its **X7DATA**
   drive on its own. If it does not, open the **Card** page and choose the
   drive (or a copy of it) with *Choose a folder…*.
2. On the **Games** page, press **START** to scrape every game that has no
   sticker yet. Or open a system with **A** and scrape it, or one game.
3. Eject the card and put it back in the console.

A free [ScreenScraper account](https://www.screenscraper.fr/membreinscription.php)
gives you more requests a day and more threads. Sign in on the **Settings**
page.

### Controls

| Console | Keyboard | Mouse | What it does |
|---|---|---|---|
| D-pad | Arrow keys | Wheel, the round arrows | Move |
| A | Enter | Click | Open, choose |
| B | Esc, Backspace | Mouse back button, a click beside a panel | Back, close |
| X | X | Right-click, a click on the game in the centre | Options |
| Y | Y | | Stop the scrape, rescan |
| START | Space | | Scrape the missing stickers |
| L / R | Q / E | The tabs | Games, Card and Settings pages |
| L2 / R2 | Page Up / Page Down | The bar under the games | Jump by letter, or drag through the list |

Every hint at the bottom of the window is a button too. A gamepad works,
laid out like the console's: B at the bottom, A on the right. Ctrl + and
Ctrl − make everything bigger or smaller (see *Interface size* below).

### Options for a game

Press **X**, right-click, or click the game in the centre to open its options:
- **Scrape this game:** scrape it again, even if it has a sticker.
- **Choose the match by hand:** search ScreenScraper by name and pick the
  right game. Use it when a game is not found, or when it found the wrong one.
- **Remove the sticker.**

### Settings

| Setting | |
|---|---|
| Preferred region | Which region's label and name to use when ScreenScraper has several. The region in the file name, like `(Europe)`, comes first. |
| Language of the details | The language of the descriptions and genres in `gamelist.xml`. |
| Stickers | *Label, then box front* (the default) uses the cartridge or disc label, or the box front when there is no label. Arcade games (`neogeo`, `fbneo`, `arcade`) get their title screen when ScreenScraper has neither, which is usual for arcade boards; a vertical game's title screen is shown whole, between black bars. On the arcade board (`fbneo`, `arcade`) the box is never used: for arcade games, ScreenScraper's "box" is a flyer or a photo of the cabinet. |
| Names already in gamelist.xml | *Keep* (the default) keeps names you set yourself. *Replace* uses ScreenScraper's names. |
| Details in gamelist.xml | Also write the description, rating, date, developer, publisher, genre and players. |
| Read checksums of files up to | Larger files (CD images) are matched by name and size only, which is faster. |
| Threads | How many games to scrape at once. *Auto* uses what your account allows. |
| Interface size | The size of the window's contents: 100% is the console's own size, up to 200%. *Fit window* fills the window. Ctrl + and Ctrl − change it too, as does Ctrl with the mouse wheel; Ctrl 0 goes back to 100%. |

## What the app writes on the card

Everything goes into the folder of each system, `X7DATA/roms/<system>/`:

| File | |
|---|---|
| `media/x7/<game>.x7l` | The sticker: an X7 Game label picture. The label is cropped to the shape of the system's label area and stored at 128 pixels on its long side, in RGB565. |
| `gamelist.xml` | Each game's name and details. The app adds and updates entries, and leaves everything else as it was. |

Before the app changes a `gamelist.xml`, it keeps a copy of it (the last
five) in `X7DATA/system/x7-scraper/backup/<system>/`. The copies are not next
to the games, where the console would list them as games. A `gamelist.xml`
that cannot be read is kept there too, and a new one is written. The app's
temporary files start with a dot, so the console never shows them.

### How games are matched

The app finds games the way the console does: the same folders, the same
hidden files, and games in their own folder (with a `.m3u`, `.cue` or `.chd`).
For each game it asks ScreenScraper:
1. **By checksum:** the CRC, MD5 and SHA-1 of the file. For a `.zip`, that is
   the game inside it. For an `.m3u`, it is the first disc.
2. **By name**, when the checksum is not known, or the file is too big to read
   quickly. Check stickers found by name: the game page marks them *found by
   name*.
3. For **arcade** games (`neogeo`, `fbneo`, `arcade`), by the zip's own
   checksum and name, since the name is the game's short name. `fbneo` holds
   FinalBurn sets and `arcade` holds MAME sets.

### Things to know

- Files ending in `.md` are games only in `roms/megadrive`, where they are
  Mega Drive ROMs. Anywhere else they are read-me files, and neither the
  console nor the app lists them. Older X7 Game builds hide every `.md`
  file; there, rename Mega Drive ROMs to `.gen` or `.smd`.
- ScreenScraper limits requests per day and per minute. The app paces itself,
  and stops with a message when the day's quota runs out. The message says
  how many games and which systems it did not reach (the arcade systems are
  scraped last). *Scrape the missing stickers* later carries on from there.

## Your data

The app keeps its settings in `settings.json`:

| System | Folder |
|---|---|
| Windows | `%APPDATA%\game.x7.scraper\` |
| macOS | `~/Library/Application Support/game.x7.scraper/` |
| Linux | `~/.config/game.x7.scraper/` |

That file holds your ScreenScraper user name and password in plain text. On
macOS and Linux, only your own account can read it. *Sign out* removes them.
The password is sent only to ScreenScraper.

## Build

You need [Node.js](https://nodejs.org) 22 or later, [Rust](https://rustup.rs),
and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your
system.

```sh
npm install
npm run tauri dev                           # run it

# build the portable app, as the releases have it
npm run tauri build -- --no-bundle          # Windows: src-tauri/target/release/x7-scraper.exe
npm run tauri build -- --bundles app        # macOS: the .app
npm run tauri build -- --bundles appimage   # Linux: the AppImage
```

`npm run check` type-checks the front end. `cargo test --manifest-path
src-tauri/Cargo.toml` runs the back end's tests.

### The ScreenScraper developer login

ScreenScraper's API needs a developer login as well as the user's. It is not
in this repository: the build reads it from the environment and masks it in
the program. A build without it runs but cannot scrape.

| Variable | |
|---|---|
| `X7_SS_DEVID` | The developer login |
| `X7_SS_DEVPASSWORD` | The developer password |
| `X7_SS_SOFTNAME` | Optional: the software name sent to ScreenScraper (default `X7GameScraper/<version>`) |

For a local build, set them in your shell first. On GitHub, the workflow reads
them from the repository's secrets. The maintainer sets them once:

```sh
gh secret set X7_SS_DEVID --repo X7-Game/x7-scraper
gh secret set X7_SS_DEVPASSWORD --repo X7-Game/x7-scraper
```

The masking only keeps the login out of a casual look at the program. Anyone
can recover it from a build, as with any program that ships one.

### Releases

[`.github/workflows/build.yml`](.github/workflows/build.yml) tests every push
and pull request. On `main` it builds the portable Windows, macOS and Linux
apps and keeps them as workflow artifacts. A `v*` tag builds them into a
draft release, which is published by hand. A tag with a hyphen, such as
`v0.2.0-beta.1`, makes it a pre-release. The macOS app is signed ad hoc (not
with a developer certificate), which Apple silicon Macs need to open it.

## Source layout

| Path | |
|---|---|
| `src/` | The window (TypeScript, WebGL2): the pages, and a port of the frontend's 3D renderer |
| `src-tauri/src/` | The back end (Rust): finding cards and games, checksums, ScreenScraper, stickers, `gamelist.xml` |
| `models/` | The frontend's 3D consoles and media |

## Credits and licences

X7 Game Scraper is free software under the GNU General Public License,
version 3 or later. See [LICENSE](LICENSE).

- **3D models** (`models/`): the consoles, cartridges and discs of
  [X7 Game](https://github.com/MarsInsanity/X7Game) (`assets/models`),
  GPL-3.0. They carry no logos or trademarks.
- **Game data and pictures:** [ScreenScraper.fr](https://www.screenscraper.fr)
  and its contributors. The app only fetches them; they stay under
  ScreenScraper's terms.
- **Roboto**, the frontend's font: SIL Open Font License 1.1, via
  [Fontsource](https://fontsource.org).
- **[Tauri](https://tauri.app)** and its dialog and opener plugins:
  MIT or Apache-2.0.
- **Rust crates:** reqwest, serde, serde_json, image, crc32fast, md-5, sha1,
  base64 (MIT or Apache-2.0); rustls (Apache-2.0, ISC or MIT); ring
  (Apache-2.0 and ISC); tokio, zip, sysinfo (MIT).

X7 Game Scraper is not affiliated with ScreenScraper or with any console
maker. Names of consoles are used only to say which games a folder holds.
