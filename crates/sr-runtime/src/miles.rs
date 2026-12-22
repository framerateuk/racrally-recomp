//! Miles AIL 3 (Hi-Octane) replaced at API level: the game's calls into AIL's sample and XMIDI functions go to
//! the native mixer and to `sr_miles` (AIL's sequencer, the game's own FM driver `SBPRO2.MDI` run in a real-mode
//! interpreter, Nuked OPL3), as `sos_digi` does for HMI.
//!
//! The game finds its drivers as on DOS with no `DIG.INI` / `MDI.INI` (the DOSBox package): it tries the
//! driver files of its lists in turn. Here only the ones DOSBox's Sound Blaster 16 gave it load: `SB16.DIG`
//! (digital, its best quality 1644: 16-bit 44.1 kHz samples) and `SBPRO2.MDI` (music on the FM chip; its
//! name picks the FM arrangements of `MUSIC.DAT`). Every function is a cdecl call (arguments on the stack,
//! result in EAX) that starts with the debug wrapper's prologue, checked before it is replaced.
//!
//! Handles are blocks of this process's memory (the guest's address space), never read by the game itself.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use crate::Machine;
use crate::cpu::HookFrame;
use crate::hooks::HookResult;
use crate::mem;

const SMP_DONE: u32 = 2;
const SMP_PLAYING: u32 = 4;

/// The drivers that load (DOSBox's Sound Blaster 16): `SR_MDI` names another FM driver (`OPL3.MDI`, `ADLIB.MDI`).
const DIG_DRIVER: &str = "SB16.DIG";
pub(crate) const MDI_DRIVER: &str = "SBPRO2.MDI";

/// AIL's preferences as this game leaves them (its defaults in the exe's table).
pub(crate) const PREFS: sr_miles::Prefs = sr_miles::Prefs {
    service_rate: 120,
    sequences: 8,
    default_volume: 127,
    quant_advance: 1,
    allow_loop_branching: false,
    default_bend_range: 12,
};

/// The function prologues: debug wrappers that start with `push`es and either the API lock's address
/// (`mov edx, [16a754]`) or the first argument (`mov esi, [esp+n]`).
#[derive(Clone, Copy)]
enum Pro {
    /// push esi / push edi / push ebp / mov edx, [lock]
    P3Lock,
    /// push edi / push ebp / mov edx, [lock]
    P2Lock,
    /// push esi / push edi / push ebp / mov esi, [esp+10h]
    P3Arg,
    /// push esi / push ebp / mov esi, [esp+0ch]
    P2Arg,
}

const LOCK: u32 = 0x16a754;

fn prologue(m: &Machine, p: Pro) -> Vec<u8> {
    let lock = m.img.link(LOCK).to_le_bytes();
    match p {
        Pro::P3Lock => [0x56, 0x57, 0x55, 0x8b, 0x15].into_iter().chain(lock).collect(),
        Pro::P2Lock => [0x57, 0x55, 0x8b, 0x15].into_iter().chain(lock).collect(),
        Pro::P3Arg => vec![0x56, 0x57, 0x55, 0x8b, 0x74, 0x24, 0x10],
        Pro::P2Arg => vec![0x56, 0x55, 0x8b, 0x74, 0x24, 0x0c],
    }
}

type H = crate::hooks::Handler;

/// The functions replaced: (name, link address, prologue, handler).
const FUNCTIONS: &[(&str, u32, Pro, H)] = &[
    ("AIL_install_DIG_INI", 0x5fbb0, Pro::P3Lock, no_ini),
    ("AIL_install_DIG_driver_file", 0x5fcc0, Pro::P3Arg, install_dig),
    ("AIL_uninstall_DIG_driver", 0x5fde0, Pro::P2Lock, uninstall_dig),
    ("AIL_allocate_sample_handle", 0x5fe60, Pro::P2Arg, allocate_sample),
    ("AIL_release_sample_handle", 0x60090, Pro::P2Lock, release_sample),
    ("AIL_init_sample", 0x60110, Pro::P2Lock, init_sample),
    ("AIL_set_sample_file", 0x60190, Pro::P3Arg, set_sample_file),
    ("AIL_start_sample", 0x603f0, Pro::P2Lock, start_sample),
    ("AIL_end_sample", 0x60570, Pro::P2Lock, end_sample),
    ("AIL_set_sample_playback_rate", 0x605f0, Pro::P2Lock, set_sample_rate),
    ("AIL_set_sample_volume", 0x60680, Pro::P2Lock, set_sample_volume),
    ("AIL_set_sample_pan", 0x60710, Pro::P2Lock, set_sample_pan),
    ("AIL_set_sample_loop_count", 0x607a0, Pro::P2Lock, set_sample_loop_count),
    ("AIL_sample_status", 0x60830, Pro::P2Arg, sample_status),
    ("AIL_active_sample_count", 0x61950, Pro::P2Arg, active_sample_count),
    ("AIL_install_MDI_INI", 0x61a60, Pro::P3Lock, no_ini),
    ("AIL_install_MDI_driver_file", 0x61b70, Pro::P3Arg, install_mdi),
    ("AIL_uninstall_MDI_driver", 0x61c90, Pro::P2Lock, uninstall_mdi),
    ("AIL_allocate_sequence_handle", 0x61d10, Pro::P2Arg, allocate_sequence),
    ("AIL_init_sequence", 0x61ea0, Pro::P3Arg, init_sequence),
    ("AIL_start_sequence", 0x61fc0, Pro::P2Lock, start_sequence),
    ("AIL_stop_sequence", 0x62040, Pro::P2Lock, stop_sequence),
    ("AIL_resume_sequence", 0x620c0, Pro::P2Lock, resume_sequence),
    ("AIL_end_sequence", 0x62140, Pro::P2Lock, end_sequence),
    ("AIL_set_sequence_volume", 0x62260, Pro::P3Lock, set_sequence_volume),
    ("AIL_sequence_status", 0x62390, Pro::P2Arg, sequence_status),
    ("AIL_set_GTL_filename_prefix", 0x628f0, Pro::P2Lock, set_gtl_prefix),
    ("AIL_register_trigger_callback", 0x63310, Pro::P3Arg, register_trigger_callback),
    ("AIL_send_channel_voice_message", 0x63d40, Pro::P3Lock, send_voice_message),
];

/// The game's trigger callback (`5d980`) and the flags it sets: done in the sequencer (`trigger`).
const TRIGGER_CALLBACK: u32 = 0x5d980;
const TRIGGER_FLAG: u32 = 0xb6bc6;
const CHANNEL_MUTED: u32 = 0x16a740;
static TRIGGER_FLAG_AT: AtomicU32 = AtomicU32::new(0);
static CHANNEL_MUTED_AT: AtomicU32 = AtomicU32::new(0);

pub fn install(m: &mut Machine) -> Result<(), String> {
    for &(name, at, pro, handler) in FUNCTIONS {
        let expect = prologue(m, pro);
        m.install_hook(name, at, &expect, handler)?;
    }
    TRIGGER_FLAG_AT.store(m.img.link(TRIGGER_FLAG), Ordering::Relaxed);
    CHANNEL_MUTED_AT.store(m.img.link(CHANNEL_MUTED), Ordering::Relaxed);
    *STATE.lock().unwrap() = Some(Miles::default());
    crate::info!("Miles AIL: {} functions replaced (samples on the mixer, music on {MDI_DRIVER})", FUNCTIONS.len());
    Ok(())
}

struct Sample {
    data: Option<Arc<Vec<f32>>>,
    channels: u32,
    rate: u32,
    volume: i32,
    pan: i32,
    loop_count: i32,
    status: u32,
    voice: Option<u32>,
    /// No audio device: when a sample that plays once ends.
    ends: Option<std::time::Instant>,
}

impl Sample {
    fn new() -> Sample {
        Sample { data: None, channels: 1, rate: 11025, volume: 127, pan: 64, loop_count: 1, status: SMP_DONE, voice: None, ends: None }
    }
}

#[derive(Default)]
struct Miles {
    dig: u32,
    samples: HashMap<u32, Sample>,
    /// Decoded sample files by (address, size, content hash).
    decoded: HashMap<(u32, u32, u64), (Arc<Vec<f32>>, u32, u32)>,
    gtl_prefix: String,
    mdi: u32,
    music: Option<Arc<Mutex<sr_miles::Music>>>,
    /// Sequence handles: their index in the sequencer.
    seqs: HashMap<u32, usize>,
}

static STATE: Mutex<Option<Miles>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Miles) -> R) -> R {
    f(STATE.lock().unwrap().get_or_insert_with(Miles::default))
}

/// A handle: a zeroed block of this process's memory, as the guest sees it.
fn new_handle() -> u32 {
    Box::leak(Box::new([0u8; 256])).as_ptr() as usize as u32
}

fn ret(f: &mut HookFrame, v: u32) -> HookResult {
    f.eax = v;
    HookResult::Return(0)
}

fn arg_name(addr: u32) -> String {
    if addr == 0 {
        return String::new();
    }
    String::from_utf8_lossy(&unsafe { mem::cstr(addr, 260) }).to_string()
}

pub(crate) fn base_name(path: &str) -> String {
    path.rsplit(['\\', '/', ':']).next().unwrap_or(path).to_ascii_uppercase()
}

/// A file of the game, by a DOS path (relative to its current directory).
pub(crate) fn read_game_file(m: &Machine, path: &str) -> Option<Vec<u8>> {
    match m.vfs.lookup(&m.vfs.absolute(path.as_bytes()))? {
        crate::vfs::Node::HostFile(p) => std::fs::read(p).ok(),
        _ => None,
    }
}

fn no_ini(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    ret(f, 0)
}

// ---- digital ----

fn install_dig(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let name = base_name(&arg_name(f.stack(1)));
    if name != DIG_DRIVER {
        crate::debug!("AIL_install_DIG_driver_file({name}): not loaded");
        return ret(f, 0);
    }
    let h = with(|s| {
        if s.dig == 0 {
            s.dig = new_handle();
        }
        s.dig
    });
    crate::info!("AIL_install_DIG_driver_file({name}): the native mixer");
    ret(f, h)
}

fn uninstall_dig(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    // the game installs it twice (a probe, then with its settings): the samples stay
    let audio = m.audio.clone();
    with(|s| {
        for smp in s.samples.values_mut() {
            stop_voice(&audio, smp);
        }
    });
    ret(f, 0)
}

fn allocate_sample(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let h = new_handle();
    with(|s| s.samples.insert(h, Sample::new()));
    ret(f, h)
}

fn release_sample(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let h = f.stack(1);
    let audio = m.audio.clone();
    with(|s| {
        if let Some(mut smp) = s.samples.remove(&h) {
            stop_voice(&audio, &mut smp);
        }
    });
    ret(f, 0)
}

fn stop_voice(audio: &Option<sr_audio::Audio>, smp: &mut Sample) {
    if let (Some(a), Some(v)) = (audio, smp.voice.take()) {
        a.stop(v);
    }
    smp.ends = None;
}

fn sample_op(m: &mut Machine, f: &mut HookFrame, op: impl FnOnce(&Option<sr_audio::Audio>, &mut Sample) -> u32) -> HookResult {
    let h = f.stack(1);
    let audio = m.audio.clone();
    let r = with(|s| s.samples.get_mut(&h).map(|smp| op(&audio, smp)));
    if r.is_none() {
        crate::debug!("Miles: unknown sample handle {h:#x}");
    }
    ret(f, r.unwrap_or(0))
}

fn init_sample(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    sample_op(m, f, |a, smp| {
        stop_voice(a, smp);
        *smp = Sample::new();
        0
    })
}

/// `AIL_set_sample_file(sample, file image, block)`: a `.WAV` (PCM) or `.VOC` image; 1 when it is one.
fn set_sample_file(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let image = f.stack(2);
    let parsed = with(|s| decode_file(s, image));
    sample_op(m, f, |a, smp| {
        stop_voice(a, smp);
        smp.status = SMP_DONE;
        match &parsed {
            Some((data, channels, rate)) => {
                smp.data = Some(data.clone());
                smp.channels = *channels;
                smp.rate = *rate;
                1
            }
            None => {
                smp.data = None;
                0
            }
        }
    })
}

fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf29ce484222325u64, |h, &x| (h ^ x as u64).wrapping_mul(0x100000001b3))
}

/// A sample file image in guest memory: (samples, channels, rate).
fn decode_file(s: &mut Miles, image: u32) -> Option<(Arc<Vec<f32>>, u32, u32)> {
    if image == 0 {
        return None;
    }
    let head = unsafe { mem::slice(image, 12) };
    let (fmt, data) = if &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        let total = u32::from_le_bytes(head[4..8].try_into().unwrap()).min(64 << 20) + 8;
        let file = unsafe { mem::slice(image, total) };
        let mut p = 12usize;
        let (mut fmt, mut data) = (None, None);
        while p + 8 <= file.len() {
            let len = u32::from_le_bytes(file[p + 4..p + 8].try_into().unwrap()) as usize;
            let body = &file[p + 8..(p + 8 + len).min(file.len())];
            match &file[p..p + 4] {
                b"fmt " if body.len() >= 16 => {
                    let tag = u16::from_le_bytes([body[0], body[1]]);
                    let ch = u16::from_le_bytes([body[2], body[3]]) as u32;
                    let rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
                    let bits = u16::from_le_bytes([body[14], body[15]]) as u32;
                    fmt = (tag == 1).then_some((ch.max(1), rate, bits));
                }
                b"data" => data = Some((image + p as u32 + 8, body.len() as u32)),
                _ => {}
            }
            p += 8 + len + (len & 1);
        }
        (fmt?, data?)
    } else if unsafe { mem::slice(image, 19) } == b"Creative Voice File" {
        // the first sound-data block (type 1: rate code, codec 0 = 8-bit unsigned)
        let first = u16::from_le_bytes(unsafe { mem::slice(image + 20, 2) }.try_into().unwrap()) as u32;
        let b = unsafe { mem::slice(image + first, 6) };
        if b[0] != 1 || b[5] != 0 {
            return None;
        }
        let len = u32::from_le_bytes([b[1], b[2], b[3], 0]).saturating_sub(2);
        let rate = 1_000_000 / (256 - b[4] as u32).max(1);
        ((1, rate, 8), (image + first + 6, len))
    } else {
        crate::debug!("Miles: sample file at {image:#x} is neither WAV nor VOC ({})", crate::hooks::hex(head));
        return None;
    };
    let (channels, rate, bits) = fmt;
    let (at, len) = data;
    let bytes = unsafe { mem::slice(at, len) };
    let key = (at, len, fnv(bytes));
    if let Some(d) = s.decoded.get(&key) {
        return Some(d.clone());
    }
    let samples: Vec<f32> = if bits == 16 {
        bytes.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect()
    } else {
        bytes.iter().map(|&b| (b as f32 - 128.0) / 128.0).collect()
    };
    if s.decoded.len() > 512 {
        s.decoded.clear();
    }
    let d = (Arc::new(samples), channels, rate);
    s.decoded.insert(key, d.clone());
    Some(d)
}

/// The levels of the two against each other, as the DOSBox package plays them (its Sound Blaster 16: the music
/// at 0.7 of Nuked OPL3's output, a menu sound at 0.18 of the sample's full scale; measured on its recordings).
/// `SR_SFX_GAIN` / `SR_MUSIC_GAIN` set others.
const SFX_GAIN: f32 = 0.26;
const MUSIC_GAIN: f32 = 1.0;

fn gain_env(name: &str, default: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

pub(crate) fn sfx_gain() -> f32 {
    static G: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *G.get_or_init(|| gain_env("SR_SFX_GAIN", SFX_GAIN))
}

/// AIL's mixer: volume 0..127 with the driver's master 127, pan 0..127 (64 the centre; each side full from the
/// centre to its end, `volume_pan_table`).
fn gains(smp: &Sample) -> (f32, f32) {
    let v = smp.volume.clamp(0, 127) as f32 / 127.0 * sfx_gain();
    let pan = smp.pan.clamp(0, 127);
    let side = |x: i32| ((2 * x) as f32 / 128.0).min(1.0);
    (v * side(127 - pan), v * side(pan))
}

pub(crate) fn music_gain() -> f32 {
    gain_env("SR_MUSIC_GAIN", MUSIC_GAIN)
}

/// The FM driver that loads (`SR_MDI` names another).
pub(crate) fn mdi_driver() -> String {
    std::env::var("SR_MDI").map(|v| v.to_ascii_uppercase()).unwrap_or_else(|_| MDI_DRIVER.to_string())
}

/// The timbre files of the FM drivers beside `prefix` (`SAMPLE.OPL`, `SAMPLE.AD`).
pub(crate) fn gtl_files(m: &Machine, prefix: &str) -> sr_miles::mdi::Files {
    let mut files = Vec::new();
    for ext in [".OPL", ".AD"] {
        let path = format!("{prefix}{ext}");
        if let Some(d) = read_game_file(m, &path) {
            files.push((base_name(&path), d));
        }
    }
    files
}

/// A PCM `.WAV` file: (samples -1..1, channels, rate).
pub(crate) fn wav(file: &[u8]) -> Option<(Vec<f32>, u32, u32)> {
    if file.len() < 12 || &file[0..4] != b"RIFF" || &file[8..12] != b"WAVE" {
        return None;
    }
    let (mut fmt, mut data) = (None, None);
    let mut p = 12usize;
    while p + 8 <= file.len() {
        let len = u32::from_le_bytes(file[p + 4..p + 8].try_into().unwrap()) as usize;
        let body = &file[p + 8..(p + 8 + len).min(file.len())];
        match &file[p..p + 4] {
            b"fmt " if body.len() >= 16 => {
                let tag = u16::from_le_bytes([body[0], body[1]]);
                let ch = u16::from_le_bytes([body[2], body[3]]) as u32;
                let rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
                let bits = u16::from_le_bytes([body[14], body[15]]) as u32;
                fmt = (tag == 1).then_some((ch.max(1), rate, bits));
            }
            b"data" => data = Some(body),
            _ => {}
        }
        p += 8 + len + (len & 1);
    }
    let ((channels, rate, bits), bytes) = (fmt?, data?);
    let samples = if bits == 16 {
        bytes.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect()
    } else {
        bytes.iter().map(|&b| (b as f32 - 128.0) / 128.0).collect()
    };
    Some((samples, channels, rate))
}

fn update_voice(a: &Option<sr_audio::Audio>, smp: &Sample) {
    if let (Some(a), Some(id)) = (a, smp.voice) {
        let (l, r) = gains(smp);
        let rate = smp.rate.max(1);
        a.update_voice(id, |x| {
            x.left = l;
            x.right = r;
            x.rate = rate;
        });
    }
}

fn start_sample(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    sample_op(m, f, |a, smp| {
        stop_voice(a, smp);
        let Some(data) = smp.data.clone() else { return 0 };
        smp.status = SMP_PLAYING;
        let looping = smp.loop_count == 0;
        // a few plays: the data repeated (the game asks for once or for ever)
        let data = if smp.loop_count > 1 {
            Arc::new(data.iter().copied().cycle().take(data.len() * smp.loop_count.min(16) as usize).collect())
        } else {
            data
        };
        let frames = data.len() as u32 / smp.channels.max(1);
        static LOGGED: AtomicU32 = AtomicU32::new(0);
        if LOGGED.fetch_add(1, Ordering::Relaxed) < 300 {
            crate::debug!(
                "Miles: sample start: volume {} pan {} rate {} Hz, {frames} frames x{} channels, loops {}",
                smp.volume,
                smp.pan,
                smp.rate,
                smp.channels,
                smp.loop_count
            );
        }
        match a {
            Some(audio) => {
                let (left, right) = gains(smp);
                smp.voice = Some(audio.play(sr_audio::Voice {
                    id: 0,
                    samples: data,
                    channels: smp.channels,
                    rate: smp.rate.max(1),
                    pos: 0.0,
                    left,
                    right,
                    looping,
                    loop_start: 0,
                    open: false,
                }));
            }
            None if !looping => {
                smp.ends = Some(std::time::Instant::now() + std::time::Duration::from_secs_f64(frames as f64 / smp.rate.max(1) as f64));
            }
            None => {}
        }
        0
    })
}

fn end_sample(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    sample_op(m, f, |a, smp| {
        stop_voice(a, smp);
        smp.status = SMP_DONE;
        0
    })
}

fn set_sample_rate(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let v = f.stack(2);
    sample_op(m, f, |a, smp| {
        smp.rate = v;
        update_voice(a, smp);
        0
    })
}

fn set_sample_volume(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let v = f.stack(2) as i32;
    sample_op(m, f, |a, smp| {
        smp.volume = v.clamp(0, 127);
        update_voice(a, smp);
        0
    })
}

fn set_sample_pan(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let v = f.stack(2) as i32;
    sample_op(m, f, |a, smp| {
        smp.pan = v.clamp(0, 127);
        update_voice(a, smp);
        0
    })
}

fn set_sample_loop_count(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let v = f.stack(2) as i32;
    sample_op(m, f, |_, smp| {
        smp.loop_count = v.max(0);
        0
    })
}

fn status_now(a: &Option<sr_audio::Audio>, smp: &mut Sample) -> u32 {
    if smp.status == SMP_PLAYING {
        let ended = match (a, smp.voice) {
            (Some(audio), Some(id)) => !audio.is_playing(id),
            (Some(_), None) => true,
            (None, _) => smp.ends.is_some_and(|t| std::time::Instant::now() >= t),
        };
        if ended {
            smp.voice = None;
            smp.ends = None;
            smp.status = SMP_DONE;
        }
    }
    smp.status
}

fn sample_status(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    sample_op(m, f, status_now)
}

fn active_sample_count(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let audio = m.audio.clone();
    let n = with(|s| s.samples.values_mut().map(|smp| status_now(&audio, smp)).filter(|&st| st == SMP_PLAYING).count());
    ret(f, n as u32)
}

// ---- music ----

pub(crate) struct MusicStream(pub(crate) Arc<Mutex<sr_miles::Music>>);

impl sr_audio::Stream for MusicStream {
    fn read(&mut self, out: &mut [f32]) -> usize {
        let mut music = self.0.lock().unwrap();
        for chunk in out.chunks_mut(512) {
            music.render(chunk);
        }
        out.len() / 2
    }
}

fn set_gtl_prefix(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let prefix = arg_name(f.stack(1));
    crate::debug!("AIL_set_GTL_filename_prefix(\"{prefix}\")");
    with(|s| s.gtl_prefix = prefix);
    ret(f, 0)
}

/// `AIL_install_MDI_driver_file(name, IO)`: only the FM driver of the Sound Blaster 16 (the game's probe tries
/// every name of its list).
fn install_mdi(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let given = arg_name(f.stack(1));
    let name = base_name(&given);
    let want = mdi_driver();
    if name != want {
        crate::debug!("AIL_install_MDI_driver_file({given}): not loaded");
        return ret(f, 0);
    }
    if let Some(h) = with(|s| (s.mdi != 0).then_some(s.mdi)) {
        return ret(f, h);
    }
    let image = read_game_file(m, &given).or_else(|| read_game_file(m, &format!("SOUND\\{name}")));
    let Some(image) = image else {
        crate::warn!("AIL_install_MDI_driver_file({given}): file not found");
        return ret(f, 0);
    };
    let prefix = with(|s| s.gtl_prefix.clone());
    let files = gtl_files(m, &prefix);
    let t = std::time::Instant::now();
    let mut music = match sr_miles::Music::new(&image, files, sr_audio::RATE, PREFS) {
        Ok(mu) => mu,
        Err(e) => {
            crate::warn!("AIL_install_MDI_driver_file({given}): {e}");
            return ret(f, 0);
        }
    };
    music.drv.on_trigger = Some(trigger);
    music.gain = music_gain();
    crate::info!(
        "AIL_install_MDI_driver_file({given}): \"{}\", timbres SAMPLE{} ({:.1} ms)",
        music.drv.mdi.name,
        music.drv.mdi.gtl_suffix,
        t.elapsed().as_secs_f64() * 1000.0
    );
    for l in music.drv.mdi.take_log() {
        crate::debug!("  {l}");
    }
    let music = Arc::new(Mutex::new(music));
    if let Some(a) = m.audio.as_ref() {
        a.set_music(Some(Box::new(MusicStream(music.clone()))));
    }
    let h = new_handle();
    with(|s| {
        s.mdi = h;
        s.music = Some(music);
    });
    ret(f, h)
}

fn uninstall_mdi(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    if let Some(a) = m.audio.as_ref() {
        a.set_music(None);
    }
    with(|s| {
        s.mdi = 0;
        s.music = None;
        s.seqs.clear();
    });
    ret(f, 0)
}

/// The sequencer and a sequence handle's index, if both exist.
fn seq_op(f: &mut HookFrame, op: impl FnOnce(&mut sr_miles::Driver, usize) -> u32) -> HookResult {
    let h = f.stack(1);
    let target = with(|s| Some((s.music.clone()?, *s.seqs.get(&h)?)));
    let r = match target {
        Some((music, i)) => {
            let mut mu = music.lock().unwrap();
            let r = op(&mut mu.drv, i);
            for e in mu.drv.errors.drain(..) {
                crate::warn!("Miles music: {e}");
            }
            r
        }
        None => 0,
    };
    ret(f, r)
}

fn allocate_sequence(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let Some(music) = with(|s| s.music.clone()) else { return ret(f, 0) };
    let Some(i) = music.lock().unwrap().drv.allocate_sequence() else { return ret(f, 0) };
    let h = new_handle();
    with(|s| s.seqs.insert(h, i));
    ret(f, h)
}

/// The XMIDI file at `at` in guest memory: its `FORM XDIR` and the `CAT ` of sequences after it, or a lone
/// `FORM XMID` / `CAT `.
fn xmidi_image(at: u32) -> Vec<u8> {
    let chunk = |p: u32| -> (Vec<u8>, u32) {
        let h = unsafe { mem::slice(p, 12) };
        let len = u32::from_be_bytes(h[4..8].try_into().unwrap()).min(16 << 20);
        (h.to_vec(), 8 + len + (len & 1))
    };
    let (h, mut total) = chunk(at);
    if &h[0..4] == b"FORM" && &h[8..12] == b"XDIR" {
        let (next, n) = chunk(at + total);
        if &next[0..4] == b"CAT " {
            total += n;
        }
    }
    unsafe { mem::slice(at, total) }.to_vec()
}

fn init_sequence(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let (at, num) = (f.stack(2), f.stack(3) as i32);
    let image = xmidi_image(at);
    seq_op(f, |d, i| {
        let r = d.init_sequence(i, &image, num);
        crate::debug!("AIL_init_sequence({at:#x}, {num}): {r} ({} bytes)", image.len());
        r as u32
    })
}

fn start_sequence(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    seq_op(f, |d, i| {
        d.start_sequence(i);
        0
    })
}

fn stop_sequence(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    seq_op(f, |d, i| {
        d.stop_sequence(i);
        d.flush();
        0
    })
}

fn resume_sequence(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    seq_op(f, |d, i| {
        d.resume_sequence(i);
        d.flush();
        0
    })
}

fn end_sequence(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    seq_op(f, |d, i| {
        d.end_sequence(i);
        d.flush();
        0
    })
}

fn set_sequence_volume(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let (vol, ms) = (f.stack(2) as i32, f.stack(3) as i32);
    crate::debug!("AIL_set_sequence_volume({vol}, {ms} ms)");
    seq_op(f, |d, i| {
        d.set_sequence_volume(i, vol.clamp(0, 127), ms.max(0));
        d.flush();
        0
    })
}

fn sequence_status(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    seq_op(f, |d, i| d.seqs[i].status)
}

fn register_trigger_callback(m: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let cb = f.stack(2);
    if cb != 0 && cb != m.img.link(TRIGGER_CALLBACK) {
        crate::warn!("AIL_register_trigger_callback: {} is not the game's known callback; ignored", m.where_(cb));
    }
    seq_op(f, |d, i| std::mem::replace(&mut d.seqs[i].trigger_callback, cb))
}

/// `AIL_send_channel_voice_message(driver, sequence or 0, status, data 1, data 2)`.
fn send_voice_message(_: &mut Machine, f: &mut HookFrame, _: u32) -> HookResult {
    let (seq, status, d1, d2) = (f.stack(2), f.stack(3) as i32, f.stack(4) as i32, f.stack(5) as i32);
    let target = with(|s| Some((s.music.clone()?, s.seqs.get(&seq).copied())));
    if let Some((music, i)) = target {
        let mut mu = music.lock().unwrap();
        mu.drv.send_channel_voice_message(i, status & 0xff, d1 & 0x7f, d2 & 0x7f);
        mu.drv.flush();
    }
    ret(f, 0)
}

/// The game's trigger callback (`5d980(sequence, channel, value)`), at the XMIDI event: 0 mutes the channel
/// (expression 0) and notes it; 1 stops the sequence, sends bank select 1 on the channel and resumes it.
fn trigger(d: &mut sr_miles::Driver, seq: usize, ch: i32, value: i32) {
    match value {
        0 => {
            unsafe { mem::wr8(TRIGGER_FLAG_AT.load(Ordering::Relaxed), 1) };
            d.send_channel_voice_message(Some(seq), 0xb0 | ch, 11, 0);
            unsafe { mem::wr8(CHANNEL_MUTED_AT.load(Ordering::Relaxed) + ch as u32, 1) };
        }
        1 => {
            d.stop_sequence(seq);
            d.send_channel_voice_message(Some(seq), 0xb0 | ch, 0, 1);
            d.resume_sequence(seq);
        }
        _ => {}
    }
}
