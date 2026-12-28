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

<img src="docs/window.png" width="642" alt="The Games page: a 3D Super Nintendo in the middle, its neighbours at the edges, and below it 8 Games, 6 with stickers">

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
| Linux (x86-64) | `X7-Game-Scraper-…-linux-x86_64.AppImage` | Right-click it > *Properties*, allow running it as a program (or `chmod +x`), and double-click it. |

To update, replace the file with the new one. To remove the app, delete it,
and its settings folder if you like (see [Your data](#your-data)).

The builds are not signed, so your system warns you the first time:
- **Windows:** in the SmartScreen dialog, choose *More info*, then *Run anyway*.
  If the message says that *Smart App Control* blocked the app, there is no
  *Run anyway*: Windows makes no exception for a single app. It can only be
  turned off for all of them (*Windows Security > App & browser control*),
  which makes the computer less safe. Another computer works too.
  If the app does not open at all, get the
  [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)
  from Microsoft. Windows 11 and current Windows 10 have it already.
- **macOS:** the first time, macOS says that it could not check the app. Choose
  *Done*, not *Move to Trash*. Then open *System Settings > Privacy & Security*,
  scroll down to *Security* and choose *Open Anyway*. macOS may ask for your
  password. (On macOS 14 and older, right-click the app and choose *Open*.)
  When it asks whether the app may read files on a removable volume, choose
  *Allow*: that is the SD card.
- **Linux:** if nothing happens when you open it, start it in a terminal with
  `--appimage-extract-and-run`, and
  [report](https://github.com/X7-Game/x7-scraper/issues) what it prints.

## Use

1. Put the X7 Game SD card in your computer. The app finds its **X7DATA**
   drive on its own (a new card has it after the console's first start). If it
   does not, open the **Card** page and choose the drive (or a copy of it) with
   *Choose a folder…*.
   Without a card reader, connect the console's **OTG** port to the computer
   and choose *Transfer files* on the console: X7DATA then appears as a USB
   drive.
2. On the **Games** page, press **START** and choose what to scrape: only the
   games that have no sticker yet, or every game again. Or open a system with
   **A** and scrape it, or one game.
   The first time, the app downloads LaunchBox's database (about 110 MB)
   before it starts, and libretro-database's cheat archive (about 40 MB) when
   *Cheats* is on. You can go on using the window while it scrapes.
3. Eject the card on the computer and put it back in the console. (Over USB:
   eject the drive on the computer, and the console takes it back.)

A free [ScreenScraper account](https://www.screenscraper.fr/membreinscription.php)
gives you more requests a day and more threads. Sign in on the **Settings**
page. The other picture sources need no account.

### Controls

| Console | Keyboard | Mouse | What it does |
|---|---|---|---|
| D-pad | Arrow keys | Wheel, the round arrows | Move |
| A | Enter, A | Click | Open, choose |
| B | Esc, Backspace, B | Mouse back button, a click beside a panel | Back, close |
| X | X | Right-click on a console or a game, a click on the game in the centre | Options |
| Y | Y | | Stop the scrape, read the card again, show a sticker larger |
| START | Space | | Scrape the missing stickers, or every game again |
| L / R | L / R, Q / E | The tabs | Games, Card and Settings pages |
| L2 / R2 | Page Up / Page Down | The bar under the games | Jump by letter, or drag through the list |

Every hint at the bottom of the window is a button too. The letters are the
ones printed on your keys, on any keyboard. A gamepad works while the window is
in front, with the letters that are printed on it: like the console's, with B
at the bottom and A on the right, or like an Xbox pad's (see *Gamepad buttons*
below).
Ctrl + and Ctrl − make everything bigger or smaller (see *Interface size*
below). Keep the mouse on a name that is cut off to read all of it.

### Options for a game

Press **X**, right-click, or click the game in the centre to open its options.
They show its sticker as it is on the card; **Y**, or a click on it, shows it
larger.
- **Scrape this game:** scrape it again, even if it has a sticker.
- **Choose the match by hand:** search ScreenScraper by name and pick the
  right game. Use it when a game is not found, or when it found the wrong one.
  Its sticker is then looked for by that game's name, and its name and details
  replace the old ones. The card remembers your pick for the next scrapes.
- **Forget the match you picked:** the next scrape looks for the game by its
  file again.
- **Use your own picture…:** choose a PNG, JPEG, WebP, GIF or BMP file and it
  becomes the sticker. A picture in about the label's shape is used as it is.
  From a photo of the cartridge the app cuts out the label, and from any other
  picture the part with the title, as from a box front. You can also drag a
  picture file from your file manager and drop it on the cartridge in the
  middle of the game page.
- **Remove the sticker.**
- **Show only the games without a sticker**, or **those with a similar name**
  (see [below](#how-games-are-matched)), to go through them one after the
  other. *Show all games* brings the others back.

What you pick while a scrape runs is done as soon as it is over.

### Settings

| Setting | |
|---|---|
| Picture sources | Where stickers come from, tried in this order: the **LaunchBox** Games Database (the label, from a photo of the cartridge or disc, and box fronts), **libretro thumbnails** (box fronts), **ScreenScraper** (scans of the label, and box fronts) and **TheGamesDB** (box fronts). All but TheGamesDB have title screens too, and pictures of the game being played. The next source is asked when the one before it has no picture that fits the cartridge. Each can be turned off. Names and details come from ScreenScraper only, whichever source the sticker is from: the app asks it about every game first, and its name for a game helps to find the game at the others. When ScreenScraper cannot be used (a build without the developer key, or it refused the account), the others go on without it. |
| Preferred region | Which region's label, box and name to use when a game has several. The region in the file name, like `(Europe)`, comes first. For a file of several regions, like `(Japan, USA)`, yours is the first of them. |
| Language of the details | The language of the descriptions and genres in `gamelist.xml`. |
| Stickers | *Label, then box front* (the default) uses a source's label of the cartridge or disc, or its box front when it has no label that fits, before the next source is asked. *Box front, then label* looks for a box front at every source first. Neo Geo cartridges (`neogeo`) get ScreenScraper's title screen when there is neither. The arcade boards (`mame`, `fbneo`) always get the game's title screen: the label and box pictures of arcade games are photos of the cabinet or flyers. A vertical game's title screen is shown whole, between black bars. A home computer's game with neither label nor box gets its title screen too, cut to the label like a box front. Where the 3D model shows a screen and not a label (a Game & Watch, an Arduboy, a phone: see *Systems*), the sticker is the title screen, then a picture of the game being played, then the box front. With *Label only* no box front is used: a game without a label gets no sticker, or its title screen for a home computer or a Neo Geo. |
| Names the games already have | *Keep* (the default) keeps the names in `gamelist.xml`, also those you set yourself. *Replace* uses ScreenScraper's names. |
| Descriptions and ratings | Also write the description, rating, date, developer, publisher, genre and players into `gamelist.xml`. They replace the ones that are there: choose *Off* to keep your own. |
| Cheats | *On* (the default) also copies each game's cheat files from libretro-database into the card's `cheats/<system>/` folder, named after the game file (see [What the app writes on the card](#what-the-app-writes-on-the-card)). *Off*: the cheats folder is left alone. |
| Look inside files up to | Larger files (CD images) are matched by name and size only, which is faster. |
| Games at the same time | How many games to scrape at once. *Auto* is 4, or as many as your account allows when ScreenScraper is the only source. ScreenScraper never gets more requests at a time than your account allows. |
| Interface size | The size of everything in the window: 100% is the console's own size, up to 200%. The window grows with it. *Fit window* fills the window. Ctrl + and Ctrl − change it too, as does Ctrl with the mouse wheel; Ctrl 0 goes back to 100%. |
| Gamepad buttons | Which buttons are A and B. *Like the console* has B at the bottom and A on the right, *Like an Xbox pad* the other way round. *Auto* tells by the pad; choose one yourself if it is wrong (some pads say that they are an Xbox pad). |

## What the app writes on the card

The stickers and the `gamelist.xml` go into the folder of each system,
`X7DATA/roms/<system>/`:

| File | |
|---|---|
| `media/x7/<game>.x7l` | The sticker: an X7 Game label picture, in the shape of the system's label area and 128 pixels on its long side, in RGB565. |
| `gamelist.xml` | Each game's name and details. The app adds and updates entries, and leaves everything else as it was. |

The game's cheat file goes into `X7DATA/cheats/<system>/`, where the console
looks for it: `<game file without its extension>.cht`. Where libretro-database
has more than one file for a game, they are named after it with the
cheat-device ending the console knows: `<game> (Action Replay).cht`,
`<game> (Game Genie).cht`, `<game> (GameShark).cht` and so on. The game's own
name matters, not libretro's for it: a game called `Super Mario World (Europe).sfc`
gets `Super Mario World (Europe).cht` from libretro's `Super Mario World (USA).cht`
when its checksum or serial is that dump (see [How games are matched](#how-games-are-matched)).
A cheat file that is on the card already is left as it is: the console writes
the cheats you switch back into it. libretro-database's `(Rumbles)` files are
not cheats and are never copied.

Before a scrape changes a `gamelist.xml`, the app keeps a copy of it in
`X7DATA/system/x7-scraper/backup/<system>/`: the first one it ever found
there, and the last five. The copies are not next to the games, where the
console would list them as games. A damaged `gamelist.xml` is mended as far as
it can be read; one that cannot be read at all is replaced by a new one. Both
are kept in the backup folder too. The app's temporary files start with a dot,
so the console never shows them.

What the next scrape has to know is in `X7DATA/system/x7-scraper/notes.json`:
where a scrape was stopped, the games that are without names and details
because ScreenScraper did not answer, and the matches you chose by hand. While
a scrape runs, it also has the games whose names are not written yet: when the
card is pulled out, or the power fails, **START** offers to get them later. You
can delete the file.

### How a picture becomes a sticker

The label area of each 3D cartridge has a shape of its own, and few pictures
have that shape. The app looks for one that suits it:
- **A label** is shown whole if it can be, for its title often goes from edge
  to edge: it may be made narrower or flatter by up to a quarter for that. When
  more than a third of it would be lost, the app tries other regions, then the
  box front and the next sources. If none fits well, it uses the one that loses
  the least.
- **Parts the 3D cartridge has itself** are left out: the black GENESIS / MEGA
  DRIVE band and the yellow 32X bar. On the long strip of a Master System
  cartridge, the title stays whole.
- **A photo from LaunchBox:** the app knows the make of the cartridge by its
  outline, and cuts the label out of the photo. A photo of another kind of
  cartridge (a Famicom one for the NES) or one taken at an angle is not used.
- **A box front:** the part with the most to see is used, which is nearly
  always the one with the title. It is squeezed by a tenth at most.
- **A home computer's games** came on more than one kind of medium, and the
  photos are mixed. A photo is used only when it shows what the 3D model is: a
  cartridge for the VIC-20 and the Atari 800 (not a cassette), a floppy disk
  for the Amiga, Atari ST, DOS, PC-8800 and Sharp X1 (not a CD), a CD for
  ScummVM. A 3.5-inch disk is photographed either way up: the app tells by
  the disk's cut corner or the window in its metal shutter, and does not use a
  photo when it cannot tell. On a 5.25-inch disk it finds the label on the
  black jacket. Photos of Commodore 64 games are nearly all cassettes, so
  its cartridge gets the label scan or the box front.
- **A cassette:** the 3D model has its window and reels in the middle of the
  label. A cover is cut so that as much of its title as possible is above
  or below them.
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
   quickly.
3. For **arcade** games (`neogeo`, `mame`, `fbneo`), by the zip's own
   checksum and name, since the name is the game's short name. `mame` is the
   console's *Arcade* system and `fbneo` its *FB Alpha* one.

The free sources match more strictly. libretro's DATs (No-Intro, Redump,
FBNeo, MAME) name the dump exactly by its CRC, its file name or, for a
PlayStation or Mega-CD disc, its serial, and that name finds the thumbnail. The
app uses them to recognize files even when libretro is turned off as a picture
source. Only when nothing identifies the dump is it matched by title, which must
be the same once case, punctuation, accents and articles are ignored: *Super
Mario Bros.* is never taken for *Super Mario Bros. 3*, and a beta, demo or hack
box only for a beta, demo or hack. LaunchBox and TheGamesDB are matched by title
the same way (TheGamesDB by a disc's serial first). A game that none of its own
names finds is looked up by ScreenScraper's.

LaunchBox also has hacks, prototypes and other publishers' games under the
titles of famous ones. The brackets in the file's name then decide (*Tetris
(USA) (Tengen)* is not Nintendo's *Tetris*), its region, and how the title is
spelled (*Chrono Trigger+* is a hack of *Chrono Trigger*). A title that still
fits two different games is left alone. When no game is called so, one whose
title is written another way will do (*Gradius 2* for *Gradius II*), and so will
the only one that goes on with a subtitle (*Crash Bandicoot 3: Warped* for
*Crash Bandicoot 3*).

A game *matched by a similar name* may be the wrong one: its title at
ScreenScraper or LaunchBox is only like the file's, or it is a Game Boy Advance
hack that nobody knows, with the picture of the game it was made from. The game
page says so, and a game's options can show only those.

### Systems

The systems of X7 Game's `systems.txt` (v0.5.0-rc3), in the console's order:

| Folder | System | | Folder | System |
|---|---|---|---|---|
| `nes` | Nintendo NES / Famicom | | `intellivision` | Intellivision |
| `fds` | Famicom Disk System | | `vectrex` | Vectrex |
| `snes` | Super Nintendo / Super Famicom | | `o2em` | Odyssey² / Videopac |
| `gb` | Game Boy | | `channelf` | Fairchild Channel F |
| `gbc` | Game Boy Color | | `msx1` | MSX |
| `gba` | Game Boy Advance | | `msx2` | MSX2 |
| `pokemini` | Pokémon mini | | `zxspectrum` | ZX Spectrum |
| `virtualboy` | Virtual Boy | | `zx81` | Sinclair ZX81 |
| `gw` | Game & Watch | | `amstradcpc` | Amstrad CPC |
| `mastersystem` | Sega Master System | | `c64` | Commodore 64 |
| `megadrive` | Sega Mega Drive / Genesis | | `vic20` | Commodore VIC-20 |
| `gamegear` | Sega Game Gear | | `amiga600` | Amiga |
| `sg1000` | Sega SG-1000 | | `atari800` | Atari 800 |
| `segacd` | Sega CD / Mega CD | | `atarist` | Atari ST |
| `sega32x` | Sega 32X | | `pc88` | NEC PC-8800 |
| `pico` | Sega Pico | | `x1` | Sharp X1 |
| `pcengine` | PC Engine / TurboGrafx-16 | | `dos` | DOS |
| `pcenginecd` | PC Engine CD / TurboGrafx-CD | | `scummvm` | ScummVM |
| `supergrafx` | PC Engine SuperGrafx | | `pico8` | PICO-8 |
| `ngp` | Neo Geo Pocket | | `tic80` | TIC-80 |
| `ngpc` | Neo Geo Pocket Color | | `lowresnx` | LowRes NX |
| `wswan` | WonderSwan | | `arduboy` | Arduboy |
| `wswanc` | WonderSwan Color | | `chip8` | CHIP-8 |
| `supervision` | Watara Supervision | | `vaporspec` | VaporSpec |
| `atari2600` | Atari 2600 | | `psx` | PlayStation |
| `atari5200` | Atari 5200 | | `pocketstation` | PocketStation |
| `atari7800` | Atari 7800 | | `neogeo` | Neo Geo |
| `lynx` | Atari Lynx | | `mame` | Arcade |
| `colecovision` | ColecoVision | | `fbneo` | FB Alpha (CPS-1, CPS-2, Neo Geo) |

On these the sticker is not only a cartridge's or a disc's label:

| Folder | The sticker is |
|---|---|
| `gw`, `tic80`, `lowresnx`, `arduboy` | the game's screen |
| `zxspectrum`, `zx81`, `amstradcpc` | the cassette's label, the box front, or the title screen |
| `msx1`, `msx2`, `c64`, `vic20`, `atari800` | the cartridge's label, the box front, or the title screen |
| `amiga600`, `atarist`, `pc88`, `x1`, `dos` | the disk's label, the box front, or the title screen |
| `scummvm` | the CD's label, the box front, or the title screen |
| `chip8` | a picture of your own (*Use your own picture…*): no source has pictures of its games |
| `vaporspec` | a picture of your own: no source has pictures of its games |
| `pocketstation` | the game's screen (from LaunchBox: ScreenScraper does not have the system) |

The app also knows four systems that X7 Game has no emulator for: PC-FX
(`pcfx`), Thomson MO/TO (`thomson`), Java ME (`j2me`) and OpenBOR (`openbor`).
You can scrape them, but the console does not show their games. In the
carousel they come last, marked *not on the console*.

The console's *Ports* (`roms/ports`) bring their own box art, which the console
shows as it is, so the app leaves them alone.

### Things to know

- When you copied games to the card, or deleted some, come back to the window
  or press **Y**: the app reads the card again.
- Files ending in `.md` are games only in `roms/megadrive` and `roms/pico`,
  where they are Mega Drive and Pico ROMs. Anywhere else they are read-me files, and neither the
  console nor the app lists them. Older X7 Game builds hide every `.md`
  file; there, rename Mega Drive ROMs to `.gen` or `.smd`.
- LaunchBox and TheGamesDB come as whole databases (about 110 and 40 MB). They
  are downloaded when you scrape a system, once a month at most. For a single
  game, only LaunchBox's is, the first time you scrape one.
  After some updates of the app, LaunchBox's is downloaded once more: the new
  version reads more from it.
- *Every game again* also replaces the pictures you chose yourself. A game that
  no source has a picture of keeps the sticker it has.
- Cheats come from libretro-database's archive of RetroArch's *Update Cheats*
  (about 40 MB), downloaded the first time you scrape with *Cheats* on, once a
  month at most. They go in `X7DATA/cheats/<system>/` only; the game files are
  not touched. A game whose file libretro knows (its checksum or serial in a
  DAT, as for the pictures) gets the cheats of that dump even when its file is
  named otherwise. They are copied whenever a scrape runs, also when every
  game already has its sticker; a game that has its `<game>.cht` already is
  left alone. Files bigger than *Look inside files up to* go by their name
  (except PSX and Sega CD discs, which are known by their serial).
- ScreenScraper limits requests per day and per minute. The app paces itself.
  When the day's quota runs out, or ScreenScraper does not answer, the other
  sources go on without it. Later, **START** offers to get the *Names and
  details that are missing*, without touching a sticker. Without another
  source, the scrape stops.
- When a source does not answer, or refuses every request, a game keeps the
  sticker it has: the app does not replace it by a worse one. A game without
  one gets the next source's. At the end of the scrape the app asks that source
  once more.
- When the internet goes away during a scrape, or no source answers any more,
  the scrape waits up to 15 minutes for them to come back. The computer does
  not go to sleep while it scrapes.
- A scrape that stops early says how many games and which systems it did not
  reach (of the console's systems, the arcade ones are scraped last). **START**
  carries on from there: with *Only the missing stickers*, or after *Every game
  again* with *Go on where it stopped*. The place is kept on the card, so you
  can also go on another day, or on another computer.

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
libretro's lists are refreshed once a week; its DATs, its cheats archive and
the LaunchBox and TheGamesDB indexes once a month. You can delete the folder
whenever you like.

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
| `src-tauri/src/freeart/` | The free picture sources: libretro (with its DATs, the dumps' serials and the cheats archive), LaunchBox, TheGamesDB, and the strict title match |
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
