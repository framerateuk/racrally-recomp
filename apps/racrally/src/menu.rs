//! Content of the in-game settings overlay (F12 / controller Back): built from the
//! settings, changes applied while the game runs and saved to `settings.ini` at once.
//!
//! Each tab is organised in sections; an option that only matters with a certain value of
//! the one above it is indented under it (and dimmed while it has no effect). The CRT tab is
//! `crt_menu`.

use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

use sr_render::overlay::{Item, Menu, Row, Tab, Value};
use sr_runtime::profile::{racrally, racrally_scene};

use crate::settings::{InputMode, Settings};

/// Everything a change may need to reach.
pub struct Context {
    pub settings: Mutex<Settings>,
    pub path: PathBuf,
    pub live: Arc<sr_render::LiveRender>,
    pub audio: sr_audio::Audio,
    pub hwnd: isize,
    pub pad: Arc<Mutex<sr_input::PadSettings>>,
    /// CRT emulation's shared state (`crt_menu`), and the data folder (snapshots, profiles).
    pub crt: sr_crt::SharedCrt,
    pub data: PathBuf,
}

fn choice(id: &str, label: &str, options: &[&str], index: usize, hint: &str) -> Item {
    Item {
        id: id.into(),
        label: label.into(),
        value: Value::Choice { options: options.iter().map(|s| s.to_string()).collect(), index },
        hint: hint.into(),
        inactive: false,
    }
}

fn number(id: &str, label: &str, value: i32, (min, max, step): (i32, i32, i32), suffix: &str, hint: &str) -> Item {
    Item { id: id.into(), label: label.into(), value: Value::Number { value, min, max, step, suffix: suffix.into() }, hint: hint.into(), inactive: false }
}

fn section(title: &str) -> Row {
    Row::Section(title.into())
}

/// An option directly under its section.
fn top(item: Item) -> Row {
    Row::Item { item, depth: 0 }
}

/// An option indented: it depends on the option above it, or is in the group above it.
fn sub(item: Item) -> Row {
    Row::Item { item, depth: 1 }
}

const ON_OFF: &[&str] = &["Off", "On"];
const CURVES: &[f32] = &[1.0, 1.25, 1.5, 2.0, 2.5, 3.0];
const CURVE_NAMES: &[&str] = &["Linear", "1.25", "1.5", "2.0", "2.5", "3.0"];

fn curve_index(c: f32) -> usize {
    CURVES.iter().enumerate().min_by(|a, b| (a.1 - c).abs().total_cmp(&(b.1 - c).abs())).map_or(0, |(i, _)| i)
}

const FPS_CAPS: &[u32] = &[0, 60, 75, 100, 120, 144, 165, 200, 240, 360];
const FPS_CAP_NAMES: &[&str] = &["No limit", "60", "75", "100", "120", "144", "165", "200", "240", "360"];

fn fps_cap_index(cap: u32) -> usize {
    if cap == 0 {
        return 0;
    }
    FPS_CAPS.iter().enumerate().skip(1).min_by_key(|(_, c)| c.abs_diff(cap)).map_or(0, |(i, _)| i)
}

fn pct(x: f32) -> i32 {
    (x * 100.0).round() as i32
}

pub fn build(s: &Settings, crt: &sr_crt::SharedCrt) -> Menu {
    let p = &s.pad;
    let tabs = vec![
        Tab {
            title: "Display".into(),
            page: 0,
            rows: vec![
                section("Screen"),
                top(choice(
                    "mode",
                    "Window",
                    &["Windowed", "Borderless fullscreen", "Exclusive fullscreen"],
                    match s.window {
                        sr_render::window::WindowMode::Windowed => 0,
                        sr_render::window::WindowMode::Borderless => 1,
                        sr_render::window::WindowMode::Exclusive => 2,
                    },
                    "Alt+Enter switches between windowed and fullscreen. Exclusive uses the display mode under Resolution.",
                )),
                sub({
                    let (options, index) = crate::display::resolution_options(s);
                    choice("resolution", "Resolution", &options.iter().map(String::as_str).collect::<Vec<_>>(), index, "")
                }),
                section("Aspect ratio"),
                top(choice("aspect", "Aspect", crate::display::ASPECT_NAMES, s.aspect.index(), crate::display::ASPECT_HINT)),
            ],
        },
        Tab {
            title: "Graphics".into(),
            page: 0,
            rows: vec![
                section("Picture quality"),
                top({
                    let (options, index) = crate::display::render_scale_options(s);
                    choice("render_scale", "Render scale", &options.iter().map(String::as_str).collect::<Vec<_>>(), index, crate::display::RENDER_SCALE_HINT)
                }),
                top(choice(
                    "filter",
                    "Texture filtering",
                    &["Sharp (nearest)", "Smooth (bilinear)"],
                    matches!(s.filter, sr_render::Filter::Bilinear) as usize,
                    "Modern Renderer: nearest keeps the original texels crisp at any resolution; bilinear smooths them.",
                )),
                top(choice(
                    "lighting",
                    "Night lighting",
                    &["Original (17 steps)", "Smooth", "Modern headlights"],
                    s.lighting as usize,
                    "Modern Renderer. Smooth: the same light without bands. Modern: two real beams, red rear lights.",
                )),
                top(choice(
                    "hud",
                    "Instruments",
                    &["Original (centred)", "Spread out"],
                    s.hud_spread as usize,
                    "Widescreen, Modern Renderer. Spread out: speed, times, mirror and rev counter at the sides of the screen.",
                )),
                section("Frame rate & VSync"),
                top(choice(
                    "frame_rate",
                    "Stage frame rate",
                    &["Original (50 steps a second)", "Interpolated (smooth)"],
                    s.interpolate as usize,
                    "Modern Renderer: a frame at every display refresh, between the driving's 50 steps a second.",
                )),
                sub(choice("fps_cap", "Frame rate limit", FPS_CAP_NAMES, fps_cap_index(s.fps_cap), "With VSync off and interpolated frames. VSync on: one frame per display refresh.")),
                top(choice("vsync", "VSync", ON_OFF, s.vsync as usize, "Off: no waiting for the display (may tear on screens without variable refresh).")),
                top(choice("show_fps", "Show frame rate", ON_OFF, s.show_fps as usize, "Frames per second in the bottom-left corner.")),
                section("Renderer"),
                top(choice(
                    "renderer",
                    "Renderer",
                    &["Original (software)", "Modern Renderer"],
                    s.native_renderer as usize,
                    "Original: the 1996 picture. Modern Renderer: cars and scenery at full resolution. Applies when a stage starts.",
                )),
            ],
        },
        Tab {
            title: "Audio".into(),
            page: 0,
            rows: vec![
                section("Volume"),
                top(number("master", "Master volume", pct(s.master_volume), (0, 100, 5), "%", "On top of the game's own volume settings.")),
                top(number("music", "Music (CD)", pct(s.music_volume), (0, 100, 5), "%", "The original CD soundtrack, read from your disc image.")),
                top(number("sfx", "Sound effects", pct(s.sfx_volume), (0, 100, 5), "%", "Engines, collisions, menus.")),
                section("Mixing"),
                top(choice(
                    "mixing",
                    "Sound effect mixing",
                    &["Original (22 kHz)", "Full rate (44.1 kHz)"],
                    (!s.original_mixing) as usize,
                    "Original: mixed at 22050 Hz like the game's own sound driver. Full: smoother pitch changes.",
                )),
            ],
        },
        Tab {
            title: "Controls".into(),
            page: 0,
            rows: vec![
                section("Keyboard & controller"),
                top(choice(
                    "input",
                    "Input",
                    &["Automatic", "Keyboard", "Controller"],
                    match s.input {
                        InputMode::Auto => 0,
                        InputMode::Keyboard => 1,
                        InputMode::Controller => 2,
                    },
                    "Automatic: controller if one is connected at start. Applies after a restart.",
                )),
                top(Item { id: "redefine_keys".into(), label: "Redefine keyboard".into(), value: Value::Action("Open".into()), hint: REDEFINE_HINT.into(), inactive: false }),
                top(choice(
                    "vibration",
                    "Vibration",
                    &["Off", "Low", "Medium", "High"],
                    p.vibration.index(),
                    "Controller motors while driving: the engine, crashes, landings, rough roads. Not with the keyboard.",
                )),
                section("Controller dead zones"),
                top(number("steer_dead_zone", "Steering dead zone", pct(p.steer_dead_zone), (0, 50, 1), "%", "Stick travel ignored around the centre.")),
                top(number("trigger_dead_zone", "Trigger dead zone", pct(p.trigger_dead_zone), (0, 50, 1), "%", "Trigger travel ignored at rest.")),
                section("Controller response"),
                top(number("steer_sensitivity", "Steering sensitivity", pct(p.steer_sensitivity), (50, 200, 5), "%", "Multiplier on the stick before the game's own steering curve.")),
                top(choice("steer_curve", "Steering response", CURVE_NAMES, curve_index(p.steer_curve), "Higher = finer control near the centre.")),
                top(choice("pedal_curve", "Pedal response", CURVE_NAMES, curve_index(p.pedal_curve), "Higher = finer control at light throttle and brake.")),
            ],
        },
        Tab {
            title: "Gameplay".into(),
            page: 0,
            rows: vec![
                section("Driving"),
                top(choice(
                    "automatic_gears",
                    "Automatic gears",
                    ON_OFF,
                    s.automatic_gears.unwrap_or(true) as usize,
                    "Off: you change gear (RB / LB on a controller). Applies when a stage starts.",
                )),
                sub(choice(
                    "auto_first_gear",
                    "Automatic 1st gear",
                    ON_OFF,
                    s.auto_first_gear as usize,
                    "Automatic gears: the accelerator engages 1st. Off: press gear up to leave neutral, as in 1996.",
                )),
                top(choice(
                    "steady_headlights",
                    "Steady headlights",
                    ON_OFF,
                    s.steady_headlights as usize,
                    "Damaged headlights get dimmer but do not flicker. Off: they flicker, as in 1996.",
                )),
            ],
        },
        crate::crt_menu::tab(s, crt),
    ];
    let mut m = Menu::new(tabs);
    m.heading = "RAC RALLY SETTINGS".into();
    m.toast_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(8));
    update_inactive(&mut m);
    m
}

const REDEFINE_HINT: &str = "The game's own page for its keys. From its main menu or Game Options, not while driving.";

/// The menu has just been opened: what depends on where the game is.
pub fn opened(menu: &mut Menu) {
    update_inactive(menu);
}

/// Dim the options that have no effect with the current values of the ones they depend on.
fn update_inactive(menu: &mut Menu) {
    if let Some(i) = menu.item_mut("redefine_keys") {
        i.inactive = !racrally::can_redefine_keys();
    }
    // manual gears: there is no automatic 1st
    let manual = index(menu, "automatic_gears") == 0;
    if let Some(i) = menu.item_mut("auto_first_gear") {
        i.inactive = manual;
    }
    // the limit paces interpolated frames only
    let interpolated = index(menu, "frame_rate") == 1;
    let vsync = index(menu, "vsync") == 1;
    if let Some(i) = menu.item_mut("fps_cap") {
        i.inactive = !interpolated || vsync;
    }
    // keyboard mode: the controller is not the game's input and does not vibrate
    let keyboard = index(menu, "input") == 1;
    if let Some(i) = menu.item_mut("vibration") {
        i.inactive = keyboard;
    }
}

fn index(menu: &Menu, id: &str) -> usize {
    match menu.item(id).map(|i| &i.value) {
        Some(Value::Choice { index, .. }) => *index,
        _ => 0,
    }
}

fn num(menu: &Menu, id: &str) -> i32 {
    match menu.item(id).map(|i| &i.value) {
        Some(Value::Number { value, .. }) => *value,
        _ => 0,
    }
}

/// Apply the items changed in the menu and save the settings file.
pub fn apply(ctx: &Context, menu: &mut Menu) {
    let ids = std::mem::take(&mut menu.changed);
    if ids.is_empty() {
        return;
    }
    let mut s = ctx.settings.lock().unwrap();
    // the Resolution and Render scale items follow display changes
    let mut display = false;
    let mut note = None;
    let mut crt_note: Option<String> = None;
    for id in &ids {
        match id.as_str() {
            id if id.starts_with("crt_") => {
                if let Some(n) = crate::crt_menu::apply(ctx, menu, &mut s, id) {
                    crt_note = Some(n);
                }
            }
            "mode" => {
                s.window = [sr_render::window::WindowMode::Windowed, sr_render::window::WindowMode::Borderless, sr_render::window::WindowMode::Exclusive][index(menu, "mode").min(2)];
                sr_render::window::set_mode(ctx.hwnd, s.window);
                display = true;
            }
            "resolution" => {
                note = crate::display::apply_resolution(ctx, &mut s, index(menu, id));
                display = true;
            }
            "render_scale" => {
                crate::display::apply_render_scale(ctx, &mut s, index(menu, id));
                display = true;
            }
            "aspect" => {
                crate::display::apply_aspect(ctx, &mut s, index(menu, id));
                display = true;
            }
            "filter" => {
                let i = index(menu, "filter");
                s.filter = [sr_render::Filter::Nearest, sr_render::Filter::Bilinear][i.min(1)];
                ctx.live.filter.store(i as u8, Relaxed);
            }
            "vsync" => {
                s.vsync = index(menu, "vsync") == 1;
                ctx.live.vsync.store(s.vsync, Relaxed);
                sr_runtime::interp::set_vsync(s.vsync);
            }
            "frame_rate" => {
                s.interpolate = index(menu, "frame_rate") == 1;
                sr_runtime::interp::set_enabled(s.interpolate);
            }
            "renderer" => {
                s.native_renderer = index(menu, "renderer") == 1;
                sr_runtime::native::frame::set_requested(s.native_renderer);
            }
            "show_fps" => {
                s.show_fps = index(menu, "show_fps") == 1;
                ctx.live.show_fps.store(s.show_fps, Relaxed);
            }
            "fps_cap" => {
                s.fps_cap = FPS_CAPS[index(menu, "fps_cap").min(FPS_CAPS.len() - 1)];
                sr_runtime::interp::set_fps_cap(s.fps_cap);
            }
            "master" | "music" | "sfx" => {
                s.master_volume = num(menu, "master") as f32 / 100.0;
                s.music_volume = num(menu, "music") as f32 / 100.0;
                s.sfx_volume = num(menu, "sfx") as f32 / 100.0;
                ctx.audio.set_volumes(sr_audio::Volumes { master: s.master_volume, music: s.music_volume, sfx: s.sfx_volume });
            }
            "mixing" => {
                s.original_mixing = index(menu, "mixing") == 0;
                ctx.audio.set_original_mixing(s.original_mixing);
            }
            "input" => s.input = [InputMode::Auto, InputMode::Keyboard, InputMode::Controller][index(menu, "input").min(2)],
            "redefine_keys" => {
                if racrally::can_redefine_keys() {
                    racrally::redefine_keys();
                    menu.dismiss();
                } else {
                    note = Some("Only from the game's main menu or Game Options");
                }
            }
            "steer_dead_zone" => s.pad.steer_dead_zone = num(menu, id) as f32 / 100.0,
            "trigger_dead_zone" => s.pad.trigger_dead_zone = num(menu, id) as f32 / 100.0,
            "steer_sensitivity" => s.pad.steer_sensitivity = num(menu, id) as f32 / 100.0,
            "steer_curve" => s.pad.steer_curve = CURVES[index(menu, id).min(CURVES.len() - 1)],
            "pedal_curve" => s.pad.pedal_curve = CURVES[index(menu, id).min(CURVES.len() - 1)],
            "vibration" => s.pad.vibration = sr_input::rumble::Level::ALL[index(menu, id).min(3)],
            "hud" => {
                s.hud_spread = index(menu, id) == 1;
                sr_runtime::profile::hioctane_hud::set_spread(s.hud_spread);
            }
            "lighting" => {
                s.lighting = index(menu, id) as u8;
                racrally_scene::set_lighting(s.lighting);
            }
            "automatic_gears" => {
                let on = index(menu, id) == 1;
                s.automatic_gears = Some(on);
                racrally::set_automatic_gears(on);
            }
            "auto_first_gear" => {
                s.auto_first_gear = index(menu, id) == 1;
                racrally::set_auto_first(s.auto_first_gear);
            }
            "steady_headlights" => {
                s.steady_headlights = index(menu, id) == 1;
                racrally::set_steady_lights(s.steady_headlights);
            }
            _ => {}
        }
    }
    // (the game's own buttons over the player's dead zones and curves)
    *ctx.pad.lock().unwrap() = crate::racrally_pad(&s.pad);
    update_inactive(menu);
    menu.status = match std::fs::write(&ctx.path, s.to_ini()) {
        Ok(()) => crt_note.unwrap_or_else(|| note.unwrap_or("Saved").into()),
        Err(e) => format!("Not saved: {e}"),
    };
    drop(s);
    if display {
        crate::display::refresh_items(ctx, menu, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sr_render::overlay::Layout;

    #[test]
    fn every_option_once_and_fitting() {
        let m = build(&Settings::default(), &sr_crt::CrtLive::new(Default::default(), None));
        assert!(m.layout_problems().is_empty(), "{:#?}", m.layout_problems());
        let all: Vec<&str> = m.tabs.iter().flat_map(|t| t.items()).map(|i| i.id.as_str()).collect();
        let mut unique = all.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), all.len(), "an option twice");
        // (the CRT tab: crt_menu's tests)
        let ids: Vec<&str> = all.iter().copied().filter(|i| !i.starts_with("crt_")).collect();
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "an option twice");
        // every option `apply` knows is in the menu
        for id in [
            "mode", "resolution", "aspect", "render_scale", "filter", "lighting", "hud", "frame_rate", "fps_cap", "vsync", "show_fps", "renderer", "master", "music", "sfx", "mixing", "input",
            "redefine_keys", "vibration", "steer_dead_zone", "trigger_dead_zone", "steer_sensitivity", "steer_curve", "pedal_curve", "automatic_gears", "auto_first_gear", "steady_headlights",
        ] {
            assert!(ids.contains(&id), "{id} missing");
        }
        assert_eq!(ids.len(), 27);
        // every tab, every group open, without scrolling at 720p, 1080p and 2160p, 16:9 and 4:3
        for (w, h, scale) in [(1280, 720, 2), (960, 720, 2), (1920, 1080, 2), (1440, 1080, 2), (3840, 2160, 4), (2880, 2160, 4)] {
            let l = Layout::new(&m, w, h);
            assert_eq!((l.scale, l.scrolls), (scale, false), "{w} x {h}");
        }
    }

    #[test]
    fn defaults_and_texts() {
        let m = build(&Settings::default(), &sr_crt::CrtLive::new(Default::default(), None));
        let at = |id: &str| index(&m, id);
        assert_eq!([at("filter"), at("lighting"), at("hud"), at("frame_rate"), at("renderer"), at("automatic_gears"), at("auto_first_gear"), at("steady_headlights")], [1; 8]);
        assert_eq!((at("mode"), at("vibration")), (1, 2));
        assert!(matches!(m.item("mixing").map(|i| &i.value), Some(Value::Choice { options, .. }) if options[0].contains("22 kHz")));
    }

    #[test]
    fn dependent_options_dimmed() {
        let mut s = Settings::default();
        let crt = sr_crt::CrtLive::new(Default::default(), None);
        let dimmed = |s: &Settings, id: &str| build(s, &crt).item(id).unwrap().inactive;
        // (VSync on: the display is the limit)
        assert!(dimmed(&s, "fps_cap"));
        s.vsync = false;
        assert!(!dimmed(&s, "fps_cap"));
        s.interpolate = false;
        assert!(dimmed(&s, "fps_cap"));
        assert!(!dimmed(&s, "auto_first_gear") && !dimmed(&s, "vibration"));
        (s.automatic_gears, s.input) = (Some(false), InputMode::Keyboard);
        assert!(dimmed(&s, "auto_first_gear") && dimmed(&s, "vibration"));
        // no menu of the game's is shown here
        assert!(dimmed(&s, "redefine_keys"));
    }

    /// The game's Control Options page opens the menu there; "Redefine keyboard" closes it, whatever it was opened from.
    #[test]
    fn opened_at_controls() {
        let mut m = build(&Settings::default(), &sr_crt::CrtLive::new(Default::default(), None));
        m.open_tab("Controls");
        assert!(m.open && m.tabs[m.tab].title == "Controls");
        assert!(matches!(m.selected(), Some(Row::Item { item, .. }) if item.id == "input"));
        // (Down, Enter)
        for sc in [0xe0, 0x50, 0xe0, 0xd0, 0x1c] {
            m.key(sc);
        }
        assert_eq!(m.changed, ["redefine_keys"]);
        m.dismiss();
        assert!(!m.open);
        // Esc closes it, back in the game
        m.open_tab("Controls");
        m.key(0x01);
        assert!(!m.open);
    }
}
