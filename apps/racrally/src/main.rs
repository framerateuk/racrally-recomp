// No console window for players (the log is logs/runtime.log).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Network Q RAC Rally Championship for modern Windows: RAC Rally Enhanced.
//!
//! ```text
//! RACRallyEnhanced.exe [--folder RALLYC] [--disc "RAC Rally.cue"] [--data DIR] [--log debug|trace]
//! ```
//!
//! With no arguments: the game in `RALLYC\` beside the program, installed there from the player's CD image the first
//! time (`rac_install`). `--data` is the folder that holds the game's writable drive C: (settings, saved games); it
//! defaults to `data` next to the executable.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use sr_runtime::log::{self, Level};

mod crt_menu;
mod display;
mod keyscript;
mod dosmem;
mod launcher;
mod menu;
mod message;
mod rac_install;
mod settings;

use settings::{InputMode, Settings};

pub fn log_info(s: &str) {
    log::write(Level::Info, format_args!("{s}"));
}

/// What the program needs beside it.
const NEEDS: &str = "RAC Rally Enhanced runs from your own copy of Network Q RAC Rally Championship. Next to RACRallyEnhanced.exe, put your CD as a CD image (.cue and .bin). The game is installed from it the first time, and its music is played from it.\n\n\
    See the README for the details.";

struct Args {
    /// The CD image (drive D:).
    disc: Option<PathBuf>,
    /// The installed game's folder.
    folder: Option<PathBuf>,
    data: PathBuf,
    level: Level,
    seconds: Option<f64>,
    dump: Option<(PathBuf, u64)>,
    filter: Option<sr_render::Filter>,
    keys: Option<String>,
    pad: Option<String>,
    input: Option<InputMode>,
    fullscreen: bool,
    aspect: Option<sr_render::Aspect>,
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let mut a = Args { disc: None, folder: None, data: exe_dir.join("data"), level: Level::Info, seconds: None, dump: None, filter: None, keys: None, pad: None, input: None, fullscreen: false, aspect: None };
    while let Some(k) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{k} needs a value"));
        match k.as_str() {
            "--disc" => a.disc = Some(val()?.into()),
            "--folder" => a.folder = Some(val()?.into()),
            "--data" => a.data = val()?.into(),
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
                    f => return Err(format!("unknown filter {f}")),
                })
            }
            "--keys" => a.keys = Some(val()?),
            "--pad" => a.pad = Some(val()?),
            "--fullscreen" => a.fullscreen = true,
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
    Ok(a)
}

/// The game in `RALLYC\` beside the program when none is named, and its CD image (`disc\`, beside the program or in
/// the game's folder) when that is not named (the game checks for its CD drive and plays its music from it). Not
/// installed yet, or not all of it: installed from the CD image (`rac_install`). Its folder and its CD image.
fn find_game(exe_dir: &Path, a: &Args) -> Result<(PathBuf, PathBuf), String> {
    let beside = exe_dir.join("RALLYC");
    let disc = match &a.disc {
        Some(d) => Some(d.clone()),
        None => {
            let mut dirs = vec![exe_dir.join("disc"), exe_dir.to_path_buf(), beside.clone()];
            dirs.extend(a.folder.clone());
            rac_install::find_cd(&dirs)?
        }
    };
    if a.folder.is_none() {
        // (a minimum installation leaves its films on the CD)
        let whole = is_racrally(&beside) && ["FMV/INTRO", "SNDS", "GFX", "GRAPHICS"].iter().all(|p| beside.join("FILES").join(p).exists());
        if let Some(image) = disc.as_ref().filter(|_| !whole) {
            rac_install::install(image, &beside)?;
        }
    }
    let game = a.folder.clone().unwrap_or(beside);
    if !is_racrally(&game) {
        return Err(format!("No game found.\n\n{NEEDS}"));
    }
    match disc {
        Some(d) => Ok((game, d)),
        None => Err(format!("The game is there, but not its CD image: it looks for its CD.\n\n{NEEDS}")),
    }
}

/// Network Q RAC Rally Championship installed in `game` (`RAL.EXE` with `FILES\COURSES\`).
fn is_racrally(game: &Path) -> bool {
    game.join("RAL.EXE").is_file() && game.join("FILES").join("COURSES").is_dir()
}

/// The game's settings file `VAR\RALLYC.CFG` ("R3CI", 16384 bytes; the game writes it on its way out), in `C:\SR` over
/// the game's. What our own menu has in place of the game's Control Options page is set at every start
/// (`racrally::control_options`); the rest is the player's. `automatic_gears`: as our settings have it; None (not
/// there yet: an earlier version's settings): taken from the file.
fn prepare_racrally(sr: &Path, game: &Path, controller: bool, automatic_gears: &mut Option<bool>) -> Result<(), String> {
    use sr_runtime::profile::racrally;
    let own = sr.join("VAR").join("RALLYC.CFG");
    let read = std::fs::read(&own).or_else(|_| std::fs::read(game.join("VAR").join("RALLYC.CFG")));
    std::fs::create_dir_all(sr.join("VAR")).map_err(|e| e.to_string())?;
    // INSTALL.EXE's note (the game stops without it): a full installation (3), the CD in drive D:, English (0).
    // Always ours, over the game's: another PC's may name another drive.
    let zog = sr.join("VAR").join("RALLYC.ZOG");
    std::fs::write(&zog, b"R3B5\x03d\x00").map_err(|e| format!("cannot write {}: {e}", zog.display()))?;
    let input = if controller { "joystick (controller)" } else { "keyboard" };
    match read {
        Ok(mut cfg) if cfg.starts_with(b"R3CI") && cfg.len() > 0x79 => {
            let automatic = *automatic_gears.get_or_insert(racrally::automatic_gears_in(&cfg));
            racrally::control_options(&mut cfg, controller, automatic);
            std::fs::write(&own, &cfg).map_err(|e| format!("cannot write {}: {e}", own.display()))?;
            log::write(Level::Info, format_args!("{}: {input}", own.display()));
        }
        // the first start: made from the game's own defaults, as it looks for the file
        _ => {
            log::write(Level::Info, format_args!("no VAR\\RALLYC.CFG yet: from the game's defaults, {input}"));
            racrally::make_settings(own, controller, *automatic_gears.get_or_insert(true));
        }
    }
    Ok(())
}

/// The key the controller's Y sends: the game's camera key, as the player has it (`game_keys`).
static CAMERA: AtomicU8 = AtomicU8::new(sr_runtime::profile::racrally::KEYS[6]);

/// The keys the game drives with (`racrally::KEYS`' order), told by the runtime when the game has them and whenever the
/// player chooses others: the gears' count as the joystick's buttons while a controller is used (the game reads only
/// one of the two), and the camera's. A key with a code of the game's own (66h and up: the arrows and the like): the
/// usual one.
fn game_keys(keys: [u8; 8], merged: &Mutex<sr_input::KeyboardKeys>) {
    let key = |i: usize| Some(keys[i]).filter(|k| (1..0x59).contains(k)).unwrap_or(sr_runtime::profile::racrally::KEYS[i]);
    *merged.lock().unwrap() = sr_input::KeyboardKeys { gear_up: key(4), gear_down: key(5), ..Default::default() };
    CAMERA.store(key(6), Relaxed);
}

/// The controller over the player's dead zones and curves: the game's analog joystick steers on the left stick, the triggers are its Y axis (right = accelerate, left = brake), RB / LB its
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

/// The controller's B and Menu (Start), codes of their own (no key has them): what they do depends on where the game is
/// (`game_scancode`, `key_event`).
const B_KEY: u8 = 0x7b;
const START_KEY: u8 = 0x7a;

/// The keys on the controller: A = Enter, B = Esc (back) in the menus and nothing while driving, X = Y (the answer to
/// "Retire (y/n)" from the keyboard's Esc), Y = the camera key, Menu = the pause menu while driving, else Esc, View =
/// F12 (the settings), LB / RB = Page Up / Down (the settings' tabs; the game does not get them), the D-pad = arrows.
fn pad_keys() -> Vec<(sr_input::Source, u8, bool)> {
    use sr_input::Source;
    vec![
        (Source::Button(0x1000), 0x1c, false),
        (Source::Button(0x2000), B_KEY, false),
        (Source::Button(0x4000), 0x15, false),
        (Source::Button(0x8000), sr_input::CAMERA_KEY, false),
        (Source::Button(0x0010), START_KEY, false),
        (Source::Button(0x0020), 0x58, false),
        (Source::Button(0x0100), 0x49, true),
        (Source::Button(0x0200), 0x51, true),
        (Source::Button(0x0001), 0x48, true),
        (Source::Button(0x0002), 0x50, true),
        (Source::Button(0x0004), 0x4b, true),
        (Source::Button(0x0008), 0x4d, true),
    ]
}

/// The game's scancode for a key: the controller's own codes as the key they stand for now (B and Menu: Esc in the
/// menus, nothing while driving), let go as they were pressed. None: nothing for the game.
fn game_scancode(sc: u8) -> Option<u8> {
    static HELD: [AtomicU8; 3] = [const { AtomicU8::new(0) }; 3];
    let Some(i) = [B_KEY, START_KEY, sr_input::CAMERA_KEY].iter().position(|&k| k == sc & 0x7f) else { return Some(sc) };
    if sc & 0x80 != 0 {
        return Some(HELD[i].swap(0, Relaxed)).filter(|&k| k != 0).map(|k| k | 0x80);
    }
    let k = match i {
        2 => CAMERA.load(Relaxed),
        _ if sr_runtime::profile::racrally::can_pause() => return None,
        _ => 0x01,
    };
    HELD[i].store(k, Relaxed);
    Some(k)
}

/// The settings the game's own code follows (each has an item in the menu: `menu::apply`).
fn game_options(s: &Settings) {
    use sr_runtime::profile::{hioctane_hud, racrally, racrally_scene};
    // (SR_RAC_LIGHTING=smooth / original overrides it: tests)
    racrally_scene::set_lighting(std::env::var("SR_RAC_LIGHTING").map_or(s.lighting, |v| match v.as_str() { "modern" => 2, "smooth" => 1, _ => 0 }));
    hioctane_hud::set_spread(s.hud_spread);
    racrally::set_automatic_gears(s.automatic_gears.unwrap_or(true));
    racrally::set_auto_first(s.auto_first_gear);
    racrally::set_steady_lights(s.steady_headlights);
    // graphics.renderer (SR_NATIVE=1 / 0 overrides it; read at each stage's start)
    sr_runtime::native::frame::set_requested(s.native_renderer);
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
    // The game's timing (the frame timer, the menus' waits, 60 fps) is built on the cooperative timer: without it a game
    // on this runtime crawled under Wine and crashed to the desktop on Windows. On always, not only by the Deck's
    // launch options (still overridable for tests). Set before any thread starts, and inherited by the
    // launcher's child process.
    if std::env::var_os("SR_COOPERATIVE_TIMER").is_none() {
        unsafe { std::env::set_var("SR_COOPERATIVE_TIMER", "1") };
    }
    if let Some(code) = launcher::run_as_launcher() {
        return code;
    }
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            message::error(&e);
            return ExitCode::from(2);
        }
    };
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let logs = exe_dir.join("logs");
    log::init(&logs.join("runtime.log"), args.level);
    // VGA memory and DOS memory at their true addresses, in the program's image (dosmem.rs)
    dosmem::open();
    dosmem::trap_low();
    dosmem::report_low();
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
    // the game beside the program, installed there from the CD image the first time
    let (game, disc) = match find_game(&exe_dir, &args) {
        Ok(g) => g,
        Err(e) => {
            log::write(Level::Error, format_args!("{e}"));
            log::flush();
            message::error(&format!("RAC Rally cannot start.\n\n{e}"));
            return ExitCode::FAILURE;
        }
    };
    log::write(Level::Info, format_args!("game folder: {} (CD: {})", game.display(), disc.display()));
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
    let gears_new = settings.automatic_gears.is_none();
    if let Err(e) = prepare_racrally(&c_root.join("SR"), &game, controller, &mut settings.automatic_gears) {
        log::write(Level::Error, format_args!("cannot prepare the game folder: {e}"));
        return ExitCode::FAILURE;
    }
    // a settings file from an older version lacks the newer options: write it again (with the values just read) so
    // that they appear in it
    let existing = std::fs::read_to_string(&settings_path).unwrap_or_default();
    let missing = settings.to_ini().lines().filter(|l| !l.starts_with(';') && l.contains(" = ")).any(|l| {
        let key = l.split(" = ").next().unwrap_or("").trim();
        !existing.lines().any(|e| e.split('=').next().is_some_and(|k| k.trim() == key) && e.contains('='))
    });
    if missing || gears_new {
        if let Err(e) = std::fs::write(&settings_path, settings.to_ini()) {
            log::write(Level::Warn, format_args!("cannot save {}: {e}", settings_path.display()));
        }
    }
    // the keyboard's gear keys, merged into the joystick in controller mode
    let keys = Arc::new(Mutex::new(sr_input::KeyboardKeys::default()));
    {
        let keys = keys.clone();
        sr_runtime::profile::racrally::on_keys(Box::new(move |k| game_keys(k, &keys)));
    }
    // SR_HEADLESS=1 (diagnostics): no window, no Direct3D, no sound -- the game runs on the null Glide
    // backend for --seconds, with scripted keys (--keys); for testing under Wine where no window may be opened
    if std::env::var_os("SR_HEADLESS").is_some() {
        if std::env::var_os("SR_DETERMINISTIC").is_some() {
            sr_runtime::time::set_deterministic(true);
        }
        game_options(&settings);
        if let Some(script) = &args.keys {
            if let Err(e) = keyscript::spawn(script, sr_runtime::events::push_scancode) {
                log::write(Level::Error, format_args!("--keys: {e}"));
                return ExitCode::from(2);
            }
        }
        // a scripted controller (--pad): the input thread, its keys straight to the guest
        let _input = script.clone().map(|script| {
            let pad = racrally_pad(&settings.pad);
            sr_input::start(
                sr_input::InputConfig {
                    pad: Arc::new(Mutex::new(pad)),
                    keyboard: Some(keys),
                    keyboard_when: Some(sr_runtime::profile::racrally::in_stage),
                    menu_keys: false,
                    game_keys: Some(pad_keys()),
                    script: Some(script),
                    rumble: false,
                },
                Box::new(|j, connected| sr_runtime::joystick::GAMEPORT.set(j.axes, j.buttons, connected)),
                // (no overlay here: the Menu button while driving is the pause menu's "Retire", confirmed)
                Box::new(|sc| match sc {
                    START_KEY if sr_runtime::profile::racrally::can_pause() => {
                        // (SR_RAC_HOLD=1: held for five seconds and on again instead)
                        if std::env::var_os("SR_RAC_HOLD").is_some() {
                            sr_runtime::events::MENU_OPEN.store(true, Relaxed);
                            std::thread::spawn(|| {
                                std::thread::sleep(std::time::Duration::from_secs(5));
                                sr_runtime::events::MENU_OPEN.store(false, Relaxed);
                            });
                        } else {
                            sr_runtime::profile::racrally::retire();
                        }
                    }
                    _ => {
                        if let Some(sc) = game_scancode(sc) {
                            sr_runtime::events::push_scancode(sc);
                        }
                    }
                }),
                Box::new(|msg| log::write(Level::Info, format_args!("input: {msg}"))),
            )
        });
        // SR_HEADLESS_AUDIO=1: the mixer runs (on its own clock with no device), for SR_AUDIO_CAPTURE
        let audio = std::env::var_os("SR_HEADLESS_AUDIO").is_some().then(sr_audio::Audio::start);
        log::write(Level::Info, format_args!("headless: null renderer, {}", if audio.is_some() { "sound mixed" } else { "no sound" }));
        let cfg = sr_runtime::Config {
            disc: game,
            cd: Some(disc),
            c_root,
            exe: "RAL.EXE".into(),
            env: Vec::new(),
            run_for: args.seconds.map(std::time::Duration::from_secs_f64),
            backend: None,
            audio,
            options: sr_runtime::GameOptions {
                draw_distance: sr_runtime::widescreen::MAX_DRAW_DISTANCE,
                unlock_all: false,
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
    let pad = Arc::new(Mutex::new(racrally_pad(&settings.pad)));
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
    // the settings overlay (F12 / controller Back) and what its changes reach
    let overlay: sr_render::overlay::SharedMenu = Arc::new(Mutex::new(menu::build(&settings, &crt)));
    let menu_ctx: Arc<OnceLock<menu::Context>> = Arc::new(OnceLock::new());
    let keyboard_cell: Arc<OnceLock<Arc<sr_input::KeyboardState>>> = Arc::new(OnceLock::new());
    // the overlay has just opened: its display items follow the window (resized, moved to a monitor), and the game,
    // which stands still under it, lets go of any key it sees held
    let opened = {
        let (menu_ctx, keyboard_cell) = (menu_ctx.clone(), keyboard_cell.clone());
        move |m: &mut sr_render::overlay::Menu| {
            menu::opened(m);
            if let Some(ctx) = menu_ctx.get() {
                display::refresh_items(ctx, m, true);
            }
            if let Some(kb) = keyboard_cell.get() {
                for (code, _) in kb.snapshot().iter().enumerate().filter(|(_, down)| **down) {
                    kb.scancode(code as u8 | 0x80);
                    sr_runtime::events::push_scancode(code as u8 | 0x80);
                }
            }
        }
    };
    // the game's Control Options page: our Controls tab in its place
    {
        let (overlay, opened) = (overlay.clone(), opened.clone());
        sr_runtime::profile::racrally::on_control_options(Box::new(move || {
            let mut m = overlay.lock().unwrap();
            if !m.open {
                m.open_tab("Controls");
                opened(&mut m);
            }
            sr_runtime::events::MENU_OPEN.store(true, Relaxed);
        }));
    }
    // Keys from the window, scripted keys and the controller's menu buttons: to the overlay
    // while it is open, otherwise to the guest (and the keyboard merge).
    let key_event = {
        let (overlay, menu_ctx, keyboard_cell, crt) = (overlay.clone(), menu_ctx.clone(), keyboard_cell.clone(), crt.clone());
        let after_e0 = Arc::new(AtomicBool::new(false));
        move |sc: u8| {
            // CRT emulation's hold key (ShaderGlass's hold-Tab): while it is down the game is
            // shown without the shader; never passed to the game (pressed while the settings
            // are open it is theirs; released, always the end of the hold)
            let extended = after_e0.swap(sc == 0xe0, Relaxed);
            let (hold, active) = {
                let s = crt.settings.lock().unwrap();
                (s.hold_scancode(), s.active)
            };
            if hold != 0 && active && sc != 0xe0 && !extended && sc & 0x7f == hold {
                let down = sc & 0x80 == 0;
                if !down {
                    crt.hold.store(false, Relaxed);
                    return;
                }
                if !overlay.lock().unwrap().open {
                    crt.hold.store(true, Relaxed);
                    return;
                }
            }
            let taken = {
                let mut m = overlay.lock().unwrap();
                let was_open = m.open;
                let taken = if matches!(sc & 0x7f, B_KEY | START_KEY) && (was_open || sc == START_KEY && sr_runtime::profile::racrally::can_pause()) {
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
                if !was_open && m.open {
                    opened(&mut m);
                }
                // closed: the CRT shader in use goes to the top of the recent ones
                if was_open && !m.open {
                    if let Some(ctx) = menu_ctx.get() {
                        crt_menu::closed(ctx, &mut m);
                    }
                }
                sr_runtime::events::MENU_OPEN.store(m.open, Relaxed);
                taken
            };
            if taken {
                return;
            }
            // LB / RB (the gears) are Page Up / Down only for the settings
            if matches!(sc & 0x7f, 0x49 | 0x51) {
                return;
            }
            let own = matches!(sc & 0x7f, B_KEY | START_KEY | sr_input::CAMERA_KEY);
            let Some(sc) = game_scancode(sc) else { return };
            if let Some(kb) = keyboard_cell.get().filter(|_| !own) {
                kb.scancode(sc);
            }
            sr_runtime::events::push_scancode(sc);
        }
    };
    let input = sr_input::start(
        sr_input::InputConfig {
            pad: pad.clone(),
            keyboard: controller.then_some(keys),
            keyboard_when: Some(sr_runtime::profile::racrally::in_stage),
            menu_keys: false,
            game_keys: Some(pad_keys()),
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
    game_options(&settings);
    let key_sink = Box::new(key_event.clone());
    let mode = if args.fullscreen { sr_render::window::WindowMode::Borderless } else { settings.window };
    let window = match sr_render::window::spawn("Network Q RAC Rally Championship", settings.width, settings.height, mode, key_sink) {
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
        // (the game sorts its polygons itself)
        depth: false,
        show_fps: settings.show_fps,
        grow_cracks: true,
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
    // closing the window ends the game
    let closed = window.closed.clone();
    std::thread::spawn(move || {
        while !closed.load(Relaxed) {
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
        disc: game,
        cd: Some(disc),
        c_root,
        exe: "RAL.EXE".into(),
        env: Vec::new(),
        run_for: args.seconds.map(std::time::Duration::from_secs_f64),
        backend: Some(Box::new(backend)),
        audio: Some(audio),
        options: sr_runtime::GameOptions {
            // always the longest: the Modern Renderer and the extended lists draw what is in view
            draw_distance: sr_runtime::widescreen::MAX_DRAW_DISTANCE,
            unlock_all: false,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The controller's B, Menu and Y: a key let go is the one that was pressed, whatever has changed since.
    #[test]
    fn own_codes_to_the_games_keys() {
        assert_eq!((game_scancode(0x1c), game_scancode(0x9c)), (Some(0x1c), Some(0x9c)));
        // (in the menus: no stage is being driven here)
        assert_eq!((game_scancode(B_KEY), game_scancode(B_KEY | 0x80)), (Some(0x01), Some(0x81)));
        // let go without having been pressed: nothing
        assert_eq!(game_scancode(START_KEY | 0x80), None);
        let merged = Mutex::new(sr_input::KeyboardKeys::default());
        let mut keys = sr_runtime::profile::racrally::KEYS;
        game_keys(keys, &merged);
        assert_eq!(game_scancode(sr_input::CAMERA_KEY), Some(0x2e));
        // the player chooses V for the camera and W / S for the gears
        (keys[4], keys[5], keys[6]) = (0x11, 0x1f, 0x2f);
        game_keys(keys, &merged);
        let gears = *merged.lock().unwrap();
        assert_eq!((gears.gear_up, gears.gear_down), (0x11, 0x1f));
        assert_eq!(game_scancode(sr_input::CAMERA_KEY | 0x80), Some(0xae));
        assert_eq!((game_scancode(sr_input::CAMERA_KEY), game_scancode(sr_input::CAMERA_KEY | 0x80)), (Some(0x2f), Some(0xaf)));
        // an arrow (the game's own code, 66h and up): the usual key
        keys[6] = 0x66;
        game_keys(keys, &merged);
        assert_eq!((game_scancode(sr_input::CAMERA_KEY), game_scancode(sr_input::CAMERA_KEY | 0x80)), (Some(0x2e), Some(0xae)));
    }
}
