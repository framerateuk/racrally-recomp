# RAC Rally Enhanced

**The 3D accelerated version we didn't get in 1996.**

Network Q RAC Rally Championship, the original PC game, with GPU rendering, widescreen, 60 frames a second, new night
lighting and a controller that rumbles. No DOSBox, no emulator.

<p align="center">
  <img src="assets/racrally/windows-ultrawide.jpg" width="100%" alt="RAC Rally Enhanced on Windows at 3840 x 1600: six rivals on a lakeside road under the hills, the instruments spread out to the sides">
</p>
<p align="center"><em>On Windows at 3840 x 1600 (21:9 ultrawide).</em></p>

<p align="center">
  <img src="assets/racrally/deck-snow-night.jpg" width="100%" alt="RAC Rally Enhanced on the Steam Deck: a snowy night stage between tall trees, headlights on the road ahead, red light from the cars' rear lamps on the snow">
</p>
<p align="center"><em>A snow stage at night on the Steam Deck (1280 x 800), with the modern headlights.</em></p>

**Network Q RAC Rally Championship** (Magnetic Fields / Europress, 1996) running natively on Windows 10 / 11 and on
the Steam Deck. The game's own code runs directly on your processor, with a modern renderer, widescreen, high frame
rates and controller support around it.

> [!IMPORTANT]
> No game files are included. You need your own Network Q RAC Rally Championship CD.

## What this project is (and what it isn't)

This project is about keeping an old game going: getting it to work on modern systems, in a way that suits modern screens and modern
controllers and does what players expect today, so that people can keep playing the games they own.

It **isn't** a remaster. There are no new car models, no hi-res textures and no attempt to make everything HD or 4K. The cars, the
stages and the music are the ones from the 1996 CD. They are drawn sharply, smoothly and at the shape of your screen, and the game
underneath is still the original.

There is no official remake or remaster of this game that I know of. If one ever comes, please buy it, and support the people keeping
these games alive.

## What's new

### The picture

- **The Modern Renderer**: the original drew everything in software and never had a 3D card version. Here the road,
  scenery, cars, smoke, dust, rain and snow are drawn on the GPU (Direct3D 11) at your display's resolution, with
  bilinear filtering and render scaling.
- **Widescreen**, at any aspect ratio up to ultrawide: you see more at the sides (Hor+), nothing is stretched. Rain and
  snow cover the whole width.
- **Instruments spread out** to the sides of a wide screen, or centred as in 1996.
- **60 frames a second, or your display's refresh rate**: the driving still runs at its original 50 steps a second, so the
  cars handle as they always did, with extra frames drawn in between for smooth motion.

### The lighting

The night stages were dark, with the headlights' glow falling off in visible bands. In the settings, *Night lighting*:

- **Smooth** (the default): the game's own light in full colour, without the bands. Fog gets the same, and
  thickens gradually instead of standing in front of you like a wall.
- **Modern headlights**: two real beams, brighter in the middle with soft edges, and a red glow from the rear lights that
  gets stronger when you brake.
- **Original**: the 17 steps of 1996.

The headlights can still be damaged, in all three: with both gone, you finish the stage in near darkness.

### CRT emulation

Miss the old monitor? The CRT tab in the settings turns the picture into that of a cathode-ray tube, scanlines, curved
glass and all:

- **108 RetroArch CRT shaders** (crt-royale, crt-geom, crt-guest-advanced, crt-lottes, newpixie and many more), through a
  built-in port of [ShaderGlass](https://github.com/mausimus/ShaderGlass).
- Works with the new renderer and with the original picture.
- Every shader's own settings can be changed, with search, favourites and saved profiles.

### The controls

- **Automatic 1st gear, no more sitting on the start line**: even with automatic gears, the original waits in neutral
  until you press gear up, at every single start. Here you just accelerate after "Go!" and the car goes into 1st by
  itself. It can be turned off.
- **A pause menu**: press Menu (Start) while driving for *Resume*, *Settings* and *Retire from stage*. The original only
  had keys for this, and "Retire (y/n)" could not be answered from a controller.
- **Controllers as they should be**: analogue steering and pedals, gears on the bumpers, camera on Y, and the menus on the
  D-pad, one option at a time. Already calibrated and set up from the first start.
- **Vibration**: the engine's note as a light buzz that follows the revs, crashes by how hard you hit, landings after a jump, and
  the road under the wheels: nothing on tarmac, more on the rough. Off, low, medium or high.
- **A settings menu** in the game (F12, or View), which stops the stage while it is open.
- **One place for the controls**: *Control Options* in the game opens that menu. The original page had a switch that turned the
  controller off and others that mixed up its pedals and buttons.

### The rest

- **It installs the game for you**, straight from your CD image. No DOS, no setup program.
- **The sound and music**: the effects, films and spoken car descriptions, with the CD's music played from your image.
- **The original look** is still there: set the renderer to *Original (software)*.

## Setting up

1. Make a new folder and unzip this program into it.
2. Put your CD in the same folder, as a CD image (`.cue` and `.bin`).
3. Run `RACRallyEnhanced.exe`.

```
RACRallyEnhanced.exe
Rally.cue
Rally.bin
```

The first time it runs, the program installs the game into a folder named `RALLYC` (about 90 MB, a few seconds). If it
is interrupted, just run it again.

**Keep the CD image:** the game looks for its CD, and the music is played from it. An `.iso` works too, but has no music.
The music tracks have to be raw (`.bin`) or `.wav`: from a copy with MP3, OGG or FLAC tracks there is no music.

If you have the game installed already, put its `RALLYC` folder beside the program instead, with the CD image: the
settings and records in it are taken over.

To update, put the new `RACRallyEnhanced.exe` in place of the old one (up to version 0.1.0 it was called `RACRallyRecomp.exe`: delete
that, and point your Steam shortcut at the new name). Your settings and records stay.

### Steam Deck

1. Set up the folder as above, anywhere on the Deck.
2. In Desktop Mode, open Steam: *Games > Add a Non-Steam Game to My Library*, browse to `RACRallyEnhanced.exe` and add it.
3. In the shortcut's *Properties*:
   - *Compatibility*: force **Proton 11**.
   - *Launch options*: `PROTON_USE_WOW64=1 %command%`
   - *Controller*: the **Gamepad** layout (the pad as itself, nothing on the trackpads).
4. Back in Gaming Mode, play.

## Controls

| Action | Controller | Keyboard |
|---|---|---|
| Steer | Left stick or D-pad | Left / Right |
| Accelerate | Right trigger | Up |
| Brake / reverse | Left trigger | Down |
| Gear up / down | RB / LB | Q / A |
| Camera | Y | C |
| Pause menu: resume, settings, retire | Menu | |
| Pause | | P |
| Retire | | Esc, then Y or N |
| **In the menus** | | |
| Move | D-pad | Arrow keys |
| Confirm | A | Enter |
| Back | B or Menu | Esc |
| **Settings** | | |
| Open / close the settings | View | F12 |
| Previous / next tab | LB / RB | Page Up / Page Down |

Plug the controller in before you start the program.

**Controllers: XInput only** (Xbox controllers and pads that act as one). A PlayStation controller (DS4 / DualSense) or
other DirectInput pad is not seen as it is: add the game to Steam as a non-Steam game with Steam Input on, or use
DS4Windows, so that it appears as an Xbox controller.

## Settings

**F12** (controller: View) opens the settings: display and aspect ratio, render scale, texture filtering, frame rate,
VSync, the renderer, volumes, controller dead zones and response, and CRT shaders. The stage stops while they are open.
They are kept in `data\settings.ini` beside the program. If the game does not start, `logs\runtime.log` says why.

- **Night lighting** (Graphics): *Smooth* by default, the game's own light without its bands. *Modern headlights*: two
  beams and red rear lights. *Original (17 steps)*: as in 1996.
- **Instruments** (Graphics): spread out on a wide screen by default. *Original (centred)* keeps them in the middle.
- **Automatic gears** (Gameplay): on by default, and used from the next stage. This was *Automatic Gears* on the game's own
  Control Options page.
- **Automatic 1st gear** (Gameplay): on by default.
- **Redefine keyboard** (Controls): the game's own page for choosing its keys. It opens from the main menu and from Game
  Options, not while driving.
- **Vibration** (Controls): *Medium* by default. There is none while you play with the keyboard.
- **Steady headlights** (Gameplay): on by default. Damaged headlights get dimmer, but do not flicker as in the original.

## Known limits

- The menus and films are the game's own pictures, 640 x 480 or less: black bars at the sides on a wide screen.
- In the car, the dashboard is a 4:3 picture and stays in the middle, with the world beside it.
- The instruments and the mirror move at the game's 50 steps a second.

If something looks wrong, see [Issues and Pull Requests](#issues-and-pull-requests).

## Issues and Pull Requests

**Found a bug? Please report it.** Real problems get looked at, and a good report is what gets them fixed. I need to be able to make it
happen here, so please include:

- what you did, step by step, from starting the game to the moment it went wrong,
- what happened, and what you expected instead,
- where in the game it was (which stage and where on it, which view, day or night, which weather), and whether it happens every time,
- your version of RACRallyEnhanced, your system (Windows version or Steam Deck, graphics card, screen resolution) and your controller,
- screenshots or a short video, if it is something you can see,
- the file `logs\runtime.log` from straight after it happened.

It also helps to know whether the original picture (Graphics, Renderer: *Original (software)*) has the same problem.

**Issues made without effort will just be closed.** "It doesn't work" on its own gives me nothing to go on.

**Issues are for bugs, not for feature requests** outside the scope of the original game or the spirit of this enhancement (see
[What this project is](#what-this-project-is-and-what-it-isnt)). Requests for things like new models, new content or new game modes will be closed.

**Want to do something new? Send a pull request**, and I can have a look. Fixes for real bugs are very welcome that way too. Please say
what it changes and how you tested it, and don't include any game files.

And feel free to fork: the code is GPL v3, so you can take it in your own direction.

## How it works

The game's original 32-bit DOS program is loaded unchanged and its code runs directly on your processor. What it expects
around it is written anew in Rust: DOS and its memory, the PC's timers, the graphics card, the sound driver, the CD drive
and the joystick. Nothing of the game itself is in this repository.

The main parts for RAC Rally:

- **Its own profile** (`crates/sr-runtime/src/profile/racrally.rs`): the game's clock, keyboard, joystick, CD check, menus
  and pause.
- **Its sound** (`racrally_sound.rs`): Miles' sample functions replaced by a native mixer, the CD's tracks played from the
  image.
- **The Modern Renderer for RAC Rally** (`racrally_scene.rs`, `racrally_hud.rs`): the stage, cars, weather and lights read
  from the game's memory and drawn on the GPU.
- **Its vibration** (`racrally_rumble.rs`): the engine, crashes, landings and road read from the player's car at every step.
- **The install done for the player** (`apps/racrally/src/rac_install.rs`).

## Building from source

With Rust (stable) and [cargo-xwin](https://github.com/rust-cross/cargo-xwin) (or Visual Studio 2022's C++ build tools on
Windows):

```
rustup target add i686-pc-windows-msvc
cargo build --release          # on Windows
cargo xwin build --release     # on Linux or a Mac
```

The program is `target/i686-pc-windows-msvc/release/RACRallyEnhanced.exe`. The CRT shader library (`crt-shaders.pak`) is
in the release zip: put it next to the program for the CRT tab.

## Legal

This project contains **no part of the original game**: no game data and no executables. It runs the copy you provide.

*Network Q RAC Rally Championship* is © 1996 Magnetic Fields / Europress. This project is not affiliated with or endorsed
by them, nor by the rally's organisers or sponsors.

The code is released under the **GNU General Public License v3.0** ([LICENSE](LICENSE)).

## Credits

- **Magnetic Fields**, for the original game.
- **Rick-Barber**, for [ScreamerRally-Recomp](https://github.com/Rick-Barber/ScreamerRally-Recomp), the runtime
  this project is a fork of, and **Cyberbonzo** for its Proton fixes.
- **mausimus**, for ShaderGlass, and the libretro shader authors (CRT emulation).
- Developed with [Claude Code](https://claude.com/claude-code).
