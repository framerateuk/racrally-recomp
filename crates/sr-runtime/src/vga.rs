//! The screen of programs that draw their own pixels (Screamer 2's `STARTL.EXE` / `STARTH.EXE`,
//! Screamer): VGA mode 13h and VESA 256-colour modes, shown through the palette (DAC ports).
//!
//! Video memory: the launcher reserves linear A0000h-BFFFFh in the game process (beside the DOS
//! memory at C0000h), and the 64 KB graphics window A0000h-AFFFFh is committed as plain memory. The
//! game's own code writes its pixels there at full speed, without a trap. Mode 13h (320x200) is that
//! window; the VESA modes (640x400, 640x480) are banked through it (int 10h 4F05h, 64 KB
//! granularity): at a bank switch the window goes into the whole frame and the new bank comes out.
//!
//! The picture is shown once per game frame, from the game's frame wait (`frame`, called by the program's
//! profile): through the renderer's 2D picture (`lfb_write`, the game's 4:3 area, sharp pixels) and, for
//! headless tests, as picture files (`SR_VGA_DUMP=DIR[,MS]`: a PPM file at most every MS milliseconds,
//! 1000 by default, when the picture changed).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::Machine;
use crate::mem;

/// The graphics window and the reserved region it is in (text memory B8000h stays uncommitted).
pub const WINDOW: u32 = 0x000a_0000;
pub const WINDOW_SIZE: u32 = 0x1_0000;
pub const REGION: (u32, u32) = (0x000a_0000, 0x000c_0000);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Text,
    /// 320x200 in 256 colours, the window itself.
    Mode13,
    /// A VESA 256-colour mode, banked through the window.
    Vesa { number: u16, w: u32, h: u32 },
}

impl Mode {
    pub fn size(self) -> Option<(u32, u32)> {
        match self {
            Mode::Text => None,
            Mode::Mode13 => Some((320, 200)),
            Mode::Vesa { w, h, .. } => Some((w, h)),
        }
    }
}

/// The VESA modes offered: (number, width, height), 256 colours, one line = width bytes.
pub const VESA_MODES: &[(u16, u32, u32)] = &[(0x100, 640, 400), (0x101, 640, 480)];

struct Shared {
    mode: Mode,
    /// VESA: the current bank (64 KB units).
    bank: u32,
    /// VESA: the whole frame; the current bank's part lives in the window.
    frame: Vec<u8>,
    /// VESA: the first byte shown (int 10h 4F07h, the display start: page flipping).
    start: u32,
    /// 6-bit DAC values.
    palette: [[u8; 3]; 256],
    /// Bumped on every mode set and bank switch (the presenter's change check).
    changes: u64,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared { mode: Mode::Text, bank: 0, frame: Vec::new(), start: 0, palette: [[0; 3]; 256], changes: 0 });
static ENABLED: AtomicBool = AtomicBool::new(false);
/// Video memory offered, in 64 KB banks (0: one picture's worth, as the first games here need).
static MEMORY_BANKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Offer `banks` x 64 KB of video memory in the VESA modes (a game that flips pages: RAC Rally).
pub fn set_memory(banks: u32) {
    MEMORY_BANKS.store(banks, Ordering::Relaxed);
}

/// Is video memory there (the launcher reserved it and `init` committed the window)?
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

fn window() -> &'static mut [u8] {
    unsafe { mem::slice_mut(WINDOW, WINDOW_SIZE) }
}

/// Is the launcher's reservation of A0000h-BFFFFh present (or the area part of the program's image)?
fn region_reserved() -> bool {
    if mem::dos_areas_in_image() {
        return true;
    }
    use windows_sys::Win32::System::Memory::{MEM_RESERVE, MEMORY_BASIC_INFORMATION, VirtualQuery};
    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe { VirtualQuery(REGION.0 as usize as *const _, &mut mbi, std::mem::size_of_val(&mbi)) } != 0;
    ok && mbi.State == MEM_RESERVE && mbi.AllocationBase as usize as u32 == REGION.0
}

/// Commit the graphics window and set up the presenter (with the renderer the program was given).
pub fn init(m: &mut Machine) -> Result<(), String> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, PAGE_READWRITE, VirtualAlloc};
    if !region_reserved() {
        return Err("video memory A0000h-BFFFFh is not reserved (start through the launcher): no picture".into());
    }
    if !mem::dos_areas_in_image() {
        let p = unsafe { VirtualAlloc(WINDOW as usize as *const _, WINDOW_SIZE as usize, MEM_COMMIT, PAGE_READWRITE) };
        if p.is_null() {
            return Err(format!("cannot commit video memory: {}", std::io::Error::last_os_error()));
        }
    }
    ENABLED.store(true, Ordering::Relaxed);
    crate::info!("VGA: video memory at {WINDOW:#x}-{:#x} (plain memory, no traps)", WINDOW + WINDOW_SIZE);
    let backend = m.pending_backend.take();
    let dump = std::env::var("SR_VGA_DUMP").ok().map(|v| {
        let (dir, ms) = v.split_once(',').map_or((v.as_str(), 1000), |(d, ms)| (d, ms.trim().parse().unwrap_or(1000)));
        let dir = std::path::PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&dir);
        (dir, ms)
    });
    *PRESENTER.lock().unwrap() = Some(Presenter {
        backend,
        dump,
        opened: None,
        last_dump: std::time::Instant::now(),
        last_hash: 0,
        dumped: 0,
        pixels: Vec::new(),
        px: Vec::new(),
        mask: Vec::new(), sides: Vec::new(),
        frames: 0,
        draw_avg: 0.0,
        slot_avg: 1.0 / 60.0,
        last_display: None,
        last_block: None,
        last_report: std::time::Instant::now(),
    });
    Ok(())
}

/// int 10h AH=00h: a BIOS mode. Bit 7 of `al` keeps the memory.
pub fn set_bios_mode(al: u8) {
    let mode = if al & 0x7f == 0x13 { Mode::Mode13 } else { Mode::Text };
    set_mode(mode, al & 0x80 == 0);
}

/// int 10h 4F02h: a VESA mode (BX; bit 15 keeps the memory). False if it is not offered.
pub fn set_vesa_mode(bx: u16) -> bool {
    let number = bx & 0x1ff;
    if number < 0x100 {
        set_bios_mode(number as u8);
        return true;
    }
    let Some(&(_, w, h)) = VESA_MODES.iter().find(|m| m.0 == number) else {
        crate::warn!("VESA: mode {number:03x}h not offered");
        return false;
    };
    if bx & 0x4000 != 0 {
        crate::warn!("VESA: linear frame buffer asked for mode {number:03x}h (not offered)");
        return false;
    }
    set_mode(Mode::Vesa { number, w, h }, bx & 0x8000 == 0);
    true
}

fn set_mode(mode: Mode, clear: bool) {
    let mut s = SHARED.lock().unwrap();
    crate::info!("VGA: mode {mode:?}");
    s.mode = mode;
    s.bank = 0;
    s.start = 0;
    s.changes += 1;
    if let Mode::Vesa { w, h, .. } = mode {
        let size = (w * h).next_multiple_of(WINDOW_SIZE).max(MEMORY_BANKS.load(Ordering::Relaxed) * WINDOW_SIZE);
        s.frame.resize(size as usize, 0);
        if clear {
            s.frame.fill(0);
        }
    }
    if clear && enabled() {
        window().fill(0);
    }
}

pub fn mode() -> Mode {
    SHARED.lock().unwrap().mode
}

/// int 10h 4F05h BH=00h: show bank `bank` in the window.
pub fn set_bank(bank: u32) -> bool {
    let mut s = SHARED.lock().unwrap();
    let Mode::Vesa { .. } = s.mode else { return false };
    let banks = s.frame.len() as u32 / WINDOW_SIZE;
    if bank >= banks {
        return false;
    }
    if bank != s.bank && enabled() {
        let old = (s.bank * WINDOW_SIZE) as usize;
        let new = (bank * WINDOW_SIZE) as usize;
        let w = window();
        s.frame[old..old + WINDOW_SIZE as usize].copy_from_slice(w);
        w.copy_from_slice(&s.frame[new..new + WINDOW_SIZE as usize]);
        s.bank = bank;
        s.changes += 1;
        BANK_SWITCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    true
}

/// int 10h 4F07h BL=00h / 80h: the picture shown starts at pixel `x` of line `y`. False if it would not fit.
pub fn set_display_start(x: u32, y: u32) -> bool {
    let mut s = SHARED.lock().unwrap();
    let Mode::Vesa { w, h, .. } = s.mode else { return false };
    let start = y * w + x;
    if (start + w * h) as usize > s.frame.len() {
        return false;
    }
    if s.start != start {
        s.start = start;
        s.changes += 1;
    }
    true
}

/// The display start as (pixel, line).
pub fn display_start() -> (u32, u32) {
    let s = SHARED.lock().unwrap();
    match s.mode {
        Mode::Vesa { w, .. } => (s.start % w, s.start / w),
        _ => (0, 0),
    }
}

pub fn bank() -> u32 {
    SHARED.lock().unwrap().bank
}

/// The picture as shown now: size and palette indices (diagnostics).
pub fn picture() -> Option<(u32, u32, Vec<u8>)> {
    let s = SHARED.lock().unwrap();
    let mut px = Vec::new();
    let (w, h, _) = snapshot(&s, &mut px)?;
    Some((w, h, px))
}

/// The presenter's copy of the palette (6-bit DAC values).
pub fn palette() -> [[u8; 3]; 256] {
    SHARED.lock().unwrap().palette
}

/// A DAC entry was written (port 3C9h): the presenter's copy of the palette.
pub fn dac_entry(index: u8, rgb: [u8; 3]) {
    SHARED.lock().unwrap().palette[index as usize] = rgb;
}

/// int 10h 4F00h: the controller information (VbeInfoBlock, 256 bytes at `host`; real-mode
/// address `rm_seg:rm_off`), with the mode list inside the block's reserved area.
pub fn write_controller_info(host: u32, rm_seg: u16, rm_off: u16) {
    let b = unsafe { mem::slice_mut(host, 256) };
    b.fill(0);
    b[0..4].copy_from_slice(b"VESA");
    b[4..6].copy_from_slice(&0x0102u16.to_le_bytes());
    // OEM string and mode list in the reserved area (real-mode far pointers into this block)
    let oem = b"Retrodeck VGA\0";
    let oem_at = 0x40u16;
    b[oem_at as usize..oem_at as usize + oem.len()].copy_from_slice(oem);
    let list_at = 0x60u16;
    b[6..8].copy_from_slice(&rm_off.wrapping_add(oem_at).to_le_bytes());
    b[8..10].copy_from_slice(&rm_seg.to_le_bytes());
    b[0x0e..0x10].copy_from_slice(&rm_off.wrapping_add(list_at).to_le_bytes());
    b[0x10..0x12].copy_from_slice(&rm_seg.to_le_bytes());
    let mut at = list_at as usize;
    for &(n, _, _) in VESA_MODES {
        b[at..at + 2].copy_from_slice(&n.to_le_bytes());
        at += 2;
    }
    b[at..at + 2].copy_from_slice(&0xffffu16.to_le_bytes());
    let one = VESA_MODES.iter().map(|m| m.1 * m.2).max().unwrap_or(0).div_ceil(WINDOW_SIZE);
    b[0x12..0x14].copy_from_slice(&(one.max(MEMORY_BANKS.load(Ordering::Relaxed)) as u16).to_le_bytes()); // memory, 64 KB units
}

/// int 10h 4F01h: the ModeInfoBlock of a mode (256 bytes at `host`). False if not offered.
pub fn write_mode_info(host: u32, number: u16) -> bool {
    let Some(&(_, w, h)) = VESA_MODES.iter().find(|m| m.0 == number & 0x1ff) else { return false };
    let b = unsafe { mem::slice_mut(host, 256) };
    b.fill(0);
    b[0x00..0x02].copy_from_slice(&0x001bu16.to_le_bytes()); // supported, extra info, colour, graphics
    b[0x02] = 0x07; // window A: there, readable, writable
    b[0x04..0x06].copy_from_slice(&64u16.to_le_bytes()); // granularity, KB
    b[0x06..0x08].copy_from_slice(&64u16.to_le_bytes()); // window size, KB
    b[0x08..0x0a].copy_from_slice(&0xa000u16.to_le_bytes());
    b[0x10..0x12].copy_from_slice(&(w as u16).to_le_bytes()); // bytes per line
    b[0x12..0x14].copy_from_slice(&(w as u16).to_le_bytes());
    b[0x14..0x16].copy_from_slice(&(h as u16).to_le_bytes());
    b[0x16] = 8;
    b[0x17] = 16;
    b[0x18] = 1; // planes
    b[0x19] = 8; // bits per pixel
    b[0x1a] = 1; // banks (in the CGA sense)
    b[0x1b] = 4; // packed pixel
    b[0x1d] = (MEMORY_BANKS.load(Ordering::Relaxed) * WINDOW_SIZE / (w * h)).saturating_sub(1) as u8; // more pages
    b[0x1e] = 1;
    true
}

/// int 10h 4Fxxh (protected mode, or real mode through DPMI 0300h with `buf` = the host address
/// of ES:DI, with ES and DI themselves). Returns AX; BX / DX as changed.
pub fn vesa(ax: u16, bx: &mut u16, cx: u16, dx: &mut u16, buf: Option<(u32, u16, u16)>) -> u16 {
    match ax {
        0x4f00 => match buf {
            Some((host, seg, off)) => {
                write_controller_info(host, seg, off);
                0x004f
            }
            None => 0x014f,
        },
        0x4f01 => match buf {
            Some((host, _, _)) if write_mode_info(host, cx) => 0x004f,
            _ => 0x014f,
        },
        0x4f02 => {
            if set_vesa_mode(*bx) { 0x004f } else { 0x014f }
        }
        0x4f03 => {
            *bx = match mode() {
                Mode::Text => 0x03,
                Mode::Mode13 => 0x13,
                Mode::Vesa { number, .. } => number,
            };
            0x004f
        }
        0x4f05 => {
            if *bx & 0xff != 0 {
                return 0x014f; // window B: none
            }
            if *bx & 0xff00 == 0 {
                if set_bank(*dx as u32) { 0x004f } else { 0x014f }
            } else {
                *dx = bank() as u16;
                0x004f
            }
        }
        0x4f07 => match *bx as u8 {
            0x00 | 0x80 => {
                if set_display_start(cx as u32, *dx as u32) { 0x004f } else { 0x014f }
            }
            // (get: the pixel goes back in CX, which this interface does not return; no game here asks)
            _ => 0x014f,
        },
        _ => {
            crate::debug!("VESA function {ax:04x}h not supported");
            0x0100
        }
    }
}

/// Copy the picture into `out` (reused; no allocation once it has grown) and return its size and
/// palette, or None in text mode.
fn snapshot(s: &Shared, out: &mut Vec<u8>) -> Option<(u32, u32, [[u8; 3]; 256])> {
    let (w, h) = s.mode.size()?;
    let n = (w * h) as usize;
    out.resize(n, 0);
    match s.mode {
        Mode::Mode13 => out.copy_from_slice(&window()[..n]),
        Mode::Vesa { .. } => {
            let start = s.start as usize;
            out.copy_from_slice(&s.frame[start..start + n]);
            // the current bank's part is in the window
            let at = (s.bank * WINDOW_SIZE) as usize;
            let (from, to) = (at.max(start), (at + WINDOW_SIZE as usize).min(start + n));
            if from < to {
                out[from - start..to - start].copy_from_slice(&window()[from - at..to - at]);
            }
        }
        Mode::Text => return None,
    }
    Some((w, h, s.palette))
}

fn rgb8(c: [u8; 3]) -> [u8; 3] {
    c.map(|v| (v << 2) | (v >> 4))
}

/// Shows the frames: on the guest thread, at the game's frame point (`frame`), as the Glide layer
/// shows its frames at the buffer swap. (A presenter thread of its own, copying the picture 70 times a
/// second, made Wine's exception dispatch on the guest thread fail now and then under WoW64: the
/// process ended without a word while the game loaded its sounds, 18 Dec 2026.)
struct Presenter {
    backend: Option<Box<dyn crate::glide::Backend>>,
    dump: Option<(std::path::PathBuf, u64)>,
    opened: Option<(u32, u32)>,
    last_dump: std::time::Instant,
    last_hash: u64,
    dumped: u32,
    pixels: Vec<u8>,
    px: Vec<u16>,
    mask: Vec<bool>,
    /// The pixels of the picture that follow the view's sides (`Sides`).
    sides: Vec<bool>,
    /// frames shown since the last debug report, and when that was
    frames: u32,
    /// Running average of a frame's composing time (seconds), for the in-between frames' timing.
    draw_avg: f64,
    /// The time between the display's refreshes as seen (the waits for a free slot), seconds.
    slot_avg: f64,
    /// 60 fps: when the last frame was to be shown (the refresh grid); when the last wait that had to wait ended.
    last_display: Option<std::time::Instant>,
    last_block: Option<std::time::Instant>,
    last_report: std::time::Instant,
}

/// Debug report counters: frames shown from the retrace wait (`profile::s2_soft`), bank switches.
pub static RETRACE_FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static BANK_SWITCHES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

static PRESENTER: Mutex<Option<Presenter>> = Mutex::new(None);

/// A 3D layer drawn under the picture: called at every shown frame with the open backend, the picture's size
/// and its pixels (palette indices, which it may change: a frame tag it put there); draws the layer and returns
/// the index that marks where it shows through, or None (the picture alone).
pub type Underlay = fn(&mut dyn crate::glide::Backend, (u32, u32), &mut [u8]) -> Option<u8>;
/// Marks the pixels of a picture over the 3D layer (its indices, the layer's index) that follow a widescreen view's
/// sides: the left half's to the left edge, the right half's to the right; false: none.
pub type Sides = fn(&[u8], u8, &mut Vec<bool>) -> bool;

static SIDES: std::sync::OnceLock<Sides> = std::sync::OnceLock::new();

pub fn set_sides(f: Sides) {
    let _ = SIDES.set(f);
}

static UNDERLAY: std::sync::OnceLock<Underlay> = std::sync::OnceLock::new();

/// Black over the 3D layer, alpha 0-255 (a fade: the game dims the picture through the DAC, the layer's colours
/// are the game's at full brightness), for the picture being composed; set by the underlay.
static DIM: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_dim(alpha: u8) {
    DIM.store(alpha, std::sync::atomic::Ordering::Relaxed);
}

pub fn set_underlay(f: Underlay) {
    let _ = UNDERLAY.set(f);
}

static SHOW_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// When the frame being composed is expected on screen (the in-between frames' time; now if none).
pub fn show_at() -> std::time::Instant {
    SHOW_AT.lock().unwrap().unwrap_or_else(std::time::Instant::now)
}

/// The game finished a frame (its frame wait): show the picture. Guest thread only.
pub fn frame() {
    frame_until(None);
}

/// As `frame`; with `next` (60 fps, the native view: the due time of the game's next step) the picture is shown at
/// every display refresh until the game's next step is due by the refresh to come, each time over the 3D layer as it
/// will look when on screen (the underlay's in-between frames, at `show_at`). The frames' times are kept on the
/// refresh grid (each one refresh after the last; the wait for a free slot ends as the last is shown, which keeps the
/// grid in step). Once a frame is given to the display, if the game's next step is due by the refresh after that
/// frame's, the game goes on at once: it has that whole refresh for its work, and its picture waits for the next
/// free slot like any frame.
pub fn frame_until(next: Option<std::time::Instant>) {
    use std::time::{Duration, Instant};
    let mut guard = PRESENTER.lock().unwrap();
    let Some(p) = guard.as_mut() else { return };
    let mut shown = false;
    let mut last_swap = Instant::now();
    for _ in 0..12 {
        let est = Duration::from_secs_f64(p.draw_avg.max(0.001));
        let mut at = Instant::now() + est;
        if next.is_some() {
            // the frame rate limit (VSync off: then the display takes every frame at once)
            let cap = crate::interp::fps_cap();
            if shown && cap > 0 {
                std::thread::sleep((last_swap + Duration::from_secs_f64(1.0 / cap as f64)).saturating_duration_since(Instant::now()));
            }
            let Some(b) = p.backend.as_mut() else { break };
            let w0 = Instant::now();
            let ready = b.wait_ready(Duration::from_millis(50));
            let t = Instant::now();
            let blocked = t - w0 > Duration::from_micros(1500);
            let ms = |d: f64| d * 1000.0;
            let signed = |a: Instant, b: Instant| if a >= b { (a - b).as_secs_f64() } else { -(b - a).as_secs_f64() };
            if blocked {
                // the display's refresh time: gaps between waits that waited, a refresh apart (not two)
                if let Some(l) = p.last_block {
                    let gap = (t - l).as_secs_f64();
                    if gap > 0.003 && gap < p.slot_avg * 1.5 {
                        p.slot_avg = p.slot_avg * 0.95 + gap * 0.05;
                    }
                }
                p.last_block = Some(t);
                // the grid: the wait ends as the last frame is shown
                if let Some(d) = p.last_display {
                    let off = signed(t, d);
                    timing_note(|s| {
                        s.blocked += 1;
                        s.phase.0 += ms(off);
                        s.phase.1 = s.phase.1.min(ms(off));
                        s.phase.2 = s.phase.2.max(ms(off));
                    });
                    if off.abs() > 0.004 {
                        p.last_display = Some(t);
                        timing_note(|s| s.resync += 1);
                    } else {
                        p.last_display = Some(if off >= 0.0 { d + Duration::from_secs_f64(off * 0.1) } else { d - Duration::from_secs_f64(-off * 0.1) });
                    }
                }
            } else {
                timing_note(|s| s.immediate += 1);
            }
            let slot = Duration::from_secs_f64(p.slot_avg);
            // this frame's refresh: the one after the last frame's, or later when it cannot be drawn by then
            let mut d = match p.last_display {
                Some(l) if t.saturating_duration_since(l) < Duration::from_millis(100) => l + slot,
                _ => t + slot,
            };
            let mut missed = 0;
            while d < t + est + Duration::from_millis(1) {
                d += slot;
                missed += 1;
            }
            if shown && !ready {
                break;
            }
            if missed > 0 {
                timing_note(|s| s.missed += missed);
            }
            at = d;
        }
        let t0 = Instant::now();
        *SHOW_AT.lock().unwrap() = Some(at);
        let Some((w, h, pal)) = compose(p, !shown) else { break };
        let took = t0.elapsed().as_secs_f64();
        p.draw_avg = if p.draw_avg == 0.0 { took } else { p.draw_avg * 0.9 + took * 0.1 };
        if !shown {
            dump(p, w, h, &pal);
        }
        let Some(b) = p.backend.as_mut() else { break };
        b.swap(if next.is_some() { 0 } else { 1 });
        last_swap = Instant::now();
        if next.is_some() {
            p.last_display = Some(at);
        }
        shown = true;
        // the game's step due by the next frame's refresh: the game goes on now
        match next {
            Some(nr) if nr > at + Duration::from_secs_f64(p.slot_avg) => {}
            _ => break,
        }
    }
    let slot = p.slot_avg;
    timing_note(|s| s.slot = slot * 1000.0);
    *SHOW_AT.lock().unwrap() = None;
}

/// The 60 fps frames' timing since the last `take_timing`: waits that waited and those that did not, the waits'
/// ends against the grid (ms: sum, min, max), grid resyncs, refreshes missed, the refresh time (ms).
#[derive(Clone, Copy, Debug, Default)]
pub struct Timing {
    pub blocked: u32,
    pub immediate: u32,
    pub phase: (f64, f64, f64),
    pub resync: u32,
    pub missed: u32,
    pub slot: f64,
}

static TIMING: Mutex<Option<Timing>> = Mutex::new(None);

fn timing_note(f: impl FnOnce(&mut Timing)) {
    let mut g = TIMING.lock().unwrap();
    f(g.get_or_insert_with(|| Timing { phase: (0.0, f64::MAX, f64::MIN), ..Timing::default() }));
}

pub fn take_timing() -> Timing {
    TIMING.lock().unwrap().take().unwrap_or_default()
}

/// The picture from video memory over the 3D layer, given to the backend (not shown yet). `first`: the game's new
/// picture (the debug report counts it). None: no picture (text mode, VGA off).
fn compose(p: &mut Presenter, first: bool) -> Option<(u32, u32, [[u8; 3]; 256])> {
    let snap = {
        let s = SHARED.lock().unwrap();
        if enabled() { snapshot(&s, &mut p.pixels) } else { None }
    };
    let (w, h, pal) = snap?;
    if first {
        p.frames += 1;
    }
    if crate::log::enabled(crate::log::Level::Debug) && p.last_report.elapsed().as_secs() >= 2 {
        use std::sync::atomic::Ordering::Relaxed;
        let drawn = p.pixels.iter().filter(|&&i| i != 0).count();
        let colours = pal.iter().filter(|c| **c != [0, 0, 0]).count();
        crate::debug!(
            "VGA: {} frames ({} at the retrace wait), {} bank switches in {:.1} s; {w}x{h}, bank {}, {drawn} of {} pixels not 0, {colours} palette entries not black",
            p.frames,
            RETRACE_FRAMES.swap(0, Relaxed),
            BANK_SWITCHES.swap(0, Relaxed),
            p.last_report.elapsed().as_secs_f32(),
            bank(),
            p.pixels.len()
        );
        p.frames = 0;
        p.last_report = std::time::Instant::now();
    }
    if let Some(b) = p.backend.as_mut() {
        if p.opened != Some((w, h)) {
            if let Err(e) = b.open(w, h) {
                crate::warn!("VGA: renderer: {e}");
            }
            p.opened = Some((w, h));
        }
        // a 3D layer under the picture (Screamer stage 4): the palette index that marks "3D here"
        DIM.store(0, std::sync::atomic::Ordering::Relaxed);
        let key = UNDERLAY.get().and_then(|f| f(b.as_mut(), (w, h), &mut p.pixels));
        let mut lut = [0u16; 256];
        for (l, &c) in lut.iter_mut().zip(pal.iter()) {
            let [r, g, b] = rgb8(c);
            *l = ((r as u16 >> 3) << 11) | ((g as u16 >> 2) << 5) | (b as u16 >> 3);
        }
        p.px.clear();
        p.px.extend(p.pixels.iter().map(|&i| lut[i as usize]));
        p.mask.clear();
        match key {
            Some(k) => p.mask.extend(p.pixels.iter().map(|&i| i != k)),
            None => p.mask.resize(p.px.len(), true),
        }
        let part = crate::glide::LfbPart { x0: 0, x1: w, y0: 0, y1: h, anchor: 0 };
        // the fade over the 3D layer: black over the whole view (widescreen sides too), under the picture
        let dim = DIM.load(std::sync::atomic::Ordering::Relaxed);
        let sprites: Vec<crate::glide::Sprite2D> = if key.is_some() && dim > 0 {
            let (pw, ph) = (128u32, 96u32);
            let rgba = vec![(dim as u32) << 24; (pw * ph) as usize];
            let pic = std::sync::Arc::new(crate::glide::Picture { key: 0xd1a0_0000_0000_0000 | dim as u64, w: pw, h: ph, rgba });
            vec![crate::glide::Sprite2D { pic, dst: [0.0, 0.0, w as f32, h as f32], clip: [0, 0, w as i32, h as i32], anchor: 2 }]
        } else {
            Vec::new()
        };
        // the HUD's pieces that follow the view's sides: a layer of their own
        let spread = crate::view::ext() > 0.5 && key.is_some_and(|k| SIDES.get().is_some_and(|f| f(&p.pixels, k, &mut p.sides)));
        if spread {
            for (m, s) in p.mask.iter_mut().zip(&p.sides) {
                *m &= !s;
            }
        }
        b.lfb_write((0, 0, w, h), &p.px, &p.mask, &[part], None, &sprites);
        if spread {
            let halves = [crate::glide::LfbPart { x1: w / 2, anchor: -1, ..part }, crate::glide::LfbPart { x0: w / 2, anchor: 1, ..part }];
            b.lfb_write((0, 0, w, h), &p.px, &p.sides, &halves, None, &[]);
        }
    }
    Some((w, h, pal))
}

/// `SR_VGA_DUMP` (diagnostics): the picture now and then, when it changed.
fn dump(p: &mut Presenter, w: u32, h: u32, pal: &[[u8; 3]; 256]) {
    if let Some((dir, every)) = &p.dump {
        if p.last_dump.elapsed().as_millis() as u64 >= *every && p.dumped < 2000 {
            p.last_dump = std::time::Instant::now();
            let mut hsh: u64 = 0xcbf2_9ce4_8422_2325;
            for &v in p.pixels.iter().chain(pal.iter().flatten()) {
                hsh = (hsh ^ v as u64).wrapping_mul(0x0100_0000_01b3);
            }
            if hsh != p.last_hash {
                p.last_hash = hsh;
                let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
                for &i in &p.pixels {
                    ppm.extend_from_slice(&rgb8(pal[i as usize]));
                }
                let ms = crate::time::uptime().as_millis();
                let path = dir.join(format!("vga{:04}_{ms:07}ms.ppm", p.dumped));
                if let Err(e) = std::fs::write(&path, ppm) {
                    crate::warn!("VGA dump {}: {e}", path.display());
                }
                p.dumped += 1;
            }
        }
    }
}
