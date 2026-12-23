# X7 Game Scraper

Cartridge and disc stickers for [X7 Game](https://github.com/MarsInsanity/X7Game)
SD cards. The app cuts the labels out of the LaunchBox Games Database's photos
of the cartridges. Where LaunchBox has none that fits, it uses box art from
there and from libretro's thumbnails, as
[MainUI](https://github.com/MarsInsanity/MainUI) does, then the scans of
[ScreenScraper.fr](https://www.screenscraper.fr). The games' names,
descriptions and ratings always come from ScreenScraper.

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
2. On the **Games** page, press **START** and choose what to scrape: only the
   games that have no sticker yet, or every game again. Or open a system with
   **A** and scrape it, or one game.
3. Eject the card and put it back in the console.

A free [ScreenScraper account](https://www.screenscraper.fr/membreinscription.php)
gives you more requests a day and more threads. Sign in on the **Settings**
page. The other picture sources need no account.

### Controls

| Console | Keyboard | Mouse | What it does |
|---|---|---|---|
| D-pad | Arrow keys | Wheel, the round arrows | Move |
| A | Enter | Click | Open, choose |
| B | Esc, Backspace | Mouse back button, a click beside a panel | Back, close |
| X | X | Right-click, a click on the game in the centre | Options |
| Y | Y | | Stop the scrape, rescan |
| START | Space | | Scrape the missing stickers, or every game again |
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
  Its sticker is then looked for by that game's name.
- **Use your own picture…:** choose a PNG, JPEG, WebP, GIF or BMP file and it
  becomes the sticker: its middle, in the shape of the label. You can also
  drag a picture file from your file manager and drop it on the cartridge in
  the middle of the game page.
- **Remove the sticker.**

### Settings

| Setting | |
|---|---|
| Picture sources | Where stickers come from, tried in this order: the **LaunchBox** Games Database (the label, from a photo of the cartridge or disc, and box fronts), **libretro thumbnails** (box fronts), **ScreenScraper** (scans of the label, and box fronts) and **TheGamesDB** (box fronts). All but TheGamesDB have title screens too, and pictures of the game being played. The next source is asked when the one before it has no picture that fits the cartridge. Each can be turned off. Names and details come from ScreenScraper only, whichever source the sticker is from: the app asks it about every game first, and its name for a game helps to find the game at the others. When ScreenScraper cannot be used (a build without the developer key, or it refused the account), the others go on without it. |
| Preferred region | Which region's label and name to use when ScreenScraper has several, and which region's cartridge and box the free sources pick. The region in the file name, like `(Europe)`, comes first. |
| Language of the details | The language of the descriptions and genres in `gamelist.xml`. |
| Stickers | *Label, then box front* (the default) uses a source's label of the cartridge or disc, or its box front when it has no label that fits, before the next source is asked. *Box front, then label* looks for a box front at every source first. Neo Geo cartridges (`neogeo`) get ScreenScraper's title screen when there is neither. The arcade boards (`mame`, `fbneo`) always get the game's title screen: the label and box pictures of arcade games are photos of the cabinet or flyers. A vertical game's title screen is shown whole, between black bars. A home computer's game with neither label nor box gets its title screen too, cut to the label like a box front. Where the 3D model shows a screen and not a label (a Game & Watch, an Arduboy, a phone: see *Systems*), the sticker is the title screen, then a picture of the game being played, then the box front. With *Label only* no box front is used: a game without a label gets no sticker. |
| Names already in gamelist.xml | *Keep* (the default) keeps names you set yourself. *Replace* uses ScreenScraper's names. |
| Details in gamelist.xml | Also write the description, rating, date, developer, publisher, genre and players. |
| Read checksums of files up to | Larger files (CD images) are matched by name and size only, which is faster. |
| Threads | How many games to scrape at once. *Auto* uses what your account allows. |
| Interface size | The size of the window's contents: 100% is the console's own size, up to 200%. *Fit window* fills the window. Ctrl + and Ctrl − change it too, as does Ctrl with the mouse wheel; Ctrl 0 goes back to 100%. |

## What the app writes on the card

Everything goes into the folder of each system, `X7DATA/roms/<system>/`:

| File | |
|---|---|
| `media/x7/<game>.x7l` | The sticker: an X7 Game label picture, in the shape of the system's label area and 128 pixels on its long side, in RGB565. |
| `gamelist.xml` | Each game's name and details. The app adds and updates entries, and leaves everything else as it was. |

Before the app changes a `gamelist.xml`, it keeps a copy of it (the last
five) in `X7DATA/system/x7-scraper/backup/<system>/`. The copies are not next
to the games, where the console would list them as games. A `gamelist.xml`
that cannot be read is kept there too, and a new one is written. The app's
temporary files start with a dot, so the console never shows them.

### How a picture becomes a sticker

The label area of each 3D cartridge has a shape of its own, and few pictures
have that shape. The app looks for one that suits it:
- **A label** is shown whole if it can be: it is squeezed a little (12 % at
  most) before anything is cut off. When more than a third of it would be lost,
  the app tries other regions, then the box front and the next sources. If none
  fits well, it uses the one that loses the least.
- **Parts the 3D cartridge has itself** are left out: the black GENESIS / MEGA
  DRIVE band and the yellow 32X bar. On the long strip of a Master System
  cartridge, the title stays whole.
- **A photo from LaunchBox:** the app knows the make of the cartridge by its
  outline, and cuts the label out of the photo. A photo of another kind of
  cartridge (a Famicom one for the NES) or one taken at an angle is not used.
- **A box front:** the part with the most to see is used, which is nearly
  always the one with the title.
- **A home computer's games** came on more than one kind of medium, and the
  photos are mixed. A photo is used only when it shows what the 3D model is: a
  cartridge for the VIC-20 and the Atari 800 (not a cassette), a floppy disk
  for the Amiga, Atari ST, DOS, PC-8800 and Sharp X1 (not a CD), a CD for
  ScummVM. A 3.5-inch disk is photographed either way up: the app tells by
  the disk's cut corner or its metal shutter, and does not use a photo when
  it cannot tell. Photos of Commodore 64 games are nearly all cassettes, so
  its cartridge gets the label scan or the box front.
- **A screen** (a title screen, or the game being played) is shown whole,
  between black bars where its shape differs from the model's screen.
- **A PICO-8 cartridge** that is a `.p8.png` file is its own picture: the
  console shows the file itself, and the app makes no sticker for it. A `.p8`
  text cartridge gets one like any other game.

### How games are matched

The app finds games the way the console does: the same folders, the same
hidden files, and games in their own folder (with a `.m3u`, `.cue` or `.chd`).
For each game it asks ScreenScraper:
1. **By checksum:** the CRC, MD5 and SHA-1 of the file. For a `.zip`, that is
   the game inside it. For an `.m3u`, it is the first disc.
2. **By name**, when the checksum is not known, or the file is too big to read
   quickly. Check stickers found by name: the game page marks them *found by
   name*.
3. For **arcade** games (`neogeo`, `mame`, `fbneo`), by the zip's own
   checksum and name, since the name is the game's short name. `mame` is the
   console's *Arcade* system and `fbneo` its *FB Alpha* one.

The free sources match strictly, as MainUI does. libretro's DATs (No-Intro,
Redump, FBNeo, MAME) name the dump exactly by its CRC, its serial (Game Boy
Advance, PlayStation, Mega-CD) or its file name, and that name finds the
thumbnail. Only when nothing identifies the dump is it matched by title, which
must be the same once case, punctuation, accents and articles are ignored:
*Super Mario Bros.* is never taken for *Super Mario Bros. 3*, and a beta, demo
or hack box only for a beta, demo or hack. LaunchBox and TheGamesDB are matched
by title the same way (TheGamesDB by a disc's serial first). A game that none
of its own names finds is looked up by ScreenScraper's. LaunchBox also has
hacks, prototypes and other publishers' games under the titles of famous ones.
The brackets in the file's name then decide (*Tetris (USA) (Tengen)* is not
Nintendo's *Tetris*), its region, and how the title is spelled (*Chrono
Trigger+* is a hack of *Chrono Trigger*). A title that still fits two different
games is left alone.

### Systems

The systems of X7 Game's `systems.txt`, in the console's order:

| Folder | System | | Folder | System |
|---|---|---|---|---|
| `nes` | Nintendo NES / Famicom | | `atari2600` | Atari 2600 |
| `fds` | Famicom Disk System | | `atari5200` | Atari 5200 |
| `snes` | Super Nintendo / Super Famicom | | `atari7800` | Atari 7800 |
| `gb` | Game Boy | | `lynx` | Atari Lynx |
| `gbc` | Game Boy Color | | `colecovision` | ColecoVision |
| `gba` | Game Boy Advance | | `intellivision` | Intellivision |
| `pokemini` | Pokémon mini | | `vectrex` | Vectrex |
| `virtualboy` | Virtual Boy | | `o2em` | Odyssey² / Videopac |
| `mastersystem` | Sega Master System | | `msx1` | MSX |
| `megadrive` | Sega Mega Drive / Genesis | | `msx2` | MSX2 |
| `gamegear` | Sega Game Gear | | `zxspectrum` | ZX Spectrum |
| `sg1000` | Sega SG-1000 | | `amstradcpc` | Amstrad CPC |
| `segacd` | Sega CD / Mega CD | | `pico8` | PICO-8 |
| `sega32x` | Sega 32X | | `psx` | PlayStation |
| `pico` | Sega Pico | | `neogeo` | Neo Geo |
| `pcengine` | PC Engine / TurboGrafx-16 | | `mame` | Arcade |
| `pcenginecd` | PC Engine CD / TurboGrafx-CD | | `fbneo` | FB Alpha (CPS-1, CPS-2, Neo Geo) |
| `wswan`, `wswanc` | WonderSwan, WonderSwan Color | | `ngp`, `ngpc` | Neo Geo Pocket, Pocket Color |

The app is also ready for the systems X7 Game is getting next. They come
after the others in the carousel, marked *not on the console yet*: you can
scrape them now, and the console shows the stickers once it lists the system.

| Folder | System | The sticker is |
|---|---|---|
| `supergrafx` | PC Engine SuperGrafx | the HuCard's label, or the box front |
| `pcfx` | PC-FX | the disc's label, or the box front |
| `channelf` | Fairchild Channel F | the cartridge's label, or the box front |
| `supervision` | Watara Supervision | the cartridge's label, or the box front |
| `gw` | Game & Watch | the game's screen |
| `arduboy` | Arduboy | the game's screen |
| `pocketstation` | PocketStation | the game's screen (from LaunchBox: ScreenScraper does not have the system) |
| `c64` | Commodore 64 | the cartridge's label, the box front, or the title screen |
| `vic20` | Commodore VIC-20 | the cartridge's label, the box front, or the title screen |
| `amiga600` | Amiga | the disk's label, the box front, or the title screen |
| `atari800` | Atari 800 | the cartridge's label, the box front, or the title screen |
| `atarist` | Atari ST | the disk's label, the box front, or the title screen |
| `zx81` | ZX81 | the cassette's label, the box front, or the title screen |
| `thomson` | Thomson MO/TO | the cartridge's label, the box front, or the title screen |
| `pc88` | NEC PC-8800 | the disk's label, the box front, or the title screen |
| `x1` | Sharp X1 | the disk's label, the box front, or the title screen |
| `dos` | DOS / PC | the disk's label, the box front, or the title screen |
| `j2me` | Java ME | the game's screen |
| `scummvm` | ScummVM | the CD's label, the box front, or the title screen |
| `openbor` | OpenBOR | the title screen, on an arcade board |
| `tic80` | TIC-80 | the game's screen |
| `lowresnx` | LowRes NX | the game's screen |
| `chip8` | CHIP-8 | a picture of your own (*Use your own picture…*): no source has pictures of its games |
| `vaporspec` | VaporSpec | a picture of your own: no source has pictures of its games |

The console's *Ports* (`roms/ports`) bring their own box art, which the console
shows as it is, so the app leaves them alone.

### Things to know

- Files ending in `.md` are games only in `roms/megadrive` and `roms/pico`,
  where they are Mega Drive and Pico ROMs. Anywhere else they are read-me files, and neither the
  console nor the app lists them. Older X7 Game builds hide every `.md`
  file; there, rename Mega Drive ROMs to `.gen` or `.smd`.
- LaunchBox and TheGamesDB come as whole databases (about 110 and 40 MB). They
  are downloaded when you scrape a system, once a month at most. For a single
  game, only LaunchBox's is, the first time you scrape one.
  After an update of the app that adds systems, LaunchBox's is downloaded
  once more: the app's index of it has to take them in.
- *Every game again* also replaces the pictures you chose yourself. A game that
  no source has a picture of keeps the sticker it has.
- ScreenScraper limits requests per day and per minute. The app paces itself.
  When the day's quota runs out, the other sources go on without it, and the
  rest of the games get no names or details. Without another source, the scrape
  stops.
- A scrape that stops early says how many games and which systems it did not
  reach (the arcade systems are scraped last). **START** carries on from there:
  with *Only the missing stickers*, or after *Every game again* with *Go on
  where it stopped*, until you close the app.

## Your data

The app keeps its settings in `settings.json`:

| System | Folder |
|---|---|
| Windows | `%APPDATA%\game.x7.scraper\` |
| macOS | `~/Library/Application Support/game.x7.scraper/` |
| Linux | `~/.config/game.x7.scraper/` |

The free sources' lists and indexes are kept in the app's cache folder
(Windows: `%LOCALAPPDATA%\game.x7.scraper\`, macOS:
`~/Library/Caches/game.x7.scraper/`, Linux: `~/.cache/game.x7.scraper/`).
libretro's lists are refreshed once a week, its DATs and the LaunchBox and
TheGamesDB indexes once a month. You can delete the folder whenever you like.

The settings file holds your ScreenScraper user name and password in plain text. On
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
the program. A build without it runs, and scrapes from the free sources only.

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
| `src-tauri/src/freeart/` | The free picture sources: libretro (with its DATs and the dumps' serials), LaunchBox, TheGamesDB, and the strict title match |
| `models/` | The frontend's 3D consoles and media |

## Credits and licences

X7 Game Scraper is free software under the GNU General Public License,
version 3 or later. See [LICENSE](LICENSE).

- **3D models** (`models/`): the consoles, cartridges and discs of
  [X7 Game](https://github.com/MarsInsanity/X7Game) (`assets/models`),
  GPL-3.0. They carry no logos or trademarks.
- **Game data and pictures:** [ScreenScraper.fr](https://www.screenscraper.fr)
  and its contributors; [libretro-thumbnails](https://github.com/libretro-thumbnails)
  and [libretro-database](https://github.com/libretro/libretro-database); the
  [LaunchBox Games Database](https://gamesdb.launchbox-app.com); and
  [TheGamesDB](https://thegamesdb.net). The app only fetches them; they stay
  under their own terms. The matching of the free sources follows
  [MainUI](https://github.com/MarsInsanity/MainUI).
- **Roboto**, the frontend's font: SIL Open Font License 1.1, via
  [Fontsource](https://fontsource.org).
- **[Tauri](https://tauri.app)** and its dialog and opener plugins:
  MIT or Apache-2.0.
- **Rust crates:** reqwest, serde, serde_json, image, crc32fast, md-5, sha1,
  base64, regex, unicode-normalization (MIT or Apache-2.0); rustls (Apache-2.0, ISC or MIT); ring
  (Apache-2.0 and ISC); tokio, zip, sysinfo (MIT).

X7 Game Scraper is not affiliated with ScreenScraper, libretro, LaunchBox,
TheGamesDB or any console maker. Names of consoles are used only to say which games a folder holds.
