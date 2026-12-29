// No console window for players (the log is logs/runtime.log).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Screamer Rally for modern Windows.
//!
//! ```text
//! ScreamerRally.exe --disc "Screamer Rally.mds" [--data DIR] [--exe START0\STRT3FX.EXE] [--log debug|trace]
//! ```
//!
//! `--data` is the folder that holds the game's writable drive C: (configuration, replays);
//! it defaults to `data` next to the executable.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, OnceLock};

use sr_runtime::log::{self, Level};

mod crt_menu;
mod display;
mod firstrun;
mod keyscript;
mod language;
mod dosmem;
mod hio_patch;
mod launcher;
mod menu;
mod rac_install;
mod settings;
mod welcome;

use settings::{InputMode, Settings};

pub fn log_info(s: &str) {
    log::write(Level::Info, format_args!("{s}"));
}

/// The window mode used for `mode` this session: in the visibility editor exclusive
/// fullscreen is borderless instead (an exclusive window is minimised when the editor's
/// window takes the focus), and with a single monitor the game is windowed, so that the
/// editor's window fits beside it (the editor moves and sizes the game's window to the
/// left part of the screen); the setting itself is kept.
pub fn session_window_mode(mode: sr_render::window::WindowMode) -> sr_render::window::WindowMode {
    use sr_render::window::WindowMode;
    if !sr_runtime::visedit::tool_mode() || mode == WindowMode::Windowed {
        return mode;
    }
    let monitors = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_CMONITORS) };
    if monitors <= 1 { WindowMode::Windowed } else { WindowMode::Borderless }
}

/// The renderer used this session for the setting `native`: the visibility editor's edits are
/// drawn by the native renderer only, so the tool always uses it (the setting is kept).
pub fn session_native_renderer(native: bool) -> bool {
    native || sr_runtime::visedit::tool_mode()
}

/// The Screamer 2 build (built with SR_GAME=screamer2): it runs Screamer 2 from `S2\` and `disc\`
/// beside the program and never shows Rally's first-run window, logo or names.
pub const SCREAMER2: bool = match option_env!("SR_GAME") {
    Some(v) => matches!(v.as_bytes(), b"screamer2"),
    None => false,
};

/// The Hi-Octane build (built with SR_GAME=hioctane): it runs Hi-Octane from `HIOCTANE\` beside the program
/// (the CD's files, Bullfrog's revision put in place by `hio_patch`), with Screamer 2's display defaults and its own
/// names; never Rally's first-run window.
pub const HIOCTANE_BUILD: bool = match option_env!("SR_GAME") {
    Some(v) => matches!(v.as_bytes(), b"hioctane"),
    None => false,
};

/// The RAC Rally build (built with SR_GAME=racrally): Network Q RAC Rally Championship from `RALLYC\` beside the
/// program (the installed game) with its CD image in `disc\` or beside the program.
pub const RACRALLY_BUILD: bool = match option_env!("SR_GAME") {
    Some(v) => matches!(v.as_bytes(), b"racrally"),
    None => false,
};

/// What the RAC Rally build needs beside the program.
const RACRALLY_NEEDS: &str = "RAC Rally Recomp runs from your own copy of Network Q RAC Rally Championship. Next to RACRallyRecomp.exe, put your CD as a CD image (.cue and .bin). The game is installed from it the first time, and its music is played from it.\n\n\
    See the README for the details.";

/// What the Hi-Octane build needs beside the program.
const HIOCTANE_NEEDS: &str = "Hi-Octane Recomp runs from your own copy of the game. Next to HiOctaneRecomp.exe, put:\n\n\
    - your Hi-Octane CD as a CD image (.cue and .bin, or .iso), and\n\
    - Bullfrog's Revised Edition patch, hioctanepatch.zip (the program puts it in place the first time).\n\n\
    See the README for the details.";

/// What the Screamer 2 build needs beside the program.
const SCREAMER2_NEEDS: &str = "Screamer 2 runs from your own copy of the game. Put one of these next to Screamer2Recomp.exe (or unzip this program into it):\n\n\
    - GOG's Screamer 2 game folder, or\n\
    - your Screamer 2 CD image (.cue and .bin, .iso or .mds) and a Screamer Rally CD image (it has the 3dfx program).\n\n\
    See the README for the details.";

struct Args {
    disc: Option<PathBuf>,
    /// `--folder`: an installed game of the same engine run directly (Screamer 2), no first-run check;
    /// `--disc` is then its CD, drive D:.
    folder: Option<PathBuf>,
    data: PathBuf,
    exe: String,
    level: Level,
    seconds: Option<f64>,
    dump: Option<(PathBuf, u64)>,
    filter: Option<sr_render::Filter>,
    keys: Option<String>,
    pad: Option<String>,
    input: Option<InputMode>,
    fullscreen: bool,
    aspect: Option<sr_render::Aspect>,
    /// `--vis-editor`: the visibility editor (`docs/05-visibility-editor.md`).
    vis_editor: bool,
    /// Why Screamer 2 beside the program cannot run (the Screamer 2 build's message).
    s2_problem: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let mut a = Args { disc: None, folder: None, data: exe_dir.join("data"), exe: "START0\\STRT3FX.EXE".into(), level: Level::Info, seconds: None, dump: None, filter: None, keys: None, pad: None, input: None, fullscreen: false, aspect: None, vis_editor: false, s2_problem: None };
    while let Some(k) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{k} needs a value"));
        match k.as_str() {
            "--disc" => a.disc = Some(val()?.into()),
            "--folder" => a.folder = Some(val()?.into()),
            "--data" => a.data = val()?.into(),
            "--exe" => a.exe = val()?,
            "--dump-frames" => {
                let v = val()?;
                let (dir, every) = v.split_once(',').map(|(d, n)| (d.to_string(), n.parse().unwrap_or(60))).unwrap_or((v, 60));
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                a.dump = Some((dir.into(), every));
            }
            "--filter" => {
                a.filter = Some(match val()?.as_str() {
                    "nearest" => sr_render::Filter::Nearest,
                    "bilinear" => sr_render::Filter::Bilinear,
                    "game" => sr_render::Filter::Game,
                    f => return Err(format!("unknown filter {f}")),
                })
            }
            "--keys" => a.keys = Some(val()?),
            "--pad" => a.pad = Some(val()?),
            "--fullscreen" => a.fullscreen = true,
            "--vis-editor" => a.vis_editor = true,
            "--aspect" => {
                let v = val()?;
                a.aspect = Some(sr_render::Aspect::parse(&v).ok_or_else(|| format!("unknown aspect {v} (auto, 16:9, 21:9, 32:9 or 4:3)"))?)
            }
            "--input" => {
                a.input = Some(match val()?.as_str() {
                    "auto" => InputMode::Auto,
                    "keyboard" => InputMode::Keyboard,
                    "controller" => InputMode::Controller,
                    m => return Err(format!("unknown input mode {m}")),
                })
            }
            "--seconds" => a.seconds = Some(val()?.parse().map_err(|_| "--seconds needs a number")?),
            "--log" => {
                a.level = match val()?.as_str() {
                    "error" => Level::Error,
                    "warn" => Level::Warn,
                    "info" => Level::Info,
                    "debug" => Level::Debug,
                    "trace" => Level::Trace,
                    l => return Err(format!("unknown log level {l}")),
                }
            }
            _ => return Err(format!("unknown argument {k}")),
        }
    }
    // no game named, Hi-Octane beside the program (`HIOCTANE\`, as in the package): that (a Windows double-click;
    // the Deck's launch script names it)
    if a.folder.is_none() && a.disc.is_none() && is_hioctane(&exe_dir.join("HIOCTANE")) {
        a.exe = hioctane_exe(&exe_dir.join("HIOCTANE")).unwrap_or("HIOCTANE.EXE").into();
        a.folder = Some(exe_dir.join("HIOCTANE"));
    }
    Ok(a)
}

/// RAC Rally: the game in `RALLYC\` beside the program when none is named, and its CD image (`disc\`, beside the
/// program or in the game's folder) when that is not named (the game checks for its CD drive and plays its music
/// from it). Not installed yet, or not all of it: installed from the CD image (`rac_install`).
fn racrally_beside(exe_dir: &Path, a: &mut Args) -> Result<(), String> {
    let beside = exe_dir.join("RALLYC");
    let own = a.folder.is_none() && a.disc.is_none();
    if a.disc.is_none() && (own || a.folder.as_ref().is_some_and(|g| is_racrally(g))) {
        let mut dirs = vec![exe_dir.join("disc"), exe_dir.to_path_buf(), beside.clone()];
        dirs.extend(a.folder.clone());
        a.disc = rac_install::find_cd(&dirs)?;
    }
    if own {
        // (a minimum installation leaves its films on the CD)
        let whole = is_racrally(&beside) && ["FMV/INTRO", "SNDS", "GFX", "GRAPHICS"].iter().all(|p| beside.join("FILES").join(p).exists());
        if let Some(image) = a.disc.as_ref().filter(|_| !whole) {
            rac_install::install(image, &beside)?;
        }
        if is_racrally(&beside) {
            a.folder = Some(beside);
        }
    }
    if a.folder.as_ref().is_some_and(|g| is_racrally(g)) {
        a.exe = "RAL.EXE".into();
        if a.disc.is_none() {
            return Err(format!("The game is there, but not its CD image: it looks for its CD.\n\n{RACRALLY_NEEDS}"));
        }
    }
    Ok(())
}

/// Screamer 2 next to the program, run when no game is named on the command line. Either an
/// installed game (GOG's game folder, or one installed from the CD): in `S2\`, in the program's
/// own folder (the program unzipped into GOG's folder) or in any folder beside it, with its CD
/// image in `disc\`, beside the program or in the game's folder (GOG: `GAME.DAT`, a cue sheet).
/// Or only the CD image: the game then runs from the CD as it would after a full installation.
/// The 3dfx program `S2_3DFX.EXE` comes with GOG's release; otherwise it is taken from a file
/// `S2_3DFX.EXE` beside the program or from a Screamer Rally CD image (Virgin's "Screamer 2
/// Patch for 3D Cards" is on that CD in `\S2\`), checked by its SHA-256. A problem found is kept
/// for the Screamer 2 build's message.
fn screamer2_beside(exe_dir: &Path, a: &mut Args) {
    const EXE: &str = "S2_3DFX.EXE";
    let installed = |d: &Path| d.join("DATA").join("MAP1.DAT").is_file() && d.join("ANIMS").is_dir();
    let mut dirs = vec![exe_dir.join("S2"), exe_dir.to_path_buf()];
    let mut beside: Vec<PathBuf> = std::fs::read_dir(exe_dir).map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    beside.sort();
    dirs.extend(beside);
    let folder = dirs.into_iter().find(|d| installed(d));
    match &folder {
        Some(f) => log::write(Level::Info, format_args!("Screamer 2 installed in {}", f.display())),
        None => log::write(Level::Info, format_args!("no installed Screamer 2 beside the program: looking for its CD image")),
    }
    let images = |dir: &Path, exts: &[&str]| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default();
        v.retain(|p| p.is_file() && p.extension().is_some_and(|x| exts.iter().any(|k| x.eq_ignore_ascii_case(k))));
        v.sort_by_key(|p| (!p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("SCREAM2.cue")), p.clone()));
        v
    };
    let kinds = ["cue", "iso", "mds", "ins"];
    let mut candidates = images(&exe_dir.join("disc"), &kinds);
    candidates.extend(images(exe_dir, &kinds));
    candidates.extend(images(exe_dir, &["dat"]));
    if let Some(f) = folder.as_ref().filter(|f| f.as_path() != exe_dir) {
        candidates.extend(images(f, &["cue", "iso", "mds", "ins", "dat"]));
    }
    // each image: a Screamer Rally CD (START0\STRT3FX.EXE) or the Screamer 2 CD (DATA\LOCAL.DAT)
    let (mut s2_disc, mut rally_discs) = (None, Vec::new());
    for path in candidates {
        let Ok(disc) = sr_disc::Disc::open(&path) else { continue };
        let Ok(fs) = disc.filesystem() else { continue };
        let has = |p: &str| fs.lookup(p).ok().flatten().is_some();
        if has("START0\\STRT3FX.EXE") {
            log::write(Level::Info, format_args!("Screamer Rally CD image: {}", path.display()));
            rally_discs.push(path);
        } else if s2_disc.is_none() && has("DATA\\LOCAL.DAT") && has("ANIMS\\SCENE011.DAT") {
            log::write(Level::Info, format_args!("Screamer 2 CD image: {}", path.display()));
            s2_disc = Some(path);
        }
    }
    // where the 3dfx program goes: the installed game's folder, or C:\SR of the program's own
    // installation when the game runs from its CD
    let exe_path = match &folder {
        Some(f) => f.join(EXE),
        None if s2_disc.is_some() => a.data.join("C").join("SR").join(EXE),
        None => return,
    };
    if !exe_path.is_file() {
        let loose = exe_dir.join(EXE);
        let mut sources: Vec<(String, Result<Vec<u8>, String>)> = Vec::new();
        if loose.is_file() {
            sources.push((loose.display().to_string(), std::fs::read(&loose).map_err(|e| e.to_string()).and_then(|b| screamer2_known(&b).map(|_| b))));
        }
        for path in &rally_discs {
            sources.push((format!("the Screamer Rally CD {}", path.display()), screamer2_patch_from(path)));
        }
        for (from, got) in sources {
            match got {
                Ok(bytes) => {
                    let written = exe_path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&exe_path, bytes));
                    match written {
                        Ok(()) => {
                            log::write(Level::Info, format_args!("{EXE} taken from {from}"));
                            break;
                        }
                        Err(e) => log::write(Level::Error, format_args!("cannot write {}: {e}", exe_path.display())),
                    }
                }
                Err(e) => log::write(Level::Warn, format_args!("{from}: {e}")),
            }
        }
    }
    if !exe_path.is_file() {
        a.s2_problem = Some(format!("The 3dfx program {EXE} is missing: GOG's release has it, and so does the Screamer Rally CD. Put a Screamer Rally CD image (or the file {EXE}) next to Screamer2Recomp.exe."));
        return;
    }
    if s2_disc.is_none() {
        a.s2_problem = Some("No Screamer 2 CD image found (GOG's game folder has one: GAME.DAT with GAME.GOG).".into());
        return;
    }
    a.disc = s2_disc;
    a.folder = folder;
    a.exe = EXE.into();
}

/// The 3dfx program is the version the program knows.
fn screamer2_known(bytes: &[u8]) -> Result<(), String> {
    let hash = sr_disc::sha256::hex(&sr_disc::sha256::sha256(bytes));
    sr_runtime::profile::find(&hash).map(|_| ()).ok_or_else(|| format!("S2_3DFX.EXE is a version this program does not know (sha256 {hash})"))
}

/// `S2\S2_3DFX.EXE` from a Screamer Rally CD image, if it is the version the program knows.
fn screamer2_patch_from(path: &Path) -> Result<Vec<u8>, String> {
    let disc = sr_disc::Disc::open(path).map_err(|e| e.to_string())?;
    let fs = disc.filesystem().map_err(|e| e.to_string())?;
    let entry = fs.lookup("S2\\S2_3DFX.EXE").map_err(|e| e.to_string())?.ok_or("no S2\\S2_3DFX.EXE on this CD")?;
    let bytes = fs.read_file(&entry).map_err(|e| e.to_string())?;
    screamer2_known(&bytes)?;
    Ok(bytes)
}

/// The window's title: Screamer 2 when its program is run, else Rally.
fn game_title(exe: &str) -> &'static str {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    if name.eq_ignore_ascii_case("HIOCTANE.EXE") { return "Hi-Octane"; }
    if name.eq_ignore_ascii_case("RAL.EXE") { return "Network Q RAC Rally Championship"; }
    if name.len() >= 5 && name[..5].eq_ignore_ascii_case("START") { return "Screamer"; }
    if SCREAMER2 || (name.len() >= 2 && name[..2].eq_ignore_ascii_case("S2")) { "Screamer 2" } else { "Screamer Rally" }
}

/// Create the files the original installer and SETUP program would have written.
/// Returns the keyboard driving keys (merged into the joystick in controller mode).
fn prepare_install(c_root: &Path, game: &Path, controller: bool) -> Result<sr_input::KeyboardKeys, String> {
    let sr = c_root.join("SR");
    let cfg_dir = sr.join("CONFIG");
    std::fs::create_dir_all(&cfg_dir).map_err(|e| e.to_string())?;
    if is_hioctane(game) {
        return prepare_hioctane(c_root);
    }
    if is_racrally(game) {
        return prepare_racrally(&sr, game, controller);
    }
    if is_screamer1(game) {
        return prepare_screamer1(&sr, game, controller);
    }
    let screamer_cfg = sr.join("SCREAMER.CFG");
    if !screamer_cfg.exists() {
        // install path, CD path, data path, install type — as written by INSTL.EXE for a
        // full installation (the data path equals the install path).
        std::fs::write(&screamer_cfg, b"C:\\SR\nD:\\\nC:\\SR\nn\n").map_err(|e| e.to_string())?;
        log::write(Level::Info, format_args!("created {}", screamer_cfg.display()));
    }
    let controls = cfg_dir.join("CONTROLS.CFG");
    // the default controls: on the CD, or in the installed game's folder
    let defaults = if game.is_dir() {
        std::fs::read(game.join("CONFIG").join("DEFCTRL.CFG")).map_err(|e| format!("CONFIG\\DEFCTRL.CFG: {e}"))?
    } else {
        let d = sr_disc::Disc::open(game).map_err(|e| e.to_string())?;
        let fs = d.filesystem().map_err(|e| e.to_string())?;
        match fs.lookup("CONFIG\\DEFCTRL.CFG") {
            Ok(Some(e)) => fs.read_file(&e).map_err(|e| e.to_string())?,
            _ => return Err("CONFIG\\DEFCTRL.CFG not found on the disc".into()),
        }
    };
    let keys = configure_controls(&controls, &defaults, controller)?;
    // 160-byte record written by DRV\ST.EXE (fields partly known, docs/re/strt3fx.md).
    // +08: digital sound device (HMI ID; E016h = Sound Blaster 16), +10/+14/+18: its port,
    // IRQ and DMA. The device only selects the code path: sound goes to the native mixer.
    let setup = cfg_dir.join("SETUP.CFG");
    let mut s = match std::fs::read(&setup) {
        Ok(b) if b.len() == 160 => b,
        _ => vec![0u8; 160],
    };
    for (off, v) in [(0x08usize, 0xe016u32), (0x10, 0x220), (0x14, 5), (0x18, 1)] {
        s[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    std::fs::write(&setup, &s).map_err(|e| e.to_string())?;
    Ok(keys)
}

/// Network Q RAC Rally Championship installed in `game` (`RAL.EXE` with `FILES\COURSES\`).
fn is_racrally(game: &Path) -> bool {
    game.join("RAL.EXE").is_file() && game.join("FILES").join("COURSES").is_dir()
}

/// RAC Rally's settings file `VAR\RALLYC.CFG` ("R3CI", 16384 bytes; the game writes it on its way out), in `C:\SR`
/// over the game's: byte 54h the controls (0 keyboard, 1 joystick) and 60h the joystick's calibration, for the
/// virtual joystick's counts. The rest is the player's.
fn prepare_racrally(sr: &Path, game: &Path, controller: bool) -> Result<sr_input::KeyboardKeys, String> {
    let own = sr.join("VAR").join("RALLYC.CFG");
    let read = std::fs::read(&own).or_else(|_| std::fs::read(game.join("VAR").join("RALLYC.CFG")));
    let calibration = sr_runtime::profile::racrally::calibration();
    std::fs::create_dir_all(sr.join("VAR")).map_err(|e| e.to_string())?;
    // INSTALL.EXE's note (the game stops without it): a full installation (3), the CD in drive D:, English (0).
    // Always ours, over the game's: another PC's may name another drive.
    let zog = sr.join("VAR").join("RALLYC.ZOG");
    std::fs::write(&zog, b"R3B5\x03d\x00").map_err(|e| format!("cannot write {}: {e}", zog.display()))?;
    let mut keys = racrally_file_keys(&[]);
    match read {
        Ok(mut cfg) if cfg.starts_with(b"R3CI") && cfg.len() > 0x60 + calibration.len() => {
            cfg[0x54] = controller as u8;
            cfg[0x60..0x60 + calibration.len()].copy_from_slice(&calibration);
            std::fs::write(&own, &cfg).map_err(|e| format!("cannot write {}: {e}", own.display()))?;
            keys = racrally_file_keys(&cfg);
            log::write(Level::Info, format_args!("{}: {}", own.display(), if controller { "joystick (controller)" } else { "keyboard" }));
        }
        // the first start: made from the game's own defaults, as it looks for the file
        _ => {
            log::write(Level::Info, format_args!("no VAR\\RALLYC.CFG yet: from the game's defaults, {}", if controller { "joystick (controller)" } else { "keyboard" }));
            sr_runtime::profile::racrally::make_settings(own, controller);
        }
    }
    RAC_CAMERA_KEY.store(keys.1, std::sync::atomic::Ordering::Relaxed);
    Ok(keys.0)
}

/// The key the controller's Y sends: the game's camera key, as its settings file has it.
static RAC_CAMERA_KEY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(sr_runtime::profile::racrally::KEYS[6]);

/// The keys of RAC Rally's settings file (58h, in the order of `racrally::KEYS`) that the controller's mapping needs:
/// the gears, which count as the joystick's buttons while a controller is used (the game reads only one of the two),
/// and the camera. A key with a code of the game's own (66h and up: the arrows and the like) or none: the usual one.
fn racrally_file_keys(cfg: &[u8]) -> (sr_input::KeyboardKeys, u8) {
    let usual = sr_runtime::profile::racrally::KEYS;
    let key = |i: usize| cfg.get(0x58 + i).copied().filter(|k| (1..0x59).contains(k)).unwrap_or(usual[i]);
    (sr_input::KeyboardKeys { gear_up: key(4), gear_down: key(5), ..Default::default() }, key(6))
}

/// RAC Rally's controller, as its DOSBox package's map (`games/dos/Network Q RAC Rally Championship`): the analog
/// joystick steers on the left stick, the triggers are its Y axis (right = accelerate, left = brake), RB / LB its
/// buttons 1 / 2 (gear up / down).
pub(crate) fn racrally_pad(player: &sr_input::PadSettings) -> sr_input::PadSettings {
    use sr_input::{Source, Stick};
    sr_input::PadSettings {
        compensate_game_dead_zone: false,
        steer: vec![Source::Axis(Stick::LX)],
        accelerate: vec![Source::RightTrigger],
        brake: vec![Source::LeftTrigger],
        gear_up: vec![Source::Button(0x0200)],
        gear_down: vec![Source::Button(0x0100)],
        button3: Vec::new(),
        camera: Vec::new(),
        mirror: Vec::new(),
        autopilot: Vec::new(),
        ..player.clone()
    }
}

/// RAC Rally's Menu (Start) button, a code of its own (no key has it): the pause menu while driving, else Esc
/// (`key_event`).
const RAC_START_KEY: u8 = 0x7a;

/// RAC Rally's keys on the controller: A = Enter, B = Esc (back) in the menus and nothing while driving (`HIO_B_KEY`),
/// X = Y (the answer to "Retire (y/n)" from the keyboard's Esc), Y = the camera key (C), Menu = `RAC_START_KEY`, View = F12 (the settings), LB / RB = Page Up / Down
/// (the settings' tabs; the game does not get them, `key_event`), the D-pad = arrows.
fn racrally_keys() -> Vec<(sr_input::Source, u8, bool)> {
    use sr_input::Source;
    vec![
        (Source::Button(0x1000), 0x1c, false),
        (Source::Button(0x2000), HIO_B_KEY, false),
        (Source::Button(0x4000), 0x15, false),
        (Source::Button(0x8000), RAC_CAMERA_KEY.load(std::sync::atomic::Ordering::Relaxed), false),
        (Source::Button(0x0010), RAC_START_KEY, false),
        (Source::Button(0x0020), 0x58, false),
        (Source::Button(0x0100), 0x49, true),
        (Source::Button(0x0200), 0x51, true),
        (Source::Button(0x0001), 0x48, true),
        (Source::Button(0x0002), 0x50, true),
        (Source::Button(0x0004), 0x4b, true),
        (Source::Button(0x0008), 0x4d, true),
    ]
}

/// The controller for the game in `game`: its own buttons over the player's dead zones and curves, or the player's.
fn pad_for(game: &Path, player: &sr_input::PadSettings) -> sr_input::PadSettings {
    if is_hioctane(game) {
        hioctane_pad(player)
    } else if is_racrally(game) {
        racrally_pad(player)
    } else {
        player.clone()
    }
}

/// When the driving keys (and the D-pad, which sends them) count as the joystick too: in RAC Rally only in a stage.
fn keyboard_when(game: &Path) -> Option<fn() -> bool> {
    is_racrally(game).then_some(sr_runtime::profile::racrally::in_stage as fn() -> bool)
}

/// The game's own keys on the controller (None: the menu buttons of the settings).
fn game_keys_for(game: &Path) -> Option<Vec<(sr_input::Source, u8, bool)>> {
    if is_hioctane(game) {
        Some(hioctane_keys())
    } else {
        is_racrally(game).then(racrally_keys)
    }
}

/// Hi-Octane (Bullfrog, 1995) in `game`: the CD's folders with the Revised Edition's files over them
/// (`MAPS\`, `DATA\TMAPS.DAT`, the program: `hioctane_exe`).
fn is_hioctane(game: &Path) -> bool {
    game.join("MAPS").is_dir() && game.join("DATA").join("TMAPS.DAT").is_file() && hioctane_exe(game).is_some()
}

/// Hi-Octane's program in `game`, relative to it: `HIOCTANE.EXE` (the Deck package), else `EXEC\HIOCTANE.EXE`
/// (where the CD and the Revised Edition's INSTALL.EXE put it). The game runs from `game` either way.
fn hioctane_exe(game: &Path) -> Option<&'static str> {
    ["HIOCTANE.EXE", "EXEC\\HIOCTANE.EXE"].into_iter().find(|e| game.join(e.replace('\\', "/")).is_file() || game.join(e).is_file())
}

/// Hi-Octane's sound settings, which its SETSOUND program would write to `C:\HIOCTANE.CD\SOUND`: Miles' `DIG.INI`
/// and `MDI.INI` with the driver `None` (no sound yet: the Miles drivers are real-mode code). Without them the game
/// probes the drivers itself. Every line ends in CRLF: Miles' reader trims line ends but skips a last line that
/// has none (it stops at end of file).
/// Hi-Octane's controller, as the DOSBox Pure map (`games/dos/Hi Octane/tools_padmap.py`): the game's analog
/// joystick (port 201h) steers on the left stick, the triggers are its Y axis (right = accelerate, left =
/// decelerate), X / B / A its buttons 1 / 2 / 3 (minigun, missile, booster: tested 21 Dec 2026), Y the next view. The
/// dead zones and curves stay the player's; the game's own thresholds apply (no Rally dead-zone lift).
pub(crate) fn hioctane_pad(player: &sr_input::PadSettings) -> sr_input::PadSettings {
    use sr_input::{Source, Stick};
    sr_input::PadSettings {
        compensate_game_dead_zone: false,
        steer: vec![Source::Axis(Stick::LX)],
        accelerate: vec![Source::RightTrigger],
        brake: vec![Source::LeftTrigger],
        gear_up: vec![Source::Button(0x4000)],
        gear_down: vec![Source::Button(0x2000)],
        button3: vec![Source::Button(0x1000)],
        camera: vec![Source::Button(0x8000)],
        mirror: Vec::new(),
        autopilot: Vec::new(),
        ..player.clone()
    }
}

/// Hi-Octane's keys on the controller (the rest of the DOSBox map): the weapons' keys too (Z / X / C, so they
/// work whichever input the game listens to), A = Enter too (the menus' confirm: in the menus the game does not see
/// the joystick buttons, `hioctane::gameport_timing`; the races do not use Enter), B = Esc in the menus (back),
/// Menu = Esc (tested 21 Dec 2026),
/// the left stick's click = P (pause), the right stick = the views (up 1 cockpit, right 2 near, down 3 medium, left 4
/// far), View = F12 (the settings, as in Screamer), the right stick's click = Esc too, the D-pad = the arrows (menus), LB / RB = Page Up / Down (the settings' tabs). (For now, until the
/// controls are remapped.)
/// The controller's B in Hi-Octane, a code of its own (no key has it): X (missile) in a race, Esc in the menus
/// (`key_event`).
const HIO_B_KEY: u8 = 0x7b;

fn hioctane_keys() -> Vec<(sr_input::Source, u8, bool)> {
    use sr_input::{Source, Stick};
    vec![
        (Source::Button(0x4000), 0x2c, false), // X: Z, minigun
        (Source::Button(0x2000), HIO_B_KEY, false), // B: X, missile (in the menus Esc, back)
        (Source::Button(0x1000), 0x2e, false), // A: C, booster
        (Source::Button(0x1000), 0x1c, false), // A: Enter, the menus' confirm
        (Source::Button(0x0040), 0x19, false), // left stick click: P, pause (Y: the next view, `hioctane_pad`)
        (Source::HalfAxis(Stick::RY, true), 0x02, false),  // right stick up: 1, cockpit
        (Source::HalfAxis(Stick::RX, true), 0x03, false),  // right: 2, chase near
        (Source::HalfAxis(Stick::RY, false), 0x04, false), // down: 3, chase medium
        (Source::HalfAxis(Stick::RX, false), 0x05, false), // left: 4, chase far
        (Source::Button(0x0010), 0x01, false), // Menu: Esc
        (Source::Button(0x0020), 0x58, false), // View: F12, the settings (as Screamer's)
        (Source::Button(0x0080), 0x01, false), // right stick click: Esc
        (Source::Button(0x0100), 0x49, true),  // LB: Page Up, the settings' tabs
        (Source::Button(0x0200), 0x51, true),  // RB: Page Down
        (Source::Button(0x0001), 0x48, true),  // D-pad: arrows
        (Source::Button(0x0002), 0x50, true),
        (Source::Button(0x0004), 0x4b, true),
        (Source::Button(0x0008), 0x4d, true),
    ]
}

fn prepare_hioctane(c_root: &Path) -> Result<sr_input::KeyboardKeys, String> {
    let sound = c_root.join("HIOCTANE.CD").join("SOUND");
    std::fs::create_dir_all(&sound).map_err(|e| e.to_string())?;
    // The runtime replaces Miles' functions (`sr_runtime::miles`): no INIs, so the game tries its driver files as on
    // DOS with no setup run (the DOSBox package). `SR_MILES=0`: silent, the drivers `None`.
    let silent = std::env::var("SR_MILES").as_deref() == Ok("0");
    for name in ["DIG.INI", "MDI.INI"] {
        if silent {
            std::fs::write(sound.join(name), b"DEVICE None\r\nDRIVER None\r\n").map_err(|e| format!("{name}: {e}"))?;
        } else if sound.join(name).exists() {
            std::fs::remove_file(sound.join(name)).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    Ok(sr_input::KeyboardKeys::default())
}

/// Screamer (1995) installed in `game`: its `SCREAMER.CFG` and a 1328-byte `CONFIG\DEFCTRL.CFG` (Rally's
/// and Screamer 2's are 1496 bytes).
fn is_screamer1(game: &Path) -> bool {
    game.join("SCREAMER.CFG").is_file()
        && std::fs::metadata(game.join("CONFIG").join("DEFCTRL.CFG")).is_ok_and(|m| m.len() == 1328)
}

/// Screamer's install files, in `C:\SR` over its folder: `SCREAMER.CFG` (install path, CD path, data path,
/// install type, separated by tabs as its installer wrote them) and `CONFIG\SETUP.CFG` (144 bytes from its
/// SETUP program: +00 the digital sound device, HMI ID, E016h = Sound Blaster 16) with no digital device yet,
/// as the runtime does not replace this older HMI library's sound functions. `CONFIG\CONTROLS.CFG`: player 1
/// on the keyboard defaults, or on the analog joystick as for Rally (`configure_controls`).
fn prepare_screamer1(sr: &Path, game: &Path, controller: bool) -> Result<sr_input::KeyboardKeys, String> {
    use sr_runtime::joystick::controls_cfg::{screamer1, *};
    let defaults = std::fs::read(game.join("CONFIG").join("DEFCTRL.CFG")).map_err(|e| format!("CONFIG\\DEFCTRL.CFG: {e}"))?;
    if defaults.len() != screamer1::SIZE {
        return Err(format!("CONFIG\\DEFCTRL.CFG has an unexpected size ({} bytes)", defaults.len()));
    }
    let controls = sr.join("CONFIG").join("CONTROLS.CFG");
    let mut cfg = match std::fs::read(&controls) {
        Ok(c) if c.len() == screamer1::SIZE => c,
        _ => defaults.clone(),
    };
    let key = |action: usize| {
        let e = &defaults[PLAYER1 + action * 0x1c..];
        let field = |i: usize| i32::from_le_bytes(e[i * 4..i * 4 + 4].try_into().unwrap());
        if field(0) == 1 && field(2) == 1 { field(6) as u8 } else { 0 }
    };
    let keys = sr_input::KeyboardKeys {
        accelerate: key(ACCELERATE),
        brake: key(BRAKE),
        left: key(STEER_LEFT),
        right: key(STEER_RIGHT),
        gear_up: key(GEAR_UP),
        gear_down: key(GEAR_DOWN),
    };
    if controller {
        // virtual joystick: axis 0 steering, 1 accelerate, 3 brake; buttons 1 / 2 gears
        set_binding(&mut cfg, PLAYER1, ACCELERATE, Binding::Axis { axis: 1, dir: 1 });
        set_binding(&mut cfg, PLAYER1, BRAKE, Binding::Axis { axis: 3, dir: 1 });
        set_binding(&mut cfg, PLAYER1, STEER_LEFT, Binding::Axis { axis: 0, dir: -1 });
        set_binding(&mut cfg, PLAYER1, STEER_RIGHT, Binding::Axis { axis: 0, dir: 1 });
        set_binding(&mut cfg, PLAYER1, GEAR_UP, Binding::Button(1));
        set_binding(&mut cfg, PLAYER1, GEAR_DOWN, Binding::Button(2));
        calibrate_device0_at(&mut cfg, screamer1::CALIBRATION, screamer1::PORTS);
    } else {
        cfg[..screamer1::CALIBRATION].copy_from_slice(&defaults[..screamer1::CALIBRATION]);
    }
    std::fs::write(&controls, &cfg).map_err(|e| format!("cannot write {}: {e}", controls.display()))?;
    log::write(
        Level::Info,
        format_args!("{}: player 1 uses the {}", controls.display(), if controller { "analog joystick (controller)" } else { "keyboard" }),
    );
    let screamer_cfg = sr.join("SCREAMER.CFG");
    if !screamer_cfg.exists() {
        std::fs::write(&screamer_cfg, b"C:\\SR\tD:\tC:\\SR\tc").map_err(|e| e.to_string())?;
        log::write(Level::Info, format_args!("created {}", screamer_cfg.display()));
    }
    let setup = sr.join("CONFIG").join("SETUP.CFG");
    let mut s = match std::fs::read(&setup).or_else(|_| std::fs::read(game.join("CONFIG").join("SETUP.CFG"))) {
        Ok(b) if b.len() == 144 => b,
        _ => return Err("CONFIG\\SETUP.CFG: not Screamer's (144 bytes)".into()),
    };
    // the digital device: a Sound Blaster 16 (E016h, the CD installer's choice) for the native mixer (the runtime
    // replaces the HMI digital library); earlier builds wrote 0 here (no sound effects)
    if u32::from_le_bytes(s[0..4].try_into().unwrap()) == 0 {
        s[0..4].copy_from_slice(&0xe016u32.to_le_bytes());
    }
    std::fs::write(&setup, &s).map_err(|e| e.to_string())?;
    log::write(Level::Info, format_args!("Screamer (1995): {} written, digital device {:#x}", setup.display(), u32::from_le_bytes(s[0..4].try_into().unwrap())));
    Ok(keys)
}

/// Player 1's controls in `CONFIG\CONTROLS.CFG`, as `DRV\ST.EXE` would write them: the
/// keyboard defaults, or the analog joystick (the virtual gameport joystick) with its
/// calibration. Player 2 (split screen) is left as it is.
fn configure_controls(path: &Path, defaults: &[u8], controller: bool) -> Result<sr_input::KeyboardKeys, String> {
    use sr_runtime::joystick::controls_cfg::*;
    if defaults.len() != SIZE {
        return Err(format!("DEFCTRL.CFG has an unexpected size ({} bytes)", defaults.len()));
    }
    let mut cfg = match std::fs::read(path) {
        Ok(c) if c.len() == SIZE => c,
        _ => defaults.to_vec(),
    };
    // keyboard keys of the default player-1 bindings
    let key = |action: usize| {
        let e = &defaults[PLAYER1 + action * 0x1c..];
        let field = |i: usize| i32::from_le_bytes(e[i * 4..i * 4 + 4].try_into().unwrap());
        if field(0) == 1 && field(2) == 1 { field(6) as u8 } else { 0 }
    };
    let keys = sr_input::KeyboardKeys {
        accelerate: key(ACCELERATE),
        brake: key(BRAKE),
        left: key(STEER_LEFT),
        right: key(STEER_RIGHT),
        gear_up: key(GEAR_UP),
        gear_down: key(GEAR_DOWN),
    };
    if controller {
        // virtual joystick: axis 0 steering, 1 accelerate, 3 brake; buttons 1 / 2 gears
        set_binding(&mut cfg, PLAYER1, ACCELERATE, Binding::Axis { axis: 1, dir: 1 });
        set_binding(&mut cfg, PLAYER1, BRAKE, Binding::Axis { axis: 3, dir: 1 });
        set_binding(&mut cfg, PLAYER1, STEER_LEFT, Binding::Axis { axis: 0, dir: -1 });
        set_binding(&mut cfg, PLAYER1, STEER_RIGHT, Binding::Axis { axis: 0, dir: 1 });
        set_binding(&mut cfg, PLAYER1, GEAR_UP, Binding::Button(1));
        set_binding(&mut cfg, PLAYER1, GEAR_DOWN, Binding::Button(2));
        calibrate_device0(&mut cfg);
    } else {
        cfg[PLAYER1..PLAYER2].copy_from_slice(&defaults[PLAYER1..PLAYER2]);
    }
    std::fs::write(path, &cfg).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    log::write(
        Level::Info,
        format_args!("{}: player 1 uses the {}", path.display(), if controller { "analog joystick (controller)" } else { "keyboard" }),
    );
    Ok(keys)
}

/// The system allocator, noting a failed request (size, alignment, backtrace) in `alloc_fail.txt` before
/// Rust's out-of-memory abort, which in the Windows build prints nowhere.
struct NotingAlloc;

unsafe impl std::alloc::GlobalAlloc for NotingAlloc {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        let p = unsafe { std::alloc::System.alloc(l) };
        if p.is_null() {
            note_alloc_failure(l.size(), l.align());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: std::alloc::Layout) -> *mut u8 {
        let p = unsafe { std::alloc::System.alloc_zeroed(l) };
        if p.is_null() {
            note_alloc_failure(l.size(), l.align());
        }
        p
    }
    unsafe fn realloc(&self, ptr: *mut u8, l: std::alloc::Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { std::alloc::System.realloc(ptr, l, new_size) };
        if p.is_null() {
            note_alloc_failure(new_size, l.align());
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, l: std::alloc::Layout) {
        unsafe { std::alloc::System.dealloc(ptr, l) }
    }
}

#[global_allocator]
static ALLOC: NotingAlloc = NotingAlloc;

fn note_alloc_failure(size: usize, align: usize) {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let bt = std::backtrace::Backtrace::force_capture();
    let _ = std::fs::write("alloc_fail.txt", format!("allocation of {size} bytes (align {align}) failed\n{bt}\n"));
    BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
}

fn main() -> ExitCode {
    // The games' timing (the frame timer, the menus' waits, 60 fps) is built on the cooperative timer: without it
    // Screamer crawled under Wine (62 frames in 40 s) and crashed to the desktop on Windows. On always, not only by
    // the Deck's launch options (still overridable for tests). Set before any thread starts, and inherited by the
    // launcher's child process.
    if std::env::var_os("SR_COOPERATIVE_TIMER").is_none() {
        unsafe { std::env::set_var("SR_COOPERATIVE_TIMER", "1") };
    }
    if let Some(code) = launcher::run_as_launcher() {
        return code;
    }
    let mut args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            firstrun::message(&e, true);
            return ExitCode::from(2);
        }
    };
    let logs = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("logs"))).unwrap_or_else(|| "logs".into());
    log::init(&logs.join("runtime.log"), args.level);
    // VGA memory and DOS memory at their true addresses, in the program's image (dosmem.rs)
    dosmem::open();
    dosmem::trap_low();
    dosmem::report_low();
    // Hi-Octane build: the game in HIOCTANE\ beside the program, unpacked there from a CD image if that is what the
    // player has
    if HIOCTANE_BUILD && args.folder.is_none() && args.disc.is_none() {
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
        let game = exe_dir.join("HIOCTANE");
        if !is_hioctane(&game) {
            if let Err(e) = hio_patch::unpack_cd(&exe_dir) {
                log::write(Level::Error, format_args!("Hi-Octane: the CD image could not be unpacked: {e}"));
                log::flush();
                firstrun::message(&format!("Hi-Octane's CD image could not be unpacked:\n\n{e}"), true);
                return ExitCode::FAILURE;
            }
        }
        if let Some(exe) = hioctane_exe(&game).filter(|_| is_hioctane(&game)) {
            args.exe = exe.into();
            args.folder = Some(game);
        }
    }
    // RAC Rally build: the game beside the program, installed there from the CD image the first time
    if RACRALLY_BUILD || args.folder.as_ref().is_some_and(|f| is_racrally(f)) {
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
        if let Err(e) = racrally_beside(&exe_dir, &mut args) {
            log::write(Level::Error, format_args!("RAC Rally: {e}"));
            log::flush();
            firstrun::message(&format!("RAC Rally cannot start.\n\n{e}"), true);
            return ExitCode::FAILURE;
        }
    }
    // Hi-Octane: Bullfrog's revision put in place from the player's patch, if the game is not revised yet
    if let Some(folder) = args.folder.clone().filter(|f| is_hioctane(f)) {
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
        if let Err(e) = hio_patch::apply(&folder, &args.exe, &exe_dir) {
            log::write(Level::Error, format_args!("Hi-Octane: the patch could not be put in place: {e}"));
            log::flush();
            firstrun::message_as("Hi-Octane Recomp", &format!("Bullfrog's Revised Edition patch could not be put in place:\n\n{e}"), true);
            return ExitCode::FAILURE;
        }
    }
    // no game named: Screamer 2 beside the program, if it is there
    if args.folder.is_none() && args.disc.is_none() && !HIOCTANE_BUILD && !RACRALLY_BUILD {
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
        screamer2_beside(&exe_dir, &mut args);
    }
    // a panic aborts the process (no console in the Windows build): its message goes to the log first
    std::panic::set_hook(Box::new(|info| {
        log::write(Level::Error, format_args!("panic: {info}"));
        log::flush();
    }));
    let settings_path = args.data.join("settings.ini");
    let (mut settings, warnings) = Settings::load(&settings_path);
    for w in warnings {
        log::write(Level::Warn, format_args!("{}: {w}", settings_path.display()));
    }
    // the game: command line, remembered, a CD image next to the program, or the first-run
    // window (what is learnt is remembered in the settings)
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let search = vec![exe_dir.clone(), std::env::current_dir().unwrap_or_default(), args.data.clone()];
    let read = settings.to_ini();
    let (disc, cd) = if let Some(folder) = args.folder.clone() {
        log::write(Level::Info, format_args!("game folder: {} (CD: {})", folder.display(), args.disc.as_ref().map_or("none".into(), |d| d.display().to_string())));
        (folder, args.disc.clone())
    } else if let (true, Some(image)) = (SCREAMER2 && args.exe == "S2_3DFX.EXE", args.disc.clone()) {
        // Screamer 2 from its CD (the 3dfx program in C:\SR of the program's installation)
        log::write(Level::Info, format_args!("game: Screamer 2 from its CD image {}", image.display()));
        (image, None)
    } else if HIOCTANE_BUILD {
        log::write(Level::Error, format_args!("no Hi-Octane: no HIOCTANE folder (with MAPS, DATA\\TMAPS.DAT and the program) beside the program"));
        log::flush();
        firstrun::message(&format!("No Hi-Octane found.\n\n{HIOCTANE_NEEDS}"), true);
        return ExitCode::FAILURE;
    } else if RACRALLY_BUILD {
        log::write(Level::Error, format_args!("no RAC Rally: no RALLYC folder (with RAL.EXE and FILES\\COURSES) beside the program"));
        log::flush();
        firstrun::message(&format!("No RAC Rally found.\n\n{RACRALLY_NEEDS}"), true);
        return ExitCode::FAILURE;
    } else if SCREAMER2 {
        log::write(Level::Error, format_args!("no Screamer 2 game: {}", args.s2_problem.as_deref().unwrap_or("nothing found beside the program")));
        log::flush();
        let problem = args.s2_problem.clone().unwrap_or_else(|| "No Screamer 2 game found.".into());
        firstrun::message_as("Screamer 2", &format!("{problem}\n\n{SCREAMER2_NEEDS}"), true);
        return ExitCode::FAILURE;
    } else {
        let Some(found) = firstrun::choose(&mut settings, args.disc.as_deref(), &mut firstrun::Windows::new(search)) else {
            log::write(Level::Info, format_args!("no game: nothing to run"));
            log::flush();
            return ExitCode::FAILURE;
        };
        log::write(Level::Info, format_args!("game: {} ({})", found.description, found.path.display()));
        (found.path, None)
    };
    // a settings file from an older version lacks the newer options: write it again (with
    // the values just read) so that they appear in it
    let existing = std::fs::read_to_string(&settings_path).unwrap_or_default();
    let migrated = settings.migrate();
    let missing = settings.to_ini().lines().filter(|l| !l.starts_with(';') && l.contains(" = ")).any(|l| {
        let key = l.split(" = ").next().unwrap_or("").trim();
        !existing.lines().any(|e| e.split('=').next().is_some_and(|k| k.trim() == key) && e.contains('='))
    });
    if settings.to_ini() != read || missing || migrated {
        if let Err(e) = std::fs::write(&settings_path, settings.to_ini()) {
            log::write(Level::Warn, format_args!("cannot save {}: {e}", settings_path.display()));
        }
    }
    let script = match args.pad.as_deref().map(sr_input::script::Script::parse).transpose() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("--pad: {e}");
            return ExitCode::from(2);
        }
    };
    let controller = match args.input.unwrap_or(settings.input) {
        InputMode::Keyboard => false,
        InputMode::Controller => true,
        InputMode::Auto => {
            let found = script.is_some() || sr_input::connected_controller().is_some();
            log::write(Level::Info, format_args!("input: {}", if found { "controller connected" } else { "no controller connected, using the keyboard" }));
            found
        }
    };
    let c_root = args.data.join("C");
    let keys = match prepare_install(&c_root, &disc, controller) {
        Ok(k) => k,
        Err(e) => {
            log::write(Level::Error, format_args!("cannot prepare the game folder: {e}"));
            return ExitCode::FAILURE;
        }
    };
    // SR_HEADLESS=1 (diagnostics): no window, no Direct3D, no sound -- the game runs on the null Glide
    // backend for --seconds, with scripted keys (--keys); for testing under Wine where no window may be opened
    if std::env::var_os("SR_HEADLESS").is_some() {
        if std::env::var_os("SR_DETERMINISTIC").is_some() {
            sr_runtime::time::set_deterministic(true);
        }
        sr_runtime::pacing::set_game_hz(settings.game_speed);
    sr_runtime::profile::hioctane_scene::set_view_distance(settings.view_distance);
    sr_runtime::profile::racrally_scene::set_lighting(std::env::var("SR_RAC_LIGHTING").map_or(settings.lighting, |v| match v.as_str() { "modern" => 2, "smooth" => 1, _ => 0 }));
    sr_runtime::profile::hioctane_hud::set_spread(settings.hud_spread);
    sr_runtime::profile::racrally::set_auto_first(settings.auto_first_gear);
    sr_runtime::profile::racrally::set_steady_lights(settings.steady_headlights);
        if let Some(script) = &args.keys {
            if let Err(e) = keyscript::spawn(script, sr_runtime::events::push_scancode) {
                log::write(Level::Error, format_args!("--keys: {e}"));
                return ExitCode::from(2);
            }
        }
        // a scripted controller (--pad): the input thread, its keys straight to the guest
        let _input = script.clone().map(|script| {
            let pad = pad_for(&disc, &settings.pad);
            sr_input::start(
                sr_input::InputConfig {
                    pad: Arc::new(Mutex::new(pad)),
                    keyboard: Some(keys),
                    keyboard_when: keyboard_when(&disc),
                    menu_keys: settings.menu_buttons,
                    game_keys: game_keys_for(&disc),
                    script: Some(script),
                    rumble: false,
                },
                Box::new(|j, connected| sr_runtime::joystick::GAMEPORT.set(j.axes, j.buttons, connected)),
                // (no overlay here: RAC Rally's Menu button while driving is the pause menu's "Retire", confirmed)
                Box::new(|sc| match sc {
                    RAC_START_KEY if sr_runtime::profile::racrally::can_pause() => {
                        // (SR_RAC_HOLD=1: held for five seconds and on again instead)
                        if std::env::var_os("SR_RAC_HOLD").is_some() {
                            sr_runtime::events::MENU_OPEN.store(true, std::sync::atomic::Ordering::Relaxed);
                            std::thread::spawn(|| {
                                std::thread::sleep(std::time::Duration::from_secs(5));
                                sr_runtime::events::MENU_OPEN.store(false, std::sync::atomic::Ordering::Relaxed);
                            });
                        } else {
                            sr_runtime::profile::racrally::retire();
                        }
                    }
                    _ => sr_runtime::events::push_scancode(sc),
                }),
                Box::new(|msg| log::write(Level::Info, format_args!("input: {msg}"))),
            )
        });
        // SR_HEADLESS_AUDIO=1: the mixer runs (on its own clock with no device), for SR_AUDIO_CAPTURE
        let audio = std::env::var_os("SR_HEADLESS_AUDIO").is_some().then(sr_audio::Audio::start);
        log::write(Level::Info, format_args!("headless: null renderer, {}", if audio.is_some() { "sound mixed" } else { "no sound" }));
        let cfg = sr_runtime::Config {
            disc,
            cd,
            c_root,
            exe: args.exe,
            env: Vec::new(),
            run_for: args.seconds.map(std::time::Duration::from_secs_f64),
            backend: None,
            audio,
            options: sr_runtime::GameOptions {
                draw_distance: sr_runtime::widescreen::MAX_DRAW_DISTANCE,
                unlock_all: settings.unlock_all,
                interpolate: false,
                fps_cap: settings.fps_cap,
            },
        };
        let result = sr_runtime::boot(cfg);
        match &result {
            Ok(code) => log::write(Level::Info, format_args!("game exited with status {code}")),
            Err(e) => log::write(Level::Error, format_args!("{e}")),
        }
        log::flush();
        return if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    let audio = sr_audio::Audio::start();
    audio.set_volumes(sr_audio::Volumes { master: settings.master_volume, music: settings.music_volume, sfx: settings.sfx_volume });
    audio.set_original_mixing(settings.original_mixing);
    let hioctane = is_hioctane(&disc);
    menu::HIOCTANE.store(hioctane, std::sync::atomic::Ordering::Relaxed);
    menu::RACRALLY.store(is_racrally(&disc), std::sync::atomic::Ordering::Relaxed);
    let pad = Arc::new(Mutex::new(pad_for(&disc, &settings.pad)));
    // CRT emulation: the shader library next to the program (crt-shaders.pak, generated from
    // ShaderGlass; without it the CRT tab says so) and the settings the renderer follows
    let crt_pack = match sr_crt::Pack::open(&sr_crt::pack::default_path()) {
        Ok(p) => {
            log::write(Level::Info, format_args!("crt: {} ({}): {} presets", p.path.display(), p.index.source, p.index.presets.len()));
            Some(Arc::new(p))
        }
        Err(e) => {
            log::write(Level::Info, format_args!("crt: no shader library ({}: {e})", sr_crt::pack::default_path().display()));
            None
        }
    };
    let crt = sr_crt::CrtLive::new(settings.crt_live(), crt_pack);
    crt_menu::set_data(&args.data);
    // the visibility editor (`docs/05-visibility-editor.md`): the game runs as its game window;
    // edits are saved in (and, in normal play too, read from) <data>\visibility
    sr_runtime::visedit::set_dir(args.data.clone());
    #[cfg(feature = "vis-editor")]
    if args.vis_editor {
        sr_runtime::visedit::set_tool_mode(true);
        log::write(Level::Info, format_args!("visibility editor: tool mode"));
        // the editor window (crates/sr-viseditor): its own thread, window and Direct3D
        // device; it opens next to the game's window and closing it leaves the game running
        if let Err(e) = sr_viseditor::spawn() {
            log::write(Level::Error, format_args!("visibility editor: cannot start the window: {e}"));
        }
    }
    #[cfg(not(feature = "vis-editor"))]
    if args.vis_editor {
        log::write(Level::Warn, format_args!("--vis-editor: this build has no visibility editor (feature vis-editor)"));
    }
    // the settings overlay (F12 / controller Back) and what its changes reach
    let overlay: sr_render::overlay::SharedMenu = Arc::new(Mutex::new(menu::build(&settings, &crt)));
    let menu_ctx: Arc<OnceLock<menu::Context>> = Arc::new(OnceLock::new());
    let keyboard_cell: Arc<OnceLock<Arc<sr_input::KeyboardState>>> = Arc::new(OnceLock::new());
    // Keys from the window, scripted keys and the controller's menu buttons: to the overlay
    // while it is open, otherwise to the guest (and the keyboard merge).
    let racrally = is_racrally(&disc);
    let key_event = {
        let (overlay, menu_ctx, keyboard_cell, crt) = (overlay.clone(), menu_ctx.clone(), keyboard_cell.clone(), crt.clone());
        let after_e0 = Arc::new(std::sync::atomic::AtomicBool::new(false));
        move |sc: u8| {
            // CRT emulation's hold key (ShaderGlass's hold-Tab): while it is down the game is
            // shown without the shader; never passed to the game (pressed while the settings
            // are open it is theirs; released, always the end of the hold)
            let extended = after_e0.swap(sc == 0xe0, std::sync::atomic::Ordering::Relaxed);
            let (hold, active) = {
                let s = crt.settings.lock().unwrap();
                (s.hold_scancode(), s.active)
            };
            if hold != 0 && active && sc != 0xe0 && !extended && sc & 0x7f == hold {
                let down = sc & 0x80 == 0;
                if !down {
                    crt.hold.store(false, std::sync::atomic::Ordering::Relaxed);
                    return;
                }
                if !overlay.lock().unwrap().open {
                    crt.hold.store(true, std::sync::atomic::Ordering::Relaxed);
                    return;
                }
            }
            let (taken, opened) = {
                let mut m = overlay.lock().unwrap();
                let was_open = m.open;
                let taken = if racrally && matches!(sc & 0x7f, HIO_B_KEY | RAC_START_KEY) && (was_open || sc == RAC_START_KEY && sr_runtime::profile::racrally::can_pause()) {
                    // B and Menu: back in the settings and the pause menu; Menu opens that while driving
                    if was_open {
                        m.key(sc & 0x80 | 0x01);
                    } else {
                        sr_runtime::profile::racrally::clear_pause();
                        m.pause();
                    }
                    true
                } else {
                    m.key(sc)
                };
                if std::mem::take(&mut m.retire) {
                    sr_runtime::profile::racrally::retire();
                }
                if !m.changed.is_empty() {
                    if let Some(ctx) = menu_ctx.get() {
                        menu::apply(ctx, &mut m);
                    }
                }
                // opened: the display items follow the window (resized, moved to a monitor)
                if !was_open && m.open {
                    if let Some(ctx) = menu_ctx.get() {
                        display::refresh_items(ctx, &mut m, true);
                    }
                }
                // closed: the CRT shader in use goes to the top of the recent ones
                if was_open && !m.open {
                    if let Some(ctx) = menu_ctx.get() {
                        crt_menu::closed(ctx, &mut m);
                    }
                }
                sr_runtime::events::MENU_OPEN.store(m.open, std::sync::atomic::Ordering::Relaxed);
                (taken, !was_open && m.open)
            };
            let keyboard = keyboard_cell.get();
            if opened {
                // the game is paused with the overlay: let go of any key it sees held
                if let Some(kb) = keyboard {
                    for (code, down) in kb.snapshot().iter().enumerate() {
                        if *down {
                            kb.scancode(code as u8 | 0x80);
                            sr_runtime::events::push_scancode(code as u8 | 0x80);
                        }
                    }
                }
            }
            if taken {
                return;
            }
            // RAC Rally: LB / RB (its gears) are Page Up / Down only for the settings
            if racrally && matches!(sc & 0x7f, 0x49 | 0x51) {
                return;
            }
            // Hi-Octane's B (HIO_B_KEY): the missile's key in a race, Esc (back) in the menus; let go as pressed.
            // RAC Rally's B and Menu: Esc, B nothing while driving (Menu: the pause menu, above)
            if matches!(sc & 0x7f, HIO_B_KEY | RAC_START_KEY) {
                static HELD: [std::sync::atomic::AtomicU8; 2] = [const { std::sync::atomic::AtomicU8::new(0) }; 2];
                let pressed = &HELD[(sc & 0x7f == RAC_START_KEY) as usize];
                let k = if sc & 0x80 == 0 {
                    let k = if sr_runtime::profile::hioctane::in_race() {
                        0x2d
                    } else if racrally && sr_runtime::profile::racrally::can_pause() {
                        return;
                    } else {
                        0x01
                    };
                    pressed.store(k, std::sync::atomic::Ordering::Relaxed);
                    k
                } else {
                    match pressed.swap(0, std::sync::atomic::Ordering::Relaxed) {
                        0 => return,
                        k => k | 0x80,
                    }
                };
                sr_runtime::events::push_scancode(k);
                return;
            }
            // Next race camera: the controller's camera input, or C on the keyboard (which
            // still reaches the game: it types names). The game's own view keys F1-F4 are
            // sent in turn.
            if sc == sr_input::CAMERA_KEY || sc == 0x2e {
                // (Hi-Octane: the controller's only; its C is the booster)
                let hio = || if sc == sr_input::CAMERA_KEY { sr_runtime::camera::hioctane_next_view_key() } else { None };
                if let Some(f) = sr_runtime::camera::next_view_key().or_else(hio) {
                    // held for a few frames: the game copies its key table once per frame
                    sr_runtime::events::push_scancode(f);
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(80));
                        sr_runtime::events::push_scancode(f | 0x80);
                    });
                }
                if sc == sr_input::CAMERA_KEY {
                    return;
                }
            }
            // Tab or the controller's autopilot input: autopilot on / off (the game does not
            // use Tab; not passed on). The overlay's item follows.
            if sc == 0x0f || sc == sr_input::AUTOPILOT_KEY {
                let on = sr_runtime::autopilot::toggle();
                if let Some(item) = overlay.lock().unwrap().item_mut("autopilot") {
                    if let sr_render::overlay::Value::Choice { index, .. } = &mut item.value {
                        *index = on as usize;
                    }
                }
                log::write(Level::Info, format_args!("autopilot {}", if on { "on" } else { "off" }));
                return;
            }
            if sc == 0x8f || sc == sr_input::AUTOPILOT_KEY | 0x80 {
                return;
            }
            // the controller's mirror input: the game's M key, held for a few frames
            if sc == sr_input::MIRROR_KEY {
                sr_runtime::events::push_scancode(0x32);
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                    sr_runtime::events::push_scancode(0x32 | 0x80);
                });
                return;
            }
            if sc == sr_input::CAMERA_KEY | 0x80 || sc == sr_input::MIRROR_KEY | 0x80 {
                return;
            }
            if let Some(kb) = keyboard {
                kb.scancode(sc);
            }
            sr_runtime::events::push_scancode(sc);
        }
    };
    let input = sr_input::start(
        sr_input::InputConfig {
            pad: pad.clone(),
            keyboard: controller.then_some(keys),
            keyboard_when: keyboard_when(&disc),
            menu_keys: settings.menu_buttons,
            game_keys: game_keys_for(&disc),
            script,
            rumble: controller,
        },
        Box::new(|j, connected| sr_runtime::joystick::GAMEPORT.set(j.axes, j.buttons, connected)),
        Box::new(key_event.clone()),
        Box::new(|msg| log::write(Level::Info, format_args!("input: {msg}"))),
    );
    let _ = keyboard_cell.set(input.keyboard.clone());
    // SR_DETERMINISTIC=1: virtual time (diagnostics; see sr_runtime::time)
    if std::env::var_os("SR_DETERMINISTIC").is_some() {
        sr_runtime::time::set_deterministic(true);
    }
    sr_render::window::init_dpi();
    sr_runtime::widescreen::MENUS_WIDE.store(settings.wide_menus, std::sync::atomic::Ordering::Relaxed);
    sr_runtime::pacing::set_rate(settings.simulation_rate);
    sr_runtime::pacing::set_game_hz(settings.game_speed);
    sr_runtime::profile::hioctane_scene::set_view_distance(settings.view_distance);
    // (SR_RAC_LIGHTING=smooth / original overrides it: tests)
    sr_runtime::profile::racrally_scene::set_lighting(std::env::var("SR_RAC_LIGHTING").map_or(settings.lighting, |v| match v.as_str() { "modern" => 2, "smooth" => 1, _ => 0 }));
    sr_runtime::profile::hioctane_hud::set_spread(settings.hud_spread);
    sr_runtime::profile::racrally::set_auto_first(settings.auto_first_gear);
    sr_runtime::profile::racrally::set_steady_lights(settings.steady_headlights);
    sr_runtime::visibility::set_mode(std::env::var("SR_VISIBILITY").ok().and_then(|v| v.parse().ok()).unwrap_or(settings.visibility));
    sr_runtime::conditions::set(std::env::var("SR_CONDITION").ok().and_then(|v| v.parse().ok()).unwrap_or(settings.conditions));
    sr_runtime::lod::set_forced(std::env::var("SR_DETAIL").map(|v| v != "0").unwrap_or(settings.max_detail));
    sr_runtime::subpixel::set_enabled(std::env::var("SR_PRECISE").map(|v| v != "0").unwrap_or(settings.precise_geometry));
    // graphics.renderer (SR_NATIVE=1 / 0 overrides it; read at each race start)
    sr_runtime::native::frame::set_requested(session_native_renderer(settings.native_renderer));
    // graphics.camera_collision (SR_CAMERA_COLLISION=1 / 0 overrides it)
    sr_runtime::native::camera::set_enabled(settings.camera_collision);
    let key_sink = Box::new(key_event.clone());
    let mode = if args.fullscreen { sr_render::window::WindowMode::Borderless } else { session_window_mode(settings.window) };
    let window = match sr_render::window::spawn(game_title(&args.exe), settings.width, settings.height, mode, key_sink) {
        Ok(w) => w,
        Err(e) => {
            log::write(Level::Error, format_args!("cannot create the window: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let mut render = sr_render::RenderSettings {
        filter: args.filter.unwrap_or(settings.filter),
        vsync: settings.vsync,
        dump: args.dump.clone(),
        aspect: args.aspect.unwrap_or(settings.aspect),
        render_scale: settings.render_scale,
        exclusive_mode: settings.exclusive_resolution,
        depth: std::env::var("SR_DEPTH").map(|v| v != "0").unwrap_or(settings.depth_buffer),
        show_fps: settings.show_fps,
        grow_cracks: std::env::var("SR_PRECISE").map(|v| v != "0").unwrap_or(settings.precise_geometry),
        live: None,
        menu: Some(overlay.clone()),
        crt: Some(crt.clone()),
    };
    let live = sr_render::LiveRender::new(&render);
    render.live = Some(live.clone());
    let _ = menu_ctx.set(menu::Context {
        settings: Mutex::new(settings.clone()),
        path: settings_path.clone(),
        live,
        audio: audio.clone(),
        hwnd: window.hwnd,
        pad,
        crt: crt.clone(),
        data: args.data.clone(),
    });
    // the resolutions the window's monitor offers, the render scale's pixels
    if let Some(ctx) = menu_ctx.get() {
        display::refresh_items(ctx, &mut overlay.lock().unwrap(), true);
    }
    let backend = match sr_render::D3dBackend::new(&window, render) {
        Ok(b) => b,
        Err(e) => {
            log::write(Level::Error, format_args!("cannot initialise Direct3D 11: {e}"));
            return ExitCode::FAILURE;
        }
    };
    // the visibility editor: the player moves between the game's window (driving with the
    // controller, which keeps reaching the game unfocused) and the editor's; a key held in the
    // game's window when another window takes the focus never sees its release there: let go
    // of the keys the game sees held
    if sr_runtime::visedit::tool_mode() {
        let (kb, hwnd) = (input.keyboard.clone(), window.hwnd);
        std::thread::spawn(move || {
            let mut front = true;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let now = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as isize == hwnd;
                if front && !now {
                    let mut held = 0;
                    for (code, down) in kb.snapshot().iter().enumerate() {
                        if *down {
                            kb.scancode(code as u8 | 0x80);
                            sr_runtime::events::push_scancode(code as u8 | 0x80);
                            held += 1;
                        }
                    }
                    if held > 0 {
                        log::write(Level::Info, format_args!("visibility editor: the game's window lost the focus: {held} held key(s) let go"));
                    }
                }
                front = now;
            }
        });
    }
    // closing the window ends the game
    let closed = window.closed.clone();
    std::thread::spawn(move || {
        while !closed.load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        log::write(Level::Info, format_args!("window closed"));
        log::flush();
        sr_runtime::terminate(0);
    });
    if let Some(script) = &args.keys {
        if let Err(e) = keyscript::spawn(script, key_event) {
            log::write(Level::Error, format_args!("--keys: {e}"));
            return ExitCode::from(2);
        }
    }
    let cfg = sr_runtime::Config {
        disc,
        cd,
        c_root,
        exe: args.exe,
        env: Vec::new(),
        run_for: args.seconds.map(std::time::Duration::from_secs_f64),
        backend: Some(Box::new(backend)),
        audio: Some(audio),
        options: sr_runtime::GameOptions {
            // always the longest: the Modern Renderer and the extended lists draw what is in view
            draw_distance: sr_runtime::widescreen::MAX_DRAW_DISTANCE,
            unlock_all: settings.unlock_all,
            // SR_INTERP=0 / 1 overrides the setting (diagnostics)
            interpolate: std::env::var("SR_INTERP").map(|v| v != "0").unwrap_or(settings.interpolate),
            fps_cap: settings.fps_cap,
        },
    };
    sr_runtime::interp::set_vsync(settings.vsync);
    let result = sr_runtime::boot(cfg);
    // the game ended by itself: the controller's motors stop with it
    sr_runtime::rumble::stop();
    match result {
        Ok(code) => {
            log::write(Level::Info, format_args!("game exited with status {code}"));
            log::flush();
            ExitCode::from(code as u8)
        }
        Err(e) => {
            log::write(Level::Error, format_args!("{e}"));
            log::flush();
            ExitCode::FAILURE
        }
    }
}
