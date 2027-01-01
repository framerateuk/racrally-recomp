//! Network Q RAC Rally Championship (Magnetic Fields / Europress, 1996): `RAL.EXE`, "Rally 3.0.33 (16.9.96)",
//! 1,376,927 bytes. A Watcom DOS/4GW program, mostly assembly, software-drawn (`crate::vga`: VESA 101h, banked, two
//! pages flipped with 4F07h), Miles AIL sound (`racrally_sound`) and CD music; its road and scenery through the native
//! renderer (`racrally_scene`). games/windows/RAC Rally Championship Recomp/PLAN.md has the survey:
//! * the clock: a Miles timer at 50 Hz (`1f59f`: tick counters, the driving, the sound channels) and the films' at
//!   200 Hz (`1a2fb`); the timer functions of Miles go to the scheduler. The pictures are drawn as fast as they are
//!   shown, the driving counts ticks: no pacing of the game's own is needed;
//! * waits: the game spins on its tick counters and its last-key byte. The small functions it does that through
//!   (`WAITS`) deliver the ticks and keys that are due, so the spinning ends (`serve`);
//! * the picture: shown at the page flip (`1c507`), at the retrace waits, and in a stage after the finished picture's
//!   rectangles are copied to the screen (`36864`);
//! * the joystick: the gameport's timing loop (`1ee21`) replaced by the controller's position;
//! * DOS memory: the game takes 400 KB as a plain buffer, given as ordinary memory (`dos_block`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::Machine;
use crate::cpu::HookFrame;
use crate::hooks::HookResult;
use crate::mem;

/// `strt3fx::CSTART` row of this program.
const CSTART: u32 = 4;
/// The scheduler's base: the films' timer (5000 us); the game's 50 Hz divides it.
const BASE_HZ: u32 = 200;

/// The last picture shown was a stage's (the controller's B pauses there; in the menus it goes back).
static IN_STAGE: AtomicBool = AtomicBool::new(false);

pub fn in_stage() -> bool {
    IN_STAGE.load(Relaxed)
}

/// The stage's pictures since the driving last looked at its pause and retire keys (`driving_keys`).
static SINCE_KEYS: AtomicU32 = AtomicU32::new(u32::MAX);

/// Whether a stage is being driven: the game would take its own pause key now (not in the demo, a replay, the menus).
/// `SR_RAC_PAUSE_ANYWHERE=1`: always (tests: a window under software Direct3D takes minutes to reach a stage).
pub fn can_pause() -> bool {
    static ANYWHERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    in_stage() && SINCE_KEYS.load(Relaxed) < 10 || *ANYWHERE.get_or_init(|| std::env::var_os("SR_RAC_PAUSE_ANYWHERE").is_some())
}

/// What the pause menu asks of the driving's next step: nothing, or one of these.
static ASKED: AtomicU32 = AtomicU32::new(0);
const CLEAR: u32 = 1;
const RETIRE: u32 = 2;
const RETIRE_NOW: u32 = 3;

/// The pause menu opens: the game's own pause and "Retire (y/n)" (from the keyboard) are over when it closes.
pub fn clear_pause() {
    ASKED.store(CLEAR, Relaxed);
}

/// "Retire" was confirmed in the pause menu.
pub fn retire() {
    crate::info!("retire (pause menu)");
    ASKED.store(RETIRE, Relaxed);
}

/// The driving's look at P and Esc (`2a7ba`; `[10292c]`: 1 paused, 2 asking "Retire (y/n)"). Retiring from the pause
/// menu goes the game's own way after its Y: the sounds end as when it asks (`2a845`), and at the next step the answer
/// (`2a85b`).
fn driving_keys(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    SINCE_KEYS.store(0, Relaxed);
    let asked = ASKED.swap(0, Relaxed);
    if asked != 0 {
        unsafe { mem::wr32(m.img.link(0x10292c), 0) };
    }
    match asked {
        RETIRE => {
            ASKED.store(RETIRE_NOW, Relaxed);
            HookResult::Resume(m.img.link(0x2a845))
        }
        RETIRE_NOW => HookResult::Resume(m.img.link(0x2a85b)),
        _ => HookResult::Resume(tramp),
    }
}

/// Functions and loops the game waits in (at their first instruction): the tick counter's reader, the last key taken
/// (three variants) and looked at, the films' waits for a loaded / shown frame, the wait for silent channels.
const WAITS: &[(u32, &str)] = &[
    (0x1ae4f, "ticks read"),
    (0x1c0f2, "last key taken"),
    (0x1c10e, "last key or joystick taken"),
    (0x1c256, "last key or button taken"),
    (0x1c0cb, "wait for a key"),
    (0x1a1ad, "film: wait for a frame shown"),
    (0x1a269, "film: wait for its end"),
    (0x1f199, "wait for silence"),
];

pub fn install(m: &mut Machine) -> Result<(), String> {
    m.core_only = true;
    // the 60 fps setting: the native view's frames between the driving's steps (`stage_picture`)
    crate::interp::set_enabled(m.options.interpolate);
    crate::interp::set_fps_cap(m.options.fps_cap);
    use super::strt3fx::{CSTART_BYTES, cstart_dos4g};
    m.install_hook_arg("cstart: DOS/4GW environment setup", 0x4e70c, CSTART_BYTES, cstart_dos4g, CSTART)?;
    if let Some(s) = m.sched.as_mut() {
        s.base_hz = BASE_HZ as f64;
    }
    m.install_hook("DOS memory (400 KB buffer)", 0x1d0c0, &[0x66, 0xb8, 0x00, 0x01, 0x66, 0xbb, 0x00, 0x64], dos_block)?;

    install_miles(m)?;
    // The two timer callbacks end in `pop eax / mov [esp], eax / ret`: they take Miles' argument off the stack
    // themselves. The scheduler calls them without one: a plain `ret`.
    const TAIL: &[u8] = &[0x58, 0x89, 0x04, 0x24, 0xc3];
    const RET: &[u8] = &[0xc3, 0x90, 0x90, 0x90, 0x90];
    m.patch("tick function's return", 0x1f5fd, TAIL, RET)?;
    m.patch("film timer's return", 0x1a3f1, TAIL, RET)?;

    crate::vga::set_memory(16);
    if let Err(e) = crate::vga::init(m) {
        crate::warn!("{e}");
    }
    // the retrace: `push eax / push edx / mov edx, 3dah / in ...` (out of it, then into it), and its two halves
    m.install_hook("VGA retrace wait", 0x1cd14, &[0x50, 0x52, 0xba, 0xda, 0x03, 0x00, 0x00, 0xec], retrace_wait)?;
    m.install_hook("VGA retrace wait (start)", 0x1eaf3, &[0x66, 0xba, 0xda, 0x03, 0xeb, 0x00, 0xec, 0xa8, 0x08, 0x74], retrace_wait)?;
    m.install_hook("VGA retrace wait (end)", 0x1eaff, &[0x66, 0xba, 0xda, 0x03, 0xeb, 0x00, 0xec, 0xa8, 0x08, 0x75], retrace_end)?;
    // the palette, one port write at a time (a trap each): all at once
    m.install_hook("palette set", 0x1cc71, &[0x60, 0xb9, 0x00, 0x01, 0x00, 0x00], palette_set)?;
    let work = m.img.link(FADE_PALETTE).to_le_bytes();
    let head: Vec<u8> = [0x8d, 0x3d].into_iter().chain(work).chain([0xb9, 0x00, 0x01, 0x00, 0x00]).collect();
    m.install_hook("palette set (a stage's fades)", 0x1e917, &head, fade_palette)?;
    m.install_observer("page flip", 0x1c51a, page_flip)?;
    // `jmp 21067` after `call 36864`: the stage loop's end
    m.install_hook("stage picture on the screen", 0x21321, &[0xe9, 0x41, 0xfd, 0xff, 0xff], stage_picture)?;
    for &(at, name) in WAITS {
        m.install_observer(name, at, wait)?;
    }
    m.install_observer("speed test", 0x279a7, speed_test)?;
    // the survey's memory dumps (`SR_HIO_DUMP`): a stage's main view is drawn, the mirror and the HUD are not yet
    if std::env::var_os("SR_HIO_DUMP").is_some() {
        m.install_observer("survey: main view drawn", 0x37165, survey)?;
    }
    super::racrally_scene::install(m)?;
    super::racrally_rumble::install(m)?;
    m.install_observer("automatic gears: 1st from neutral", 0x2bdfe, auto_first)?;
    m.install_observer("headlights: how bright with their damage", 0x28dcc, steady_lights)?;
    m.install_observer("settings file looked for", 0x19d83, settings_wanted)?;
    m.install_observer("driving: pause and retire keys", 0x2a7ba, driving_keys)?;
    m.install_observer("menus: to another page", 0x1941f, menu_next)?;
    m.install_observer("menus: no key", 0x191b3, menu_idle)?;
    m.install_observer("menus: joystick looked at", 0x1c154, menu_stick)?;
    m.install_observer("menus: joystick repeat", 0x1c1d5, menu_repeat)?;
    m.install_hook("joystick: gameport timing", 0x1ee21, &[0x66, 0xba, 0x01, 0x02, 0x33, 0xc0, 0xee], gameport)?;

    super::strt3fx::install_observers(m);
    crate::segjit::SegJit::init(m, &[]);
    Ok(())
}

fn survey(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    // and the 400 KB buffer: the stage's sections near the car (eight blocks of 16)
    let buffer = unsafe { mem::rd32(m.img.link(0x80330)) };
    super::hioctane_survey::frame_with(m, &[(buffer, DOS_BUFFER)]);
    HookResult::Resume(tramp)
}

/// The start-up's speed test (`27952`, three times a second long): how many times a second a full screen is cleared and
/// copied at each of the three picture sizes; more than 64 at the largest gives full detail (`[76365]` = 0). It would
/// wait for a clock that only moves where the game waits (and a modern PC has nothing to prove): 200, at once.
fn speed_test(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    f.ebx = 200;
    HookResult::Resume(m.img.link(0x279e2))
}

/// The size of the buffer below.
const DOS_BUFFER: u32 = 0x64000;

/// DPMI 0100h for 6400h paragraphs: the game uses them as a buffer at their linear address (`[80330]`: film frames,
/// a stage's sounds), and only the first bytes as DOS memory (the VESA calls' block, by its segment `[8032e]`). A
/// small DOS block for the second, ordinary memory for the first.
fn dos_block(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    match (m.lowmem.alloc(0x40), mem::alloc_guest(DOS_BUFFER)) {
        (Some((seg, _)), Some(buffer)) => {
            let sel = m.selector_for_segment(seg);
            unsafe {
                mem::wr16(m.img.link(0x8032c), sel);
                mem::wr16(m.img.link(0x8032e), seg);
                mem::wr32(m.img.link(0x80330), buffer);
            }
            f.eflags &= !1;
            crate::debug!("DOS memory: segment {seg:04x}h for the VESA calls, the {DOS_BUFFER:#x} byte buffer at {buffer:#x}");
        }
        _ => {
            crate::error!("no memory for the game's DOS buffer");
            f.eflags |= 1;
        }
    }
    HookResult::Return(0)
}

// ---------------------------------------------------------------------------------------
// Miles AIL: the timers on the scheduler; the samples are in `racrally_sound`.

fn install_miles(m: &mut Machine) -> Result<(), String> {
    /// The debug wrappers' prologues: `push ebx [/ push esi] / push edi / push ebp / sub esp, n`.
    const LONG: &[u8] = &[0x53, 0x56, 0x57, 0x55, 0x81, 0xec];
    const SHORT: &[u8] = &[0x53, 0x57, 0x55, 0x81, 0xec];
    m.install_hook("AIL_register_timer", 0x4d500, LONG, timer_register)?;
    m.install_hook("AIL_set_timer_period", 0x4d330, SHORT, timer_period)?;
    m.install_hook("AIL_set_timer_frequency", 0x4d270, SHORT, timer_frequency)?;
    m.install_hook("AIL_start_timer", 0x4d020, SHORT, timer_start)?;
    m.install_hook("AIL_release_timer_handle", 0x4cdc0, SHORT, timer_release)?;
    m.install_hook("AIL_startup", 0x46180, &[0x53, 0x56, 0x57, 0x55, 0x83, 0xec, 0x04], answer)?;
    m.install_hook("AIL_shutdown", 0x4e0b0, &[0x53, 0x56, 0x57, 0x55, 0x83, 0x3d], answer)?;
    super::racrally_sound::install(m)?;
    m.install_hook("AIL_redbook_open", 0x476f0, LONG, cd_open)?;
    m.install_hook("AIL_redbook_close", 0x47640, SHORT, cd_stop)?;
    m.install_hook("AIL_redbook_track_info", 0x471f0, SHORT, cd_track_info)?;
    m.install_hook("AIL_redbook_play", 0x46dd0, SHORT, cd_play)?;
    m.install_hook("AIL_redbook_stop", 0x46cd0, LONG, cd_stop)?;
    m.install_hook("AIL_redbook_pause", 0x46bd0, LONG, cd_pause)?;
    m.install_hook("AIL_redbook_resume", 0x46ad0, LONG, cd_resume)?;
    Ok(())
}

fn answer(_: &mut Machine, f: &mut HookFrame, value: u32) -> HookResult {
    f.eax = value;
    HookResult::Return(0)
}

// ---------------------------------------------------------------------------------------
// The music: the CD's audio tracks (2-15), through Miles' redbook calls, on the runtime's CD player. The game
// (`1f81e`) asks where a track lies and plays from there to its end, from track 10 on (the stages' music) to the end
// of the disc. It never asks whether a track has ended: a finished one is followed by silence, as on DOS.

/// Miles gives positions in milliseconds; a track ends 1 ms before the next one starts.
fn lba_to_ms(lba: u32) -> u32 {
    (lba as u64 * 1000).div_ceil(sr_disc::FRAMES_PER_SECOND as u64) as u32
}

fn ms_to_lba(ms: u32) -> u32 {
    (ms as u64 * sr_disc::FRAMES_PER_SECOND as u64 / 1000) as u32
}

/// `AIL_redbook_open(drive)`: a handle (never looked into by the game), 0 without a CD that has music.
fn cd_open(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let tracks = m.vfs.disc.map_or(0, |d| d.tracks().iter().filter(|t| t.kind == sr_disc::TrackKind::Audio).count());
    crate::info!("CD music: {tracks} audio tracks");
    f.eax = (tracks > 0) as u32;
    HookResult::Return(0)
}

/// `AIL_redbook_track_info(handle, track, &start, &end)`: 0 and 0 for a track the CD does not have.
fn cd_track_info(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let (number, start, end) = (f.stack(2), f.stack(3), f.stack(4));
    let track = m.vfs.disc.and_then(|d| d.track(number as u8));
    let (s, e) = track.map_or((0, 0), |t| (lba_to_ms(t.start), lba_to_ms(t.end()).saturating_sub(1)));
    crate::debug!("CD music: track {number} = {s}..{e} ms");
    for (at, v) in [(start, s), (end, e)] {
        if at != 0 {
            unsafe { mem::wr32(at, v) };
        }
    }
    f.eax = 0;
    HookResult::Return(0)
}

/// `AIL_redbook_play(handle, start, end)`
fn cd_play(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let (start, end) = (ms_to_lba(f.stack(2)), ms_to_lba(f.stack(3).saturating_add(1)));
    if end > start {
        m.cd.play(start, end - start);
    }
    f.eax = 0;
    HookResult::Return(0)
}

/// Stopped for good (the CD player's first stop only pauses).
fn cd_stop(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    m.cd.stop();
    m.cd.stop();
    f.eax = 0;
    HookResult::Return(0)
}

fn cd_pause(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    if m.cd.is_playing() {
        m.cd.stop();
        crate::debug!("CD music: paused");
    }
    f.eax = 0;
    HookResult::Return(0)
}

fn cd_resume(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    m.cd.resume();
    crate::debug!("CD music: resumed");
    f.eax = 0;
    HookResult::Return(0)
}

/// `AIL_register_timer(callback)`: a handle, stopped (`internal` holds an event) until `AIL_start_timer`.
fn timer_register(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let callback = f.stack(1);
    f.eax = m.sched.as_ref().map_or(u32::MAX, |s| s.register(50, callback, true));
    crate::debug!("AIL_register_timer({}) = {}", m.where_(callback), f.eax);
    HookResult::Return(0)
}

fn set_rate(m: &Machine, handle: u32, hz: u32) {
    crate::debug!("timer {handle}: {hz} Hz");
    if let Some(s) = m.sched.as_ref() {
        s.alter_rate(handle, hz);
    }
}

/// `AIL_set_timer_period(handle, microseconds)`
fn timer_period(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    set_rate(m, f.stack(1), 1_000_000 / f.stack(2).max(1));
    HookResult::Return(0)
}

/// `AIL_set_timer_frequency(handle, hz)`
fn timer_frequency(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    set_rate(m, f.stack(1), f.stack(2));
    HookResult::Return(0)
}

fn timer_start(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let handle = f.stack(1);
    if let Some(s) = m.sched.as_ref() {
        for e in s.shared.lock().unwrap().events.iter_mut().filter(|e| e.handle == handle) {
            e.internal = false;
            e.countdown = e.divisor;
        }
    }
    HookResult::Return(0)
}

fn timer_release(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    if let Some(s) = m.sched.as_ref() {
        s.remove(f.stack(1));
    }
    HookResult::Return(0)
}

// ---------------------------------------------------------------------------------------
// The clock's delivery and the picture.

/// The ticks and keys due are given to the game now (cooperative timer), unless this already runs inside one of the
/// game's timer callbacks. True: called from the game's own thread of work, not from a callback.
fn deliver(m: &Machine) -> bool {
    deliver_until(m, Instant::now())
}

/// The ticks due by `now` (`Scheduler::cooperative_until`).
fn deliver_until(m: &Machine, now: Instant) -> bool {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Relaxed) {
        return false;
    }
    if crate::time::cooperative_timer() {
        if let Some(s) = m.sched.as_ref() {
            s.cooperative_until(now);
        }
    }
    BUSY.store(false, Relaxed);
    true
}

thread_local! {
    /// When a picture was last shown.
    static SHOWN: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    /// When the last wait point was passed.
    static WAITED: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    /// The next 70 Hz retrace.
    static RETRACE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

fn show(m: &Machine) {
    crate::vga::frame();
    SHOWN.with(|s| s.set(Some(Instant::now())));
    crate::stop_point(m);
}

/// While the settings or the pause menu are open the game stands still: no ticks, no sound, the same moment shown
/// again (so the graphics options show on it at once). Its clock goes on where it stopped. The time it stood.
fn hold(m: &Machine) -> Duration {
    let open = || crate::events::MENU_OPEN.load(Relaxed);
    if !open() {
        return Duration::ZERO;
    }
    let start = Instant::now();
    crate::info!("game paused (settings, pause menu)");
    crate::events::PAUSED.store(true, Relaxed);
    if let Some(a) = &m.audio {
        a.set_paused(true);
    }
    while open() {
        let t = Instant::now();
        show(m);
        // (the display does not wait with VSync off)
        std::thread::sleep(Duration::from_millis(8).saturating_sub(t.elapsed()));
    }
    if let Some(a) = &m.audio {
        a.set_paused(false);
    }
    crate::events::PAUSED.store(false, Relaxed);
    let held = start.elapsed();
    if let Some(s) = m.sched.as_ref() {
        s.skip_time(held);
    }
    crate::info!("game resumed after {:.1} s", held.as_secs_f32());
    held
}

fn since_shown() -> Duration {
    SHOWN.with(|s| s.get()).map_or(Duration::MAX, |t| t.elapsed())
}

/// A place the game waits in: time passes. A wait passed again at once sleeps a little; a screen that stands still is
/// shown again now and then (the settings over it, its palette).
fn wait(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    if deliver(m) {
        hold(m);
        if WAITED.with(|w| w.get()).is_some_and(|t| t.elapsed() < Duration::from_micros(300)) {
            std::thread::sleep(Duration::from_millis(1));
        }
        if since_shown() > Duration::from_millis(33) {
            show(m);
        }
        WAITED.with(|w| w.set(Some(Instant::now())));
    }
    HookResult::Resume(tramp)
}

/// The next retrace of a 70 Hz screen, with the picture as it is (unless a page flip has just shown it).
fn retrace_wait(m: &mut Machine, _: &mut HookFrame, _: u32) -> HookResult {
    let now = Instant::now();
    let base = RETRACE.with(|r| r.get()).filter(|t| now.saturating_duration_since(*t) < Duration::from_millis(100)).unwrap_or(now);
    let due = base + Duration::from_secs_f64(1.0 / 70.0);
    RETRACE.with(|r| r.set(Some(due)));
    std::thread::sleep(due.saturating_duration_since(now));
    deliver(m);
    if since_shown() > Duration::from_millis(10) {
        show(m);
    }
    HookResult::Return(0)
}

/// The retrace's end follows its start at once.
fn retrace_end(_: &mut Machine, _: &mut HookFrame, _: u32) -> HookResult {
    HookResult::Return(0)
}

/// After the page flip's int 10h 4F07h.
fn page_flip(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    IN_STAGE.store(false, Relaxed);
    SINCE_KEYS.store(u32::MAX, Relaxed);
    ASKED.store(0, Relaxed);
    super::racrally_scene::shown_all();
    // (a stage takes it for the player's car at its start: `2df1c`)
    if let Some(gears) = gears_byte(AUTOMATIC_GEARS.load(Relaxed)) {
        unsafe { mem::wr8(m.img.link(0x76378), gears) };
    }
    show(m);
    deliver(m);
    HookResult::Resume(tramp)
}

/// A stage's picture is on the screen; back to the loop's start.
///
/// 60 fps: the driving goes in steps, 50 a second. The loop goes round once a step, and shows the native view at every
/// refresh of the display until the next is due, each frame with the world as it is at that moment between the last
/// steps (`racrally_scene::in_between`); the dials and the mirror change with the steps. The next step runs as soon as
/// its first frame can be drawn, up to two refreshes ahead of its time (Hi-Octane's way: `hioctane::present`).
fn stage_picture(m: &mut Machine, _: &mut HookFrame, _: u32) -> HookResult {
    IN_STAGE.store(true, Relaxed);
    SINCE_KEYS.store(SINCE_KEYS.load(Relaxed).saturating_add(1), Relaxed);
    let step = last_step(m).filter(|_| crate::interp::enabled() && super::racrally_scene::smooth_active());
    if let Some((at, period)) = step {
        super::racrally_scene::present();
        // (a little over: the tick is due, whatever the rounding)
        let next = at + period + Duration::from_micros(50);
        crate::vga::frame_until(Some(next));
        SHOWN.with(|s| s.set(Some(Instant::now())));
        crate::stop_point(m);
        let next = next + hold(m);
        super::racrally_scene::shown_all();
        std::thread::sleep(next.saturating_duration_since(Instant::now() + Duration::from_millis(40)));
        deliver_until(m, next.max(Instant::now()));
        return HookResult::Resume(m.img.link(0x21067));
    }
    // without a display to wait for (headless, VSync off): not faster than 100 pictures a second
    std::thread::sleep(Duration::from_millis(10).saturating_sub(since_shown()));
    super::racrally_scene::present();
    show(m);
    hold(m);
    super::racrally_scene::shown_all();
    deliver(m);
    HookResult::Resume(m.img.link(0x21067))
}

/// When the driving's last step was due, and the time between steps.
pub(super) fn last_step(m: &Machine) -> Option<(Instant, Duration)> {
    m.sched.as_ref()?.last_due(m.img.link(0x1f59f))
}

/// The palette (`[70344]`: 768 values, the 6-bit colour in bits 10-15) to the DAC.
fn palette_set(m: &mut Machine, _: &mut HookFrame, _: u32) -> HookResult {
    let from = m.img.link(0x70344);
    m.io_write(0x3c8, 1, 0);
    for i in 0..0x300 {
        m.io_write(0x3c9, 1, unsafe { mem::rd32(from + 4 * i) } >> 10 & 0xff);
    }
    HookResult::Return(0)
}

/// The stages' fades work on 256 entries of four words here (blue, green, red; 8-bit colour in the high byte).
const FADE_PALETTE: u32 = 0x9adb0;

fn fade_palette(m: &mut Machine, _: &mut HookFrame, _: u32) -> HookResult {
    let from = m.img.link(FADE_PALETTE);
    m.io_write(0x3c8, 1, 0);
    for i in 0..0x100 {
        for part in [5, 3, 1] {
            m.io_write(0x3c9, 1, (unsafe { mem::rd8(from + 8 * i + part) } >> 2) as u32);
        }
    }
    HookResult::Return(0)
}

/// The settings' "Automatic gears" (Gameplay): 1 on, 0 off, `UNSET`: as the game has it. The game's byte `[76378]` is
/// the other way round (0 = automatic).
static AUTOMATIC_GEARS: AtomicU32 = AtomicU32::new(UNSET);
const UNSET: u32 = u32::MAX;

pub fn set_automatic_gears(on: bool) {
    AUTOMATIC_GEARS.store(on as u32, Relaxed);
}

fn gears_byte(setting: u32) -> Option<u8> {
    (setting != UNSET).then_some((setting == 0) as u8)
}

/// The settings' "Automatic 1st gear" (Gameplay; read live).
static AUTO_FIRST: AtomicBool = AtomicBool::new(true);

pub fn set_auto_first(on: bool) {
    AUTO_FIRST.store(on, Relaxed);
}

/// With automatic gears the game still wants a gear-up press to leave neutral (at every start; a player: "I
/// remember having to press a button to put the car into gear even when using auto. It was annoying!" Here the
/// accelerator does it: in the gearbox (`2bbca`), before the player's request (`[106b04]`: 1 up, -1 down) is looked at,
/// a gear-up is asked for when the player's own car (EDI) has automatic gears (`+254h`), is in neutral (`+0bch`), has
/// its accelerator pressed (`[106af8]`) and no gear key is pressed, once it may go (`+14h` = 1, set at "Go!", `2f6a7`;
/// before that a gear is a false start). Manual gears, and reverse (gear down in neutral),
/// as they were.
fn auto_first(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    if !AUTO_FIRST.load(Relaxed) {
        return HookResult::Resume(tramp);
    }
    let car = f.edi;
    unsafe {
        let global = |a: u32| mem::rd32(m.img.link(a));
        let player = m.img.link(0x10293c).wrapping_add(global(0x123214) << 10);
        let request = m.img.link(0x106b04);
        if car == player && mem::rd32(car + 0x14) == 1 && mem::rd32(car + 0x254) != 0 && mem::rd32(car + 0xbc) == 0 && global(0x106af8) as i32 > 0 && mem::rd32(request) == 0 {
            mem::wr32(request, 1);
        }
    }
    HookResult::Resume(tramp)
}

/// The settings' "Steady headlights" (Gameplay; read live).
static STEADY_LIGHTS: AtomicBool = AtomicBool::new(true);

pub fn set_steady_lights(on: bool) {
    STEADY_LIGHTS.store(on, Relaxed);
}

/// How bright a car's headlights are (0..3) by the damage to its front (`+1B0h`).
fn lights_by_damage(front: u32) -> u32 {
    !front >> 30
}

/// Each driving step the game sets a car's headlights (`28da4`) by the damage to its front, then, by chance (an eighth of
/// another damage, `+1ACh`: 6 times in a second at its worst), one lower for that step only: they flicker, and the
/// damage stays from stage to stage in a championship. Here (`28dcc`: EBX is about to be stored) that one lower is
/// undone; the dimming by the damage stays.
/// `SR_RAC_FLICKER=1` (diagnostics): the worst flicker damage for every car, with a count in the log.
fn steady_lights(_: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    static WORST: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let level = lights_by_damage(unsafe { mem::rd32(f.edi + 0x1b0) });
    let lower = f.ebx != level;
    if STEADY_LIGHTS.load(Relaxed) {
        f.ebx = level;
    }
    if *WORST.get_or_init(|| std::env::var_os("SR_RAC_FLICKER").is_some()) {
        static COUNTS: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
        unsafe { mem::wr32(f.edi + 0x1ac, u32::MAX) };
        COUNTS[1].fetch_add(lower as u32, Relaxed);
        COUNTS[2].fetch_add((f.ebx != level) as u32, Relaxed);
        let n = COUNTS[0].fetch_add(1, Relaxed) + 1;
        if n % 1000 == 0 {
            crate::info!("headlights: {n} looks, {} lower by chance, {} left so", COUNTS[1].load(Relaxed), COUNTS[2].load(Relaxed));
        }
    }
    HookResult::Resume(tramp)
}

// ---------------------------------------------------------------------------------------
// The game's Control Options page (`15f84`). Our menu has its options: Controller and its calibration, Joystick
// Acceleration and Joystick Buttons belong to the virtual joystick (set at every start, `control_options`), Automatic
// Gears is in Gameplay. Choosing the page opens our Controls tab over Game Options instead; what it has left,
// Redefine Keyboard (`1631c`), is opened from there.
//
// A page's menu (`19136`): EDI = its rows of 18h bytes (+0Eh: the page a row leads to). `1941f` takes row EAX's page to
// `[70f48]`, which is run when this one returns, and the row to start at to `[70f44]`.

type Told<A> = std::sync::OnceLock<Box<dyn Fn(A) + Send + Sync>>;
static CONTROL_OPTIONS: Told<()> = std::sync::OnceLock::new();
static KEYS_CHOSEN: Told<[u8; 8]> = std::sync::OnceLock::new();

/// What opens our Controls tab (sets `events::MENU_OPEN`).
pub fn on_control_options(open: Box<dyn Fn() + Send + Sync>) {
    let _ = CONTROL_OPTIONS.set(Box::new(move |()| open()));
}

/// What is told the keys the game drives with (`KEYS`' order): at the first menu, and when the player has chosen others.
pub fn on_keys(told: Box<dyn Fn([u8; 8]) + Send + Sync>) {
    let _ = KEYS_CHOSEN.set(told);
}

/// One of `PLAIN_PAGES` is shown.
static PLAIN_PAGE: AtomicBool = AtomicBool::new(false);
/// "Redefine keyboard" was chosen in our menu.
static REDEFINE: AtomicBool = AtomicBool::new(false);

/// The pages (their tables) that only lead to others and can be left for Redefine Keyboard at any time: the main menu,
/// Game Options and its pages. In others a choice follows (`11d6e`).
const PLAIN_PAGES: [u32; 6] = [0x11454, GAME_OPTIONS.1, 0x15c23, 0x16bc3, 0x16e18, 0x16ff5];
/// Game Options: its page and its table. Control Options is its third row.
const GAME_OPTIONS: (u32, u32) = (0x15a92, 0x15b06);

/// Whether the game can show its Redefine Keyboard page now.
pub fn can_redefine_keys() -> bool {
    PLAIN_PAGE.load(Relaxed) && !in_stage()
}

/// Show it, as soon as our menu is closed.
pub fn redefine_keys() {
    REDEFINE.store(can_redefine_keys(), Relaxed);
}

/// `page` is shown next, its row `row` selected.
fn next_page(m: &Machine, page: u32, row: u8) {
    unsafe {
        mem::wr8(m.img.link(0x70f44), row);
        mem::wr32(m.img.link(0x70f48), m.img.link(page));
    }
}

/// `1941f`, called when a row that leads to another page is chosen, returns to where this one is left (`19407`).
fn menu_next(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let page = unsafe { mem::rd32(f.edi.wrapping_add(f.eax).wrapping_add(0xe)) };
    if page != m.img.link(0x15f84) {
        return HookResult::Resume(tramp);
    }
    if f.edi == m.img.link(GAME_OPTIONS.1) {
        // our menu, then this page again (`19319`: drawn anew, the loop goes on)
        crate::info!("Control Options: our Controls tab");
        if let Some(open) = CONTROL_OPTIONS.get() {
            open(());
        }
        hold(m);
        unsafe { mem::wr32(f.guest_esp(), m.img.link(0x19319)) };
    } else {
        // back from Redefine Keyboard
        next_page(m, GAME_OPTIONS.0, 2);
    }
    HookResult::Return(0)
}

/// The menus' loop, no key pressed.
fn menu_idle(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    thread_local!(static TOLD: std::cell::Cell<[u8; 8]> = const { std::cell::Cell::new([0; 8]) });
    let plain = PLAIN_PAGES.iter().any(|&t| f.edi == m.img.link(t));
    PLAIN_PAGE.store(plain, Relaxed);
    let keys: [u8; 8] = std::array::from_fn(|i| unsafe { mem::rd8(m.img.link(0x7637b) + i as u32) });
    if TOLD.with(|t| t.replace(keys)) != keys
        && let Some(told) = KEYS_CHOSEN.get()
    {
        told(keys);
    }
    if REDEFINE.swap(false, Relaxed) && plain {
        next_page(m, 0x1631c, 0);
        return HookResult::Resume(m.img.link(0x19407));
    }
    HookResult::Resume(tramp)
}

// ---------------------------------------------------------------------------------------
// The joystick.

/// The counts of an axis at rest and at its ends (`calibration` tells the game).
const REST: i32 = 1124;
const SPAN: i32 = 1024;

/// The settings file to make as the game looks for it (none is there yet), whether for the controller, and whether with
/// automatic gears.
static MAKE_SETTINGS: std::sync::Mutex<Option<(std::path::PathBuf, bool, bool)>> = std::sync::Mutex::new(None);

pub fn make_settings(path: std::path::PathBuf, controller: bool, automatic_gears: bool) {
    *MAKE_SETTINGS.lock().unwrap() = Some((path, controller, automatic_gears));
}

/// In a settings file, what the game's Control Options page set (`[76377]` and on): 54h the controls (0 keyboard,
/// 1 joystick), 55h Automatic Gears (0 = yes), 56h Joystick Acceleration (0: forward and back; else the buttons, and the
/// stick changes gear: `295bb`), 57h Joystick Buttons (0 as they are, else swapped: `29585`), 60h the calibration. The
/// virtual joystick needs 56h and 57h at 0: a player who had changed them had no throttle on the triggers. 58h: the keys.
pub fn control_options(file: &mut [u8], controller: bool, automatic_gears: bool) {
    file[0x54..0x58].copy_from_slice(&[controller as u8, !automatic_gears as u8, 0, 0]);
    let c = calibration();
    file[0x60..0x60 + c.len()].copy_from_slice(&c);
}

/// Automatic Gears as a settings file has it.
pub fn automatic_gears_in(file: &[u8]) -> bool {
    file[0x55] == 0
}

/// The parts of the settings file `VAR\RALLYC.CFG`, from 10h on, one after the other: where the game has them and
/// their sizes (as it writes the file, `19e2c`).
const SETTINGS_PARTS: [(u32, usize); 8] =
    [(0x724f8, 0x21), (0x72554, 0x10), (0x76364, 0x38), (0x763a3, 1), (0x7ff5a, 1), (0x763c0, 0x3b3c), (0x7da74, 4), (0x86ce4, 4)];

/// The keys of a first settings file (58h): left, right, accelerate, brake (the arrows, in the game's own codes), gear
/// up and down (Q, A), camera (C), pause (P). As in the README; the controller's mapping takes its keys from the file.
pub const KEYS: [u8; 8] = [0x68, 0x69, 0x66, 0x6b, 0x10, 0x1e, 0x2e, 0x19];

/// A first settings file from the game's own defaults (`parts`, as `SETTINGS_PARTS`): "R3CI", the `control_options`, and
/// `KEYS` (the original's are Z X ' / ; . C P).
fn settings_file(parts: &[Vec<u8>], controller: bool, automatic_gears: bool) -> Vec<u8> {
    let mut f = b"R3CI".to_vec();
    f.resize(0x10, 0);
    parts.iter().for_each(|p| f.extend_from_slice(p));
    f.resize(0x4000, 0);
    f[0x58..0x60].copy_from_slice(&KEYS);
    control_options(&mut f, controller, automatic_gears);
    f
}

/// The game is about to read its settings file (`19d83`; its defaults are in place): made first if there is none.
fn settings_wanted(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    if let Some((path, controller, automatic_gears)) = MAKE_SETTINGS.lock().unwrap().take() {
        let parts: Vec<Vec<u8>> = SETTINGS_PARTS.iter().map(|&(at, n)| (0..n as u32).map(|i| unsafe { mem::rd8(m.img.link(at) + i) }).collect()).collect();
        match std::fs::write(&path, settings_file(&parts, controller, automatic_gears)) {
            Ok(()) => crate::info!("made {} from the game's defaults", path.display()),
            Err(e) => crate::error!("cannot write {}: {e}", path.display()),
        }
    }
    HookResult::Resume(tramp)
}

/// The settings file's calibration (`VAR\RALLYC.CFG` 60h: FFh = calibrated, then six dwords: X left, right, centre,
/// Y back, forward, centre) for the counts `gameport` gives.
pub fn calibration() -> [u8; 25] {
    let mut b = [0xff; 25];
    let v = [REST - SPAN, REST + SPAN, REST, REST + SPAN, REST - SPAN, REST];
    for (d, v) in b[1..].chunks_exact_mut(4).zip(v) {
        d.copy_from_slice(&v.to_le_bytes());
    }
    b
}

/// The menus take a joystick held to one side as repeated arrow keys, as often as 25 times a second and with no wait
/// after the first (`1c153`: `[802b8]` = the tick it is looked at again, 0 = at once): hard to move by one option.
/// Here the first repeat waits 0.4 s, the next ones 0.14 s each (`REPEAT`, ticks of 1/50 s); a stick let go or pushed
/// the other way is seen at once.
const REPEAT: (u32, u32) = (20, 7);
/// The direction held (0 = none), as `menu_direction`.
static MENU_HELD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// The direction the menus see: beyond a third of the way (`1c1dc`: 55h of 100h).
fn menu_direction() -> i32 {
    use crate::joystick::{FULL, GAMEPORT};
    let side = |v: i32| if v.abs() * 3 >= FULL { v.signum() } else { 0 };
    side(GAMEPORT.axis(0)) + 3 * side(GAMEPORT.axis(3) - GAMEPORT.axis(1))
}

fn menu_stick(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    if menu_direction() != MENU_HELD.load(Relaxed) {
        MENU_HELD.store(0, Relaxed);
        unsafe { mem::wr32(m.img.link(0x802b8), 0) };
    }
    HookResult::Resume(tramp)
}

fn menu_repeat(_: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let now = menu_direction();
    if now != 0 {
        f.ebx = if MENU_HELD.swap(now, Relaxed) == now { REPEAT.1 } else { REPEAT.0 };
    }
    HookResult::Resume(tramp)
}

/// The gameport's timing loop (up to EBX reads): the counts of X and Y to `[802c0]` / `[802c2]` (0: no joystick), the
/// port's value (buttons active low in bits 4-7) to `[802bc]`. X = steering, Y = the triggers (forward = accelerate =
/// a lower count).
fn gameport(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    use crate::joystick::{FULL, GAMEPORT};
    let count = |v: i32| (REST + v.clamp(-FULL, FULL)) as u16;
    let (x, y, buttons) = if GAMEPORT.is_connected() {
        (count(GAMEPORT.axis(0)), count(GAMEPORT.axis(3) - GAMEPORT.axis(1)), GAMEPORT.pressed())
    } else {
        (0, 0, 0)
    };
    let port = (!buttons & 0xf) << 4;
    unsafe {
        mem::wr16(m.img.link(0x802c0), x);
        mem::wr16(m.img.link(0x802c2), y);
        mem::wr16(m.img.link(0x802bc), port as u16);
    }
    f.eax = port;
    HookResult::Return(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `28da4`: both headlights below a quarter of damage, then one step darker each quarter.
    #[test]
    fn racrally_headlights_dim_with_damage() {
        assert_eq!([0, 0x3fff_ffff, 0x4000_0000, 0x8000_0000, 0xc000_0000, u32::MAX].map(lights_by_damage), [3, 3, 2, 1, 0, 0]);
    }

    #[test]
    fn first_settings_file() {
        let parts: Vec<Vec<u8>> = SETTINGS_PARTS.iter().enumerate().map(|(i, p)| vec![i as u8 + 1; p.1]).collect();
        let f = settings_file(&parts, true, true);
        assert_eq!((f.len(), &f[..5]), (0x4000, &b"R3CI\0"[..]));
        // the parts where the game reads them: name 10h, 31h, options 41h, 79h, 7ah, records 7bh
        assert_eq!((f[0x10], f[0x31], f[0x41], f[0x79], f[0x7a], f[0x7b], f[0x3bb7], f[0x3bbb]), (1, 2, 3, 4, 5, 6, 7, 8));
        assert_eq!((&f[0x54..0x58], &f[0x58..0x60], &f[0x60..0x79]), (&[1, 0, 0, 0][..], &KEYS[..], &calibration()[..]));
        assert_eq!(settings_file(&parts, false, false)[0x54..0x58], [0, 1, 0, 0]);
    }

    /// A player's file: the joystick's two options back to what the triggers need, the keys and the rest untouched.
    #[test]
    fn control_options_at_every_start() {
        let mut f: Vec<u8> = (0..0x4000).map(|i| i as u8 | 1).collect();
        let before = f.clone();
        assert!(!automatic_gears_in(&f));
        control_options(&mut f, true, true);
        assert_eq!(f[0x54..0x58], [1, 0, 0, 0]);
        assert!(automatic_gears_in(&f));
        assert_eq!((&f[..0x54], &f[0x58..0x60], &f[0x79..]), (&before[..0x54], &before[0x58..0x60], &before[0x79..]));
        // the game's byte is the other way round; nothing written before the settings are known
        assert_eq!([UNSET, 0, 1].map(gears_byte), [None, Some(1), Some(0)]);
    }

    #[test]
    fn cd_positions_survive_milliseconds() {
        for lba in (0..400_000).step_by(7) {
            assert_eq!(ms_to_lba(lba_to_ms(lba)), lba);
            // a track's end, as the game hands it back
            assert_eq!(ms_to_lba(lba_to_ms(lba).saturating_sub(1) + 1), lba);
        }
    }
}
