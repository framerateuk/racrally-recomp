//! RAC Rally's sound effects: the digital part of Miles AIL 3.50 on the native mixer.
//!
//! The game keeps eight channels (`86b40`) and brings them up to date in its 50 Hz tick (`1f59f`): rate, volume, pan,
//! start and stop, all through AIL. Its sounds are headerless PCM in its own memory: signed 8-bit mono for what is
//! loaded with a stage (made from the 16-bit files as they load), 16-bit for the menus and the films. A film's sound
//! is one sample, whole in memory before the picture starts. The crowd, the finish and the cars' descriptions are
//! streamed: two buffers that the game fills in turn (`1f384`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Machine;
use crate::cpu::HookFrame;
use crate::hooks::HookResult;
use crate::mem;

const SMP_DONE: u32 = 2;
const SMP_PLAYING: u32 = 4;
const SMP_STOPPED: u32 = 8;
/// The rate the game sets for the driver (`AIL_set_preference(DIG_MIXER_RATE)`).
const MIX_RATE: u32 = 22_050;
/// The most the game asks for in one buffer.
const BUFFER: u32 = 0x2000;
/// The effects against the CD music as DOSBox plays them (a recording of the DOSBox package: a menu beep, the countdown
/// and the crowd at 0.92 of what AIL's own volumes give, the music at full level). `SR_SFX_GAIN` sets another.
const LEVEL: f32 = 0.92;

struct Sample {
    /// `DIG_F_*`: bit 0 = 16-bit, bit 1 = stereo.
    format: u32,
    signed: bool,
    address: u32,
    length: u32,
    rate: u32,
    volume: i32,
    pan: i32,
    loop_count: i32,
    loop_block: Option<(u32, u32)>,
    status: u32,
    voice: Option<u32>,
    /// Without a mixer: when a sample that plays once ends.
    ends: Option<Instant>,
    /// Streamed: where each buffer given so far ends (frames).
    buffers: Vec<u64>,
}

impl Sample {
    fn new() -> Sample {
        Sample {
            format: 0,
            signed: false,
            address: 0,
            length: 0,
            rate: 11_025,
            volume: 127,
            pan: 64,
            loop_count: 1,
            loop_block: None,
            status: SMP_DONE,
            voice: None,
            ends: None,
            buffers: Vec::new(),
        }
    }

    fn channels(&self) -> u32 {
        1 + (self.format >> 1 & 1)
    }

    fn frame_bytes(&self) -> u32 {
        self.channels() << (self.format & 1)
    }
}

#[derive(Default)]
struct State {
    driver: u32,
    master: Option<i32>,
    samples: HashMap<u32, Sample>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(STATE.lock().unwrap().get_or_insert_with(State::default))
}

type Handler = fn(&mut Machine, &mut HookFrame, u32) -> HookResult;

pub(super) fn install(m: &mut Machine) -> Result<(), String> {
    const LONG: &[u8] = &[0x53, 0x56, 0x57, 0x55, 0x81, 0xec];
    const SHORT: &[u8] = &[0x53, 0x57, 0x55, 0x81, 0xec];
    let functions: &[(&'static str, u32, &[u8], Handler)] = &[
        ("AIL_set_preference", 0x4dea0, LONG, nothing),
        ("AIL_install_DIG_INI", 0x4c980, LONG, install_driver),
        ("AIL_allocate_sample_handle", 0x4c6c0, LONG, allocate),
        ("AIL_init_sample", 0x4c440, SHORT, init),
        ("AIL_set_sample_address", 0x4c250, SHORT, set_address),
        ("AIL_set_sample_type", 0x4c180, SHORT, set_type),
        ("AIL_start_sample", 0x4c0d0, SHORT, start),
        ("AIL_stop_sample", 0x4c020, SHORT, stop),
        ("AIL_set_sample_playback_rate", 0x4be00, SHORT, set_rate),
        ("AIL_set_sample_volume", 0x4bd40, SHORT, set_volume),
        ("AIL_set_sample_pan", 0x4bc80, SHORT, set_pan),
        ("AIL_set_sample_loop_count", 0x4bbc0, SHORT, set_loop_count),
        ("AIL_set_sample_loop_block", 0x4baf0, SHORT, set_loop_block),
        ("AIL_sample_status", 0x4b9f0, LONG, status),
        ("AIL_set_digital_master_volume", 0x4b530, SHORT, set_master),
        ("AIL_minimum_sample_buffer_size", 0x4b090, SHORT, minimum_buffer),
        ("AIL_sample_buffer_ready", 0x4af90, LONG, buffer_ready),
        ("AIL_load_sample_buffer", 0x4aea0, SHORT, load_buffer),
    ];
    for &(name, at, prologue, handler) in functions {
        m.install_hook(name, at, prologue, handler)?;
    }
    if let Some(a) = m.audio.as_ref() {
        a.set_original_rate(MIX_RATE);
    }
    Ok(())
}

fn ret(f: &mut HookFrame, v: u32) -> HookResult {
    f.eax = v;
    HookResult::Return(0)
}

/// A handle: a zeroed block of this process's memory (the game never looks into it).
fn new_handle() -> u32 {
    Box::leak(Box::new([0u8; 256])).as_ptr() as usize as u32
}

fn nothing(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    ret(f, 0)
}

/// `AIL_install_DIG_INI(&driver)`: 0 = installed (the game's first choice: 16-bit stereo).
fn install_driver(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let out = f.stack(1);
    let h = with(|s| {
        if s.driver == 0 {
            s.driver = new_handle();
        }
        s.driver
    });
    if out != 0 {
        unsafe { mem::wr32(out, h) };
    }
    crate::info!("sound effects: the native mixer");
    ret(f, 0)
}

fn allocate(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let h = new_handle();
    with(|s| s.samples.insert(h, Sample::new()));
    ret(f, h)
}

/// The sample of a call's first argument.
fn on(m: &Machine, f: &mut HookFrame, op: impl FnOnce(&Option<sr_audio::Audio>, &mut Sample, i32) -> u32) -> HookResult {
    let h = f.stack(1);
    let r = with(|s| {
        let master = s.master.unwrap_or(127);
        s.samples.get_mut(&h).map(|smp| op(&m.audio, smp, master))
    });
    if r.is_none() {
        crate::debug!("Miles: unknown sample handle {h:#x}");
    }
    ret(f, r.unwrap_or(0))
}

fn silence(a: &Option<sr_audio::Audio>, smp: &mut Sample) {
    if let (Some(a), Some(v)) = (a, smp.voice.take()) {
        a.stop(v);
    }
    smp.ends = None;
    smp.buffers.clear();
}

fn level() -> f32 {
    static G: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *G.get_or_init(|| std::env::var("SR_SFX_GAIN").ok().and_then(|v| v.parse().ok()).unwrap_or(LEVEL))
}

/// AIL's volume tables (`524a0`): volume and master 0..127, pan 0..127 with both sides full in the middle.
fn gains(volume: i32, pan: i32, master: i32) -> (f32, f32) {
    let v = volume.clamp(0, 127) * master.clamp(0, 127) / 127;
    let v = if v == 0 { 0.0 } else { (v + 1) as f32 / 128.0 } * level();
    let side = |x: i32| if x >= 63 { 1.0 } else { x as f32 / 64.0 };
    let pan = pan.clamp(0, 127);
    (v * side(127 - pan), v * side(pan))
}

fn update(a: &Option<sr_audio::Audio>, smp: &Sample, master: i32) {
    if let (Some(a), Some(id)) = (a, smp.voice) {
        let (l, r) = gains(smp.volume, smp.pan, master);
        let rate = smp.rate.max(1);
        a.update_voice(id, |v| (v.left, v.right, v.rate) = (l, r, rate));
    }
}

/// Headerless PCM as -1..1.
fn decode(bytes: &[u8], format: u32, signed: bool) -> Vec<f32> {
    match (format & 1 != 0, signed) {
        (true, true) => bytes.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect(),
        (true, false) => bytes.chunks_exact(2).map(|c| (u16::from_le_bytes([c[0], c[1]]) as f32 - 32768.0) / 32768.0).collect(),
        (false, true) => bytes.iter().map(|&b| b as i8 as f32 / 128.0).collect(),
        (false, false) => bytes.iter().map(|&b| (b as f32 - 128.0) / 128.0).collect(),
    }
}

fn play(a: &sr_audio::Audio, smp: &Sample, master: i32, samples: Vec<f32>, looping: bool, loop_start: u32, open: bool) -> u32 {
    let (left, right) = gains(smp.volume, smp.pan, master);
    a.play(sr_audio::Voice {
        id: 0,
        samples: Arc::new(samples),
        channels: smp.channels(),
        rate: smp.rate.max(1),
        pos: 0.0,
        left,
        right,
        looping,
        loop_start,
        open,
    })
}

fn init(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    on(m, f, |a, smp, _| {
        silence(a, smp);
        *smp = Sample::new();
        0
    })
}

fn set_address(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let (address, length) = (f.stack(2), f.stack(3));
    on(m, f, |_, smp, _| {
        (smp.address, smp.length) = (address, length);
        0
    })
}

fn set_type(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let (format, flags) = (f.stack(2), f.stack(3));
    on(m, f, |_, smp, _| {
        (smp.format, smp.signed) = (format & 3, flags & 1 != 0);
        0
    })
}

fn start(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let handle = f.stack(1);
    on(m, f, |a, smp, master| {
        silence(a, smp);
        if smp.address == 0 || smp.length == 0 {
            return 0;
        }
        let size = smp.frame_bytes();
        let looping = smp.loop_count == 0;
        // a loop runs to the end of its block (the last byte in it)
        let (from, to) = match smp.loop_block {
            Some((from, to)) if looping => (from / size, smp.length.min(to.saturating_add(1))),
            _ => (0, smp.length),
        };
        let samples = decode(unsafe { mem::slice(smp.address, to) }, smp.format, smp.signed);
        let frames = to / size;
        crate::debug!(
            "sample {handle:#x}: start {:#x}, {frames} frames, format {}, {} Hz, volume {} pan {}{}",
            smp.address,
            smp.format,
            smp.rate,
            smp.volume,
            smp.pan,
            if looping { ", loop" } else { "" }
        );
        smp.status = SMP_PLAYING;
        match a {
            Some(a) => smp.voice = Some(play(a, smp, master, samples, looping, from, false)),
            None if !looping => smp.ends = Some(Instant::now() + Duration::from_secs_f64(frames as f64 / smp.rate.max(1) as f64)),
            None => {}
        }
        0
    })
}

fn stop(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    on(m, f, |a, smp, _| {
        silence(a, smp);
        if smp.status == SMP_PLAYING {
            smp.status = SMP_STOPPED;
        }
        0
    })
}

fn set_rate(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let v = f.stack(2);
    on(m, f, |a, smp, master| {
        smp.rate = v;
        update(a, smp, master);
        0
    })
}

fn set_volume(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let v = f.stack(2) as i32;
    on(m, f, |a, smp, master| {
        smp.volume = v;
        update(a, smp, master);
        0
    })
}

fn set_pan(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let v = f.stack(2) as i32;
    on(m, f, |a, smp, master| {
        smp.pan = v;
        update(a, smp, master);
        0
    })
}

fn set_loop_count(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let v = f.stack(2) as i32;
    on(m, f, |_, smp, _| {
        smp.loop_count = v;
        0
    })
}

fn set_loop_block(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let block = (f.stack(2), f.stack(3));
    on(m, f, |_, smp, _| {
        smp.loop_block = Some(block);
        0
    })
}

fn status(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    on(m, f, |a, smp, _| {
        let ended = match (a, smp.voice) {
            (Some(a), Some(id)) => !a.is_playing(id),
            (Some(_), None) => true,
            (None, _) => smp.ends.is_some_and(|t| Instant::now() >= t),
        };
        if smp.status == SMP_PLAYING && ended {
            smp.voice = None;
            smp.ends = None;
            smp.status = SMP_DONE;
        }
        smp.status
    })
}

fn set_master(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let v = f.stack(2) as i32;
    with(|s| {
        s.master = Some(v);
        for smp in s.samples.values() {
            update(&m.audio, smp, v);
        }
    });
    ret(f, 0)
}

fn minimum_buffer(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    ret(f, BUFFER)
}

/// Which of a stream's two buffers may be filled now, from where the buffers given so far end and how far it has
/// played (frames): they are filled in turn, each once it has been played.
fn free_buffer(ends: &[u64], played: u64) -> Option<u32> {
    let waiting = ends.iter().rev().take_while(|&&e| e > played).count();
    (waiting < 2).then_some(ends.len() as u32 & 1)
}

fn buffer_ready(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    on(m, f, |a, smp, _| {
        let mut played = u64::MAX;
        if let (Some(a), Some(id)) = (a, smp.voice) {
            a.update_voice(id, |v| played = v.pos as u64);
        }
        free_buffer(&smp.buffers, played).unwrap_or(u32::MAX)
    })
}

/// `AIL_load_sample_buffer(sample, buffer, address, length)`: nothing (length 0) ends the stream.
fn load_buffer(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let (address, length) = (f.stack(3), f.stack(4));
    on(m, f, |a, smp, master| {
        if length == 0 {
            // (the game goes on giving empty buffers until it closes the stream)
            if let (Some(a), Some(id)) = (a, smp.voice) {
                let mut open = false;
                a.update_voice(id, |v| open = std::mem::replace(&mut v.open, false));
                if open {
                    crate::debug!("stream: ends after {} buffers", smp.buffers.len());
                }
            }
            return 0;
        }
        let samples = decode(unsafe { mem::slice(address, length) }, smp.format, smp.signed);
        let end = smp.buffers.last().copied().unwrap_or(0) + (length / smp.frame_bytes()) as u64;
        smp.buffers.push(end);
        smp.status = SMP_PLAYING;
        if let Some(a) = a {
            match smp.voice {
                Some(id) => a.append(id, &samples),
                None => {
                    crate::debug!("stream: format {}, {} Hz, volume {} pan {}", smp.format, smp.rate, smp.volume, smp.pan);
                    smp.voice = Some(play(a, smp, master, samples, false, 0, true));
                }
            }
        }
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_are_full_in_the_middle() {
        let l = level();
        assert_eq!(gains(127, 64, 127), (l, l));
        assert_eq!(gains(127, 0, 127), (l, 0.0));
        assert_eq!(gains(127, 127, 127), (0.0, l));
        assert_eq!(gains(0, 64, 127), (0.0, 0.0));
        assert_eq!(gains(63, 64, 127), (l / 2.0, l / 2.0));
    }

    #[test]
    fn pcm_formats() {
        assert_eq!(decode(&[0x00, 0x80, 0x00, 0x40], 1, true), [-1.0, 0.5]);
        assert_eq!(decode(&[0x80, 0x40], 0, true), [-1.0, 0.5]);
        assert_eq!(decode(&[0x00, 0xc0], 0, false), [-1.0, 0.5]);
    }

    #[test]
    fn buffers_are_filled_in_turn() {
        assert_eq!(free_buffer(&[], u64::MAX), Some(0));
        assert_eq!(free_buffer(&[100], 0), Some(1));
        assert_eq!(free_buffer(&[100, 200], 99), None);
        assert_eq!(free_buffer(&[100, 200], 100), Some(0));
        assert_eq!(free_buffer(&[100, 200, 300], 150), None);
        assert_eq!(free_buffer(&[100, 200, 300], 200), Some(1));
    }
}
