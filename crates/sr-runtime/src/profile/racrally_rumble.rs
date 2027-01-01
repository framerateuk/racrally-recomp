//! Controller vibration for RAC Rally (the 1996 game had none): the engine's note, crashes, landings and the road, from
//! the player's car once per driving step (50 a second), as the game starts that step's sounds (`305c9`). Nothing is
//! written to the game's memory.
//!
//! The car record (400h bytes, EDI there):
//! * +20h / +24h and +2Ch / +30h: the step's one-shot sounds (number, volume): 28h-2Ah a crash (`3090d` at full volume,
//!   `30934` a rolling car's side hitting the ground), 10h into water (`2c5df`), 12h a backfire (`308bc`);
//! * +3Ch the surface under the car; `[8b0fc + 4n]` how much surface n shakes the picture (0 tarmac, 4-10 the others);
//! * +40h the skid sound's volume (0-40h), +B8h the engine's speed (`[8baf8]` idle, `[8bb08]` the most);
//! * +1E8h the speed of the fall in the step the car lands, else 0 (`2b86d`); +274h in the air;
//! * +27Ch the speed (200000h: the road's sound is at its loudest), +280h / +288h the velocity (16.16 per step);
//! * +1F0h the finish is passed; +304h = 1: lying on its roof or side (the engine's sound is off, `306b6`).
//!
//! `SR_RUMBLE_LOG=FILE`: one CSV line per step. The setting, the timeout (menus, pause) and the controller:
//! `sr_input::rumble`.

use std::sync::Mutex;

use sr_input::rumble::Motors;

use crate::Machine;
use crate::cpu::HookFrame;
use crate::hooks::HookResult;
use crate::mem;

/// The driving's step, seconds.
const DT: f32 = 0.02;

/// A car's step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Step {
    /// The engine between idle (0) and its most (1); `None`: not heard.
    revs: Option<f32>,
    /// 0-1, 1 = the road's sound at its loudest.
    speed: f32,
    /// 0-1, the surface's own.
    roughness: f32,
    /// 0-1, the skid sound's volume.
    skid: f32,
    airborne: bool,
    /// The fall's speed at a landing (per step), else 0.
    landing: f32,
    /// A crash's sound starts: its volume, 0-1.
    crash: Option<f32>,
    /// The horizontal velocity's change, 1 = the full `speed`.
    jolt: f32,
    water: bool,
    backfire: bool,
}

// Tuning, at the setting "Medium".
/// The engine, on the light motor: at idle, and added up to the most revs.
const ENGINE_IDLE: f32 = 0.05;
const ENGINE_REVS: f32 = 0.13;
/// The road, on the heavy motor at full speed on the roughest surface; the light one's share.
const ROAD: f32 = 0.24;
const ROAD_HIGH: f32 = 0.5;
const SKID: f32 = 0.10;
/// The jolt of a crash at full strength, and the least a crash is felt.
const CRASH_JOLT: f32 = 0.35;
const CRASH_LEAST: f32 = 0.3;
/// Landings: falls slower than the first are not felt, the second is full strength (0.0156 more with every step in the
/// air: 0.03 = two steps, 0.35 = most of half a second).
const FALL: (f32, f32) = (0.03, 0.35);
/// How fast the pulses fade (seconds).
const HEAVY_TAU: f32 = 0.13;
const LIGHT_TAU: f32 = 0.06;

/// The pulses running.
#[derive(Clone, Copy, Debug)]
struct Synth {
    heavy: f32,
    light: f32,
}

impl Synth {
    const fn new() -> Synth {
        Synth { heavy: 0.0, light: 0.0 }
    }

    fn step(&mut self, s: &Step) -> Motors {
        self.heavy *= (-DT / HEAVY_TAU).exp();
        self.light *= (-DT / LIGHT_TAU).exp();
        let mut pulse = |heavy: f32, light: f32| {
            self.heavy = self.heavy.max(heavy);
            self.light = self.light.max(light);
        };
        if let Some(volume) = s.crash {
            let hard = (s.jolt / CRASH_JOLT).min(1.0).max(CRASH_LEAST) * volume;
            pulse(hard, hard * 0.8);
        }
        if s.landing > FALL.0 {
            let hard = ((s.landing - FALL.0) / (FALL.1 - FALL.0)).min(1.0);
            pulse(0.2 + 0.7 * hard, 0.1 + 0.3 * hard);
        }
        if s.water {
            pulse(0.4, 0.3);
        }
        if s.backfire {
            pulse(0.0, 0.25);
        }
        let on_ground = if s.airborne { 0.0 } else { 1.0 };
        let road = ROAD * s.roughness * s.speed.sqrt() * on_ground;
        let engine = s.revs.map_or(0.0, |r| ENGINE_IDLE + ENGINE_REVS * r * r);
        Motors {
            low: (self.heavy + road).clamp(0.0, 1.0),
            high: (self.light + road * ROAD_HIGH + engine + SKID * s.skid * on_ground).clamp(0.0, 1.0),
        }
    }
}

static SYNTH: Mutex<(Synth, Option<[i32; 2]>)> = Mutex::new((Synth::new(), None));

/// The values that switch the game's sounds off: no sounds, paused, "Retire (y/n)", the driving over, the demo.
const SILENT: [u32; 5] = [0x8ccd8, 0x10292c, 0x102930, 0x8bdd0, 0x8bd70];

/// The player's step and its velocity; `None`: nothing to feel.
fn read(m: &Machine, car: u32, before: Option<[i32; 2]>) -> Option<(Step, [i32; 2])> {
    let global = |a: u32| unsafe { mem::rd32(m.img.link(a)) };
    let at = |o: u32| unsafe { mem::rd32(car + o) };
    if SILENT.iter().any(|&a| global(a) != 0) || at(0x1f0) != 0 {
        return None;
    }
    let v = [at(0x280) as i32, at(0x288) as i32];
    let b = before.unwrap_or(v);
    let (dx, dz) = (v[0].wrapping_sub(b[0]) as f32, v[1].wrapping_sub(b[1]) as f32);
    let (idle, most) = (global(0x8baf8) as i32 as f32, global(0x8bb08) as i32 as f32);
    let sounds = [(at(0x20), at(0x24)), (at(0x2c), at(0x30))];
    let heard = |n: u32| sounds.iter().any(|s| s.0 == n);
    let step = Step {
        revs: (at(0x304) != 1 && most > idle).then(|| ((at(0xb8) as i32 as f32 - idle) / (most - idle)).clamp(0.0, 1.0)),
        speed: ((at(0x27c) as i32).unsigned_abs() as f32 / 0x20_0000 as f32).min(1.0),
        roughness: (global(0x8b0fc + 4 * (at(0x3c) & 15)) as f32 / 10.0).min(1.0),
        skid: (at(0x40) as f32 / 0x40 as f32).min(1.0),
        airborne: at(0x274) != 0,
        landing: (at(0x1e8) as i32).max(0) as f32 / 65536.0,
        // (volume 40h and up: full)
        crash: sounds.iter().filter(|s| (0x28..=0x2a).contains(&s.0)).map(|s| ((s.1 & 0xff) as f32 / 0x40 as f32).min(1.0)).reduce(f32::max),
        // (the velocity is the speed x 15/256)
        jolt: (dx * dx + dz * dz).sqrt() / (0x20_0000 as f32 * 15.0 / 256.0),
        water: heard(0x10),
        backfire: heard(0x12),
    };
    Some((step, v))
}

/// The player's sounds of this step are about to start.
fn step(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let mut state = SYNTH.lock().unwrap();
    match read(m, f.edi, state.1) {
        Some((s, v)) => {
            state.1 = Some(v);
            let motors = state.0.step(&s);
            sr_input::rumble::post(motors);
            log(&s, motors);
        }
        None => {
            *state = (Synth::new(), None);
            sr_input::rumble::release();
        }
    }
    HookResult::Resume(tramp)
}

pub fn install(m: &mut Machine) -> Result<(), String> {
    m.install_observer("driving: the player's sounds of a step", 0x305c9, step)
}

fn log(s: &Step, out: Motors) {
    use std::io::Write;
    static FILE: std::sync::OnceLock<Option<Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    let file = FILE.get_or_init(|| {
        let mut f = std::fs::File::create(std::env::var_os("SR_RUMBLE_LOG")?).ok()?;
        writeln!(f, "revs,speed,roughness,skid,airborne,landing,crash,jolt,water,backfire,low,high").ok()?;
        Some(Mutex::new(f))
    });
    if let Some(f) = file {
        let _ = writeln!(
            f.lock().unwrap(),
            "{:.3},{:.3},{:.2},{:.2},{},{:.3},{:.2},{:.3},{},{},{:.3},{:.3}",
            s.revs.unwrap_or(-1.0),
            s.speed,
            s.roughness,
            s.skid,
            s.airborne as u8,
            s.landing,
            s.crash.unwrap_or(0.0),
            s.jolt,
            s.water as u8,
            s.backfire as u8,
            out.low,
            out.high
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cruise() -> Step {
        Step { revs: Some(0.6), speed: 0.6, ..Default::default() }
    }

    fn one(s: Step) -> Motors {
        Synth::new().step(&s)
    }

    #[test]
    fn racrally_engine_is_a_light_buzz_that_follows_the_revs() {
        let at = |r: f32| one(Step { revs: Some(r), ..Default::default() });
        assert!(at(0.0).high > 0.0 && at(0.0).high < at(0.5).high && at(0.5).high < at(1.0).high);
        assert!(at(1.0).high < 0.2 && at(1.0).low == 0.0, "the light motor only");
        assert_eq!(one(Step { revs: None, ..Default::default() }), Motors::default(), "on its roof");
    }

    #[test]
    fn racrally_crashes_by_strength_and_fading() {
        let crash = |jolt: f32, volume: f32| one(Step { crash: Some(volume), jolt, ..cruise() });
        assert!(crash(0.5, 1.0).low > 0.99 && crash(0.5, 1.0).high > 0.8);
        assert!(crash(0.0, 1.0).low >= 0.29 && crash(0.1, 1.0).low < crash(0.25, 1.0).low);
        assert!(crash(0.3, 0.2).low < crash(0.3, 1.0).low, "rolling: by its volume");
        // the same jolt without the game's crash sound is driving
        assert_eq!(one(Step { jolt: 0.5, ..cruise() }), one(cruise()));
        let mut s = Synth::new();
        s.step(&Step { crash: Some(1.0), jolt: 1.0, ..cruise() });
        let later = (0..25).map(|_| s.step(&cruise())).last().unwrap();
        assert!(later.low < 0.05, "gone in half a second: {later:?}");
    }

    #[test]
    fn racrally_road_and_landings() {
        let road = |roughness: f32, speed: f32| one(Step { roughness, speed, ..cruise() }).low;
        assert_eq!((road(0.0, 1.0), road(1.0, 0.0)), (0.0, 0.0), "tarmac, standing still");
        assert!(road(1.0, 1.0) > road(0.4, 1.0) && road(1.0, 1.0) > road(1.0, 0.3) && road(1.0, 1.0) < 0.3);
        assert_eq!(one(Step { roughness: 1.0, airborne: true, ..cruise() }).low, 0.0, "in the air");
        let land = |landing: f32| one(Step { landing, ..cruise() }).low;
        assert_eq!(land(0.02), 0.0, "a hop");
        assert!(land(0.1) > 0.2 && land(0.3) > land(0.1) && land(1.0) <= 0.9 + 1e-6);
    }
}
