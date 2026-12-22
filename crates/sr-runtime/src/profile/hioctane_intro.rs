//! Hi-Octane's intro film, played natively. On DOS the game runs `exec\intro.exe` (a program of its own, with its
//! own copy of Miles AIL) through `system()` before anything else; here that call plays the same film the same way:
//!
//! * the film: `DATA\INTRO.DAT`, an FLC (Bullfrog's 12-byte header, chunk `AF12h`: 548 frames of 320x200, 6-bit
//!   palettes), shown in mode 13h;
//! * the timing: the program's frame wait (`10c43`) loops until its 120 Hz tick count passes the script's delay
//!   (`A 8`), then zeroes it: one frame every 9 ticks, 13.3 a second (41 s in all);
//! * the sound: a script in the program (`319c8`, read by `10340` each frame, 7-byte entries: frame, command,
//!   argument) names samples of `SOUND\SOUND.DAT` (bank 2, `E 1`) and the music (`M 4`: `TINTRO2.XMI`, the 5th
//!   entry of `MUSIC.DAT`'s FM set), played as the program's sound code (`190c0`, `193a0`, `18e70`) does;
//! * a key (or a controller button: they arrive as keys) stops it, as the program's keyboard check (`107a1`).
//!
//! `system("exec\intro.exe -s")` (the game's no-sound setting) plays it silent; `SR_INTRO=0` skips it.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Machine;
use crate::miles;

const FILM: &str = "DATA\\INTRO.DAT";
const SOUNDS: &str = "SOUND\\SOUND.DAT";
const MUSIC: &str = "SOUND\\MUSIC.DAT";
const GTL_PREFIX: &str = "SOUND\\SAMPLE";
const TICK_HZ: f64 = 120.0;
/// The program's sample handles (`[31bac]`).
const HANDLES: usize = 10;
/// Sample quality 822 (8-bit 22 kHz, the best `SOUND.DAT` has): the 4th of its six sets; base rate 22050 Hz.
const SOUND_SET: usize = 3;
const BASE_RATE: u32 = 22050;
/// The music set of the FM drivers (the GTL suffix `f`): the 3rd of `MUSIC.DAT`'s four.
const MUSIC_SET: usize = 2;

/// The program's script (`319c8`): (frame, command, argument), in frame order.
const SCRIPT: &[(u16, u8, u32)] = &[
    (0, b'A', 8),
    (0, b'E', 1),
    (1, b'R', 8),
    (13, b'M', 4),
    (50, b'S', 11),
    (51, b'S', 6),
    (64, b'S', 11),
    (96, b'T', 8),
    (96, b'R', 13),
    (104, b'S', 2),
    (107, b'S', 1),
    (113, b'T', 2),
    (113, b'S', 2),
    (127, b'T', 2),
    (129, b'T', 1),
    (129, b'S', 3),
    (138, b'T', 3),
    (138, b'S', 9),
    (140, b'T', 13),
    (140, b'R', 14),
    (141, b'S', 5),
    (162, b'T', 14),
    (162, b'R', 13),
    (170, b'S', 7),
    (174, b'T', 7),
    (174, b'S', 4),
    (192, b'T', 13),
    (205, b'S', 11),
    (234, b'R', 13),
    (257, b'S', 3),
    (270, b'T', 3),
    (270, b'S', 9),
    (275, b'S', 11),
    (277, b'T', 13),
    (300, b'S', 12),
    (330, b'T', 12),
    (349, b'S', 4),
    (355, b'S', 11),
    (404, b'R', 8),
    (460, b'S', 3),
    (470, b'T', 3),
    (470, b'S', 9),
    (477, b'S', 11),
    (480, b'T', 8),
    (532, b'X', 4),
    (532, b'S', 10),
];

/// Play the intro; false if it could not be (no film, no screen).
pub fn play(m: &mut Machine, command: &str) -> bool {
    if std::env::var("SR_INTRO").as_deref() == Ok("0") {
        crate::info!("intro: skipped (SR_INTRO=0)");
        return false;
    }
    if !crate::vga::enabled() {
        return false;
    }
    let Some(film) = miles::read_game_file(m, FILM) else {
        crate::warn!("intro: {FILM} not found");
        return false;
    };
    let silent = command.to_ascii_lowercase().split_whitespace().any(|a| a == "-s" || a == "/s");
    let mut sound = if silent || std::env::var("SR_MILES").as_deref() == Ok("0") { None } else { m.audio.clone().map(Sound::new) };
    let t0 = Instant::now();
    let mut flc = match Flc::new(&film) {
        Ok(f) => f,
        Err(e) => {
            crate::warn!("intro: {FILM}: {e}");
            return false;
        }
    };
    crate::info!("intro: {} frames of {}x{}{}", flc.frames, flc.w, flc.h, if sound.is_some() { "" } else { ", silent" });

    crate::vga::set_bios_mode(0x13);
    let _ = crate::events::take_scancodes();
    let mut delay = 0u32;
    let mut step = 0usize;
    let mut run = |m: &mut Machine, frame: u16, delay: &mut u32, sound: &mut Option<Sound>| {
        while let Some(&(at, cmd, arg)) = SCRIPT.get(step) {
            if at != frame {
                break;
            }
            step += 1;
            match cmd {
                b'A' => *delay = arg,
                _ => {
                    if let Some(s) = sound.as_mut() {
                        s.command(m, cmd, arg);
                    }
                }
            }
        }
    };
    run(m, 0, &mut delay, &mut sound);
    let mut next: Option<Instant> = None;
    let mut stopped = false;
    for frame in 1..=flc.frames {
        run(m, frame, &mut delay, &mut sound);
        if let Err(e) = flc.next_frame() {
            crate::warn!("intro: frame {frame}: {e}");
            break;
        }
        if delay != 0 {
            if flc.palette_changed {
                flc.palette_changed = false;
                m.io_write(0x3c8, 1, 0);
                for &v in flc.palette.iter() {
                    m.io_write(0x3c9, 1, (v & 0x3f) as u32);
                }
            }
            let n = (flc.w * flc.h).min(crate::vga::WINDOW_SIZE as usize);
            unsafe { crate::mem::slice_mut(crate::vga::WINDOW, n as u32) }.copy_from_slice(&flc.pixels[..n]);
            crate::vga::frame();
        }
        crate::stop_point(m);
        // the frame wait: `delay + 1` ticks from the end of the last one
        let period = Duration::from_secs_f64((delay + 1) as f64 / TICK_HZ);
        let now = Instant::now();
        let base = next.filter(|d| now.saturating_duration_since(*d) < Duration::from_millis(100)).unwrap_or(now);
        let deadline = base + period;
        next = Some(deadline);
        if deadline > now {
            std::thread::sleep(deadline - now);
        }
        if crate::events::take_scancodes().iter().any(|&sc| sc < 0x80) {
            crate::info!("intro: stopped by a key at frame {frame}");
            stopped = true;
            break;
        }
    }
    if let Some(s) = sound.as_mut() {
        s.shutdown();
    }
    // the program's exit: the screen back to text mode, as its DOS/4GW run-time leaves it
    crate::vga::set_bios_mode(0x03);
    let _ = crate::events::take_scancodes();
    crate::info!("intro: done in {:.1} s{}", t0.elapsed().as_secs_f64(), if stopped { " (stopped)" } else { "" });
    true
}

// ---- the film ----

struct Flc<'a> {
    d: &'a [u8],
    pos: usize,
    frames: u16,
    w: usize,
    h: usize,
    pixels: Vec<u8>,
    /// 6-bit DAC values, as the program sends them.
    palette: [u8; 768],
    palette_changed: bool,
}

fn rd16(d: &[u8], p: usize) -> Result<u16, String> {
    d.get(p..p + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| "data cut short".to_string())
}

fn rd32(d: &[u8], p: usize) -> Result<u32, String> {
    d.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "data cut short".to_string())
}

impl<'a> Flc<'a> {
    fn new(d: &'a [u8]) -> Result<Flc<'a>, String> {
        // Bullfrog's header: size 12, AF12h, frames, width, height (the standard one is 128 bytes)
        let size = rd32(d, 0)? as usize;
        if rd16(d, 4)? != 0xaf12 || size < 12 {
            return Err("not a Bullfrog FLC (AF12h)".into());
        }
        let (frames, w, h) = (rd16(d, 6)?, rd16(d, 8)? as usize, rd16(d, 10)? as usize);
        if w == 0 || h == 0 || w * h > 640 * 480 {
            return Err(format!("odd size {w}x{h}"));
        }
        Ok(Flc { d, pos: size, frames, w, h, pixels: vec![0; w * h], palette: [0; 768], palette_changed: false })
    }

    fn next_frame(&mut self) -> Result<(), String> {
        let d = self.d;
        let size = rd32(d, self.pos)? as usize;
        let kind = rd16(d, self.pos + 4)?;
        if size < 16 || self.pos + size > d.len() {
            return Err(format!("frame chunk {kind:04x}h of {size} bytes at {:#x}", self.pos));
        }
        let start = self.pos;
        self.pos += size;
        if kind != 0xf1fa {
            return Ok(());
        }
        let chunks = rd16(d, start + 6)?;
        let mut p = start + 16;
        for _ in 0..chunks {
            let csize = rd32(d, p)? as usize;
            let ctype = rd16(d, p + 4)?;
            if csize < 6 || p + csize > start + size {
                return Err(format!("chunk {ctype} of {csize} bytes"));
            }
            let body = &d[p + 6..p + csize];
            match ctype {
                4 | 11 => self.color(body)?,
                7 => self.delta_flc(body)?,
                12 => self.delta_fli(body)?,
                13 => self.pixels.fill(0),
                15 => self.brun(body)?,
                16 => {
                    let n = self.pixels.len().min(body.len());
                    self.pixels[..n].copy_from_slice(&body[..n]);
                }
                _ => {}
            }
            p += csize;
        }
        Ok(())
    }

    /// COLOR_256 / COLOR_64: packets of (skip, count) entries.
    fn color(&mut self, b: &[u8]) -> Result<(), String> {
        let packets = rd16(b, 0)?;
        let (mut p, mut i) = (2usize, 0usize);
        for _ in 0..packets {
            let skip = *b.get(p).ok_or("palette cut short")? as usize;
            let count = match *b.get(p + 1).ok_or("palette cut short")? {
                0 => 256,
                c => c as usize,
            };
            p += 2;
            i += skip;
            for _ in 0..count {
                if i < 256 {
                    let rgb = b.get(p..p + 3).ok_or("palette cut short")?;
                    self.palette[i * 3..i * 3 + 3].copy_from_slice(rgb);
                }
                p += 3;
                i += 1;
            }
        }
        self.palette_changed = true;
        Ok(())
    }

    /// BYTE_RUN: every line in runs (count > 0: one byte repeated; < 0: bytes copied).
    fn brun(&mut self, b: &[u8]) -> Result<(), String> {
        let mut p = 0usize;
        let byte = |p: &mut usize| -> Result<u8, String> {
            let v = *b.get(*p).ok_or("BRUN cut short")?;
            *p += 1;
            Ok(v)
        };
        for y in 0..self.h {
            p += 1; // the packet count (unused: the line's width says when it ends)
            let line = &mut self.pixels[y * self.w..(y + 1) * self.w];
            let mut x = 0usize;
            while x < self.w {
                let c = byte(&mut p)? as i8;
                if c >= 0 {
                    let v = byte(&mut p)?;
                    let n = (c as usize).min(self.w - x);
                    line[x..x + n].fill(v);
                    x += c as usize;
                } else {
                    for _ in 0..(-(c as i32)) as usize {
                        let v = byte(&mut p)?;
                        if x < self.w {
                            line[x] = v;
                        }
                        x += 1;
                    }
                }
            }
        }
        Ok(())
    }

    /// DELTA_FLC (SS2): lines of word packets.
    fn delta_flc(&mut self, b: &[u8]) -> Result<(), String> {
        let lines = rd16(b, 0)?;
        let mut p = 2usize;
        let mut y = 0usize;
        for _ in 0..lines {
            let packets = loop {
                let w = rd16(b, p)?;
                p += 2;
                match w >> 14 {
                    3 => y += 0x10000 - w as usize, // a negative count: lines skipped
                    2 => {
                        // the line's last pixel
                        if y < self.h {
                            self.pixels[y * self.w + self.w - 1] = w as u8;
                        }
                    }
                    _ => break w as usize,
                }
            };
            let mut x = 0usize;
            for _ in 0..packets {
                x += *b.get(p).ok_or("SS2 cut short")? as usize;
                let c = *b.get(p + 1).ok_or("SS2 cut short")? as i8;
                p += 2;
                if c >= 0 {
                    let n = c as usize * 2;
                    let src = b.get(p..p + n).ok_or("SS2 cut short")?;
                    self.put(x, y, src);
                    p += n;
                    x += n;
                } else {
                    let pair = [*b.get(p).ok_or("SS2 cut short")?, *b.get(p + 1).ok_or("SS2 cut short")?];
                    p += 2;
                    for _ in 0..(-(c as i32)) {
                        self.put(x, y, &pair);
                        x += 2;
                    }
                }
            }
            y += 1;
        }
        Ok(())
    }

    /// DELTA_FLI (LC): byte packets from a first line.
    fn delta_fli(&mut self, b: &[u8]) -> Result<(), String> {
        let first = rd16(b, 0)? as usize;
        let lines = rd16(b, 2)? as usize;
        let mut p = 4usize;
        for y in first..first + lines {
            let packets = *b.get(p).ok_or("LC cut short")?;
            p += 1;
            let mut x = 0usize;
            for _ in 0..packets {
                x += *b.get(p).ok_or("LC cut short")? as usize;
                let c = *b.get(p + 1).ok_or("LC cut short")? as i8;
                p += 2;
                if c >= 0 {
                    let n = c as usize;
                    let src = b.get(p..p + n).ok_or("LC cut short")?;
                    self.put(x, y, src);
                    p += n;
                    x += n;
                } else {
                    let v = *b.get(p).ok_or("LC cut short")?;
                    p += 1;
                    for _ in 0..(-(c as i32)) {
                        self.put(x, y, &[v]);
                        x += 1;
                    }
                }
            }
        }
        Ok(())
    }

    fn put(&mut self, x: usize, y: usize, src: &[u8]) {
        if y >= self.h || x >= self.w {
            return;
        }
        let n = src.len().min(self.w - x);
        let at = y * self.w + x;
        self.pixels[at..at + n].copy_from_slice(&src[..n]);
    }
}

// ---- the sound ----

/// A bank of `SOUND.DAT` / `MUSIC.DAT`: the index at the end (its offset in the last 4 bytes): a count of banks
/// per set (u16 each), then per bank 16 bytes per set: directory offset, data offset, directory size, data size.
/// Directory entries are 32 bytes (name, the item's offset in the data at +12h, its size at +1Ah); either part
/// may be RNC-packed.
fn load_bank(file: &[u8], sets: usize, set: usize, bank: usize) -> Result<(Vec<u8>, Vec<u8>), String> {
    let index = rd32(file, file.len().checked_sub(4).ok_or("empty")?)? as usize;
    let count = rd16(file, index + 2 * set)? as usize;
    if bank >= count {
        return Err(format!("no bank {} in set {set} ({count})", bank + 1));
    }
    let rec = index + 2 * sets + bank * 16 * sets + 16 * set;
    let (dir_at, data_at, dir_len, data_len) =
        (rd32(file, rec)? as usize, rd32(file, rec + 4)? as usize, rd32(file, rec + 8)? as usize, rd32(file, rec + 12)? as usize);
    let part = |at: usize, len: usize| -> Result<Vec<u8>, String> {
        let rest = file.get(at..).ok_or("part beyond the file")?;
        if crate::rnc::is_packed(rest) {
            crate::rnc::unpack(rest)
        } else {
            rest.get(..len).map(|b| b.to_vec()).ok_or_else(|| "part cut short".to_string())
        }
    };
    Ok((part(dir_at, dir_len)?, part(data_at, data_len)?))
}

/// Item `i` of a bank: its bytes in the data.
fn bank_item(dir: &[u8], data: &[u8], i: usize) -> Option<Vec<u8>> {
    let e = dir.get(i * 32..i * 32 + 32)?;
    let off = u32::from_le_bytes(e[0x12..0x16].try_into().unwrap()) as usize;
    let len = u32::from_le_bytes(e[0x1a..0x1e].try_into().unwrap()) as usize;
    let end = if len == 0 { data.len() } else { (off + len).min(data.len()) };
    data.get(off..end).map(|b| b.to_vec())
}

struct Handle {
    voice: Option<u32>,
    id: u32,
}

struct Sound {
    audio: sr_audio::Audio,
    samples: Vec<Option<Arc<Vec<f32>>>>,
    handles: Vec<Handle>,
    music: Option<(Arc<Mutex<sr_miles::Music>>, usize)>,
    music_tried: bool,
}

impl Sound {
    fn new(audio: sr_audio::Audio) -> Sound {
        Sound { audio, samples: Vec::new(), handles: (0..HANDLES).map(|_| Handle { voice: None, id: 0 }).collect(), music: None, music_tried: false }
    }

    fn playing(&self, h: &Handle) -> bool {
        h.voice.is_some_and(|v| self.audio.is_playing(v))
    }

    fn command(&mut self, m: &mut Machine, cmd: u8, arg: u32) {
        match cmd {
            b'E' => self.load_samples(m, arg as usize),
            b'R' => self.play(arg, true),
            b'S' if arg == 0 => self.stop_all(),
            b'S' => self.play(arg, false),
            b'T' if arg == 0 => self.stop_all(),
            b'T' => self.stop(arg),
            b'M' | b'L' => self.start_music(m, arg as usize),
            b'X' => self.stop_music(),
            _ => crate::debug!("intro: script command {} {arg} not used here", cmd as char),
        }
    }

    /// `E n` (`185e0`): bank n + 1 of the sample set.
    fn load_samples(&mut self, m: &Machine, n: usize) {
        let Some(file) = miles::read_game_file(m, SOUNDS) else {
            crate::warn!("intro: {SOUNDS} not found");
            return;
        };
        match load_bank(&file, 6, SOUND_SET, n) {
            Ok((dir, data)) => {
                self.samples = (0..dir.len() / 32)
                    .map(|i| bank_item(&dir, &data, i).and_then(|f| miles::wav(&f)).map(|(s, _, _)| Arc::new(s)))
                    .collect();
                crate::debug!("intro: {} samples (bank {})", self.samples.len(), n + 1);
            }
            Err(e) => crate::warn!("intro: {SOUNDS}: {e}"),
        }
    }

    /// `R n` (mode 2: unless it is playing already, looped 256 times) and `S n` (mode 1: once): the first handle
    /// that is free; volume 127, the centre, 22050 Hz.
    fn play(&mut self, id: u32, looped: bool) {
        let Some(Some(data)) = self.samples.get(id as usize).cloned() else { return };
        if looped && self.handles.iter().any(|h| h.id == id && self.playing(h)) {
            return;
        }
        let Some(slot) = (0..self.handles.len()).find(|&i| !self.playing(&self.handles[i])) else { return };
        let g = miles::sfx_gain();
        let voice = self.audio.play(sr_audio::Voice {
            id: 0,
            samples: data,
            channels: 1,
            rate: BASE_RATE,
            pos: 0.0,
            left: g,
            right: g,
            looping: looped,
            loop_start: 0,
            open: false,
        });
        self.handles[slot] = Handle { voice: Some(voice), id };
    }

    fn stop(&mut self, id: u32) {
        for h in self.handles.iter_mut().filter(|h| h.id == id) {
            if let Some(v) = h.voice.take() {
                self.audio.stop(v);
            }
        }
    }

    fn stop_all(&mut self) {
        for h in self.handles.iter_mut() {
            if let Some(v) = h.voice.take() {
                self.audio.stop(v);
            }
        }
    }

    /// The FM driver, its timbres and `MUSIC.DAT`'s FM set (bank 1), loaded at the first music command.
    fn load_music(&mut self, m: &Machine) -> Option<(Arc<Mutex<sr_miles::Music>>, Vec<u8>, Vec<u8>)> {
        let name = miles::mdi_driver();
        let driver = miles::read_game_file(m, &format!("SOUND\\{name}"))?;
        let file = miles::read_game_file(m, MUSIC)?;
        let (dir, data) = load_bank(&file, 4, MUSIC_SET, 0).map_err(|e| crate::warn!("intro: {MUSIC}: {e}")).ok()?;
        let mut music = sr_miles::Music::new(&driver, miles::gtl_files(m, GTL_PREFIX), sr_audio::RATE, miles::PREFS)
            .map_err(|e| crate::warn!("intro: {name}: {e}"))
            .ok()?;
        music.drv.on_trigger = Some(trigger);
        music.gain = miles::music_gain();
        Some((Arc::new(Mutex::new(music)), dir, data))
    }

    /// `M n` (`18e70`): piece n of the set, from the start, at volume 127, every channel's controllers reset
    /// first (bank 0, volume 0, pitch bend centred, expression 127, modulation, reverb and chorus 0).
    fn start_music(&mut self, m: &Machine, n: usize) {
        if self.music_tried {
            return;
        }
        self.music_tried = true;
        let Some((music, dir, data)) = self.load_music(m) else { return };
        let Some(image) = bank_item(&dir, &data, n) else {
            crate::warn!("intro: no music piece {n}");
            return;
        };
        let name = String::from_utf8_lossy(dir[n * 32..n * 32 + 12].split(|&b| b == 0).next().unwrap_or(&[])).to_string();
        {
            let mut mu = music.lock().unwrap();
            let d = &mut mu.drv;
            let Some(i) = d.allocate_sequence() else { return };
            if d.init_sequence(i, &image, 0) == 0 {
                crate::warn!("intro: music {name}: not an XMIDI file");
                return;
            }
            for ch in 0..16 {
                for (status, d1, d2) in [(0xb0, 0, 0), (0xb0, 7, 0), (0xe0, 0, 0x40), (0xb0, 11, 127), (0xb0, 1, 0), (0xb0, 91, 0), (0xb0, 93, 0)] {
                    d.send_channel_voice_message(Some(i), status | ch, d1, d2);
                }
            }
            d.start_sequence(i);
            d.flush();
            for e in d.errors.drain(..) {
                crate::warn!("intro music: {e}");
            }
            self.music = Some((music.clone(), i));
        }
        self.audio.set_music(Some(Box::new(miles::MusicStream(music))));
        crate::debug!("intro: music {name}");
    }

    /// `X` (`19410`): the music stopped.
    fn stop_music(&mut self) {
        if let Some((music, i)) = &self.music {
            let mut mu = music.lock().unwrap();
            mu.drv.stop_sequence(*i);
            mu.drv.end_sequence(*i);
            mu.drv.flush();
        }
    }

    /// The program's exit (AIL shut down): every sound stops.
    fn shutdown(&mut self) {
        self.stop_all();
        self.stop_music();
        if self.music.take().is_some() {
            self.audio.set_music(None);
        }
    }
}

/// The program's trigger callback (`18de0`), as the game's: 0 mutes the channel (expression 0); 1 stops the
/// sequence, sends bank select 1 on the channel and resumes it.
fn trigger(d: &mut sr_miles::Driver, seq: usize, ch: i32, value: i32) {
    match value {
        0 => d.send_channel_voice_message(Some(seq), 0xb0 | ch, 11, 0),
        1 => {
            d.stop_sequence(seq);
            d.send_channel_voice_message(Some(seq), 0xb0 | ch, 0, 1);
            d.resume_sequence(seq);
        }
        _ => {}
    }
}
