//! Content of the in-game settings overlay (F12 / controller Back): built from the
//! settings, changes applied while the game runs and saved to `settings.ini` at once.
//!
//! Each tab is organised in sections; an option that only matters with a certain value of
//! the one above it is indented under it (and dimmed while it has no effect), and rarely
//! changed options sit in a group that starts collapsed ("+ Advanced"). The CRT tab is
//! `crt_menu`.

use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

use sr_render::overlay::{Item, Menu, Row, Tab, Value};

use crate::settings::{InputMode, Settings};

/// The game is Hi-Octane (its own options shown).
pub static HIOCTANE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// RAC Rally is run (its own controller buttons).
pub static RACRALLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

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

/// Rarely changed options (the `sub` rows after it), collapsed at start.
fn advanced(hint: &str) -> Row {
    Row::Group { title: "Advanced".into(), hint: hint.into(), depth: 0, expanded: false }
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
    if RACRALLY.load(Relaxed) {
        return build_racrally(s, crt);
    }
    build_for(s, crt, HIOCTANE.load(Relaxed))
}

/// The menu for RAC Rally: the common options that reach its (software) picture and its controls, and its own.
fn build_racrally(s: &Settings, crt: &sr_crt::SharedCrt) -> Menu {
    let mut m = build_for(s, crt, false);
    let keep = [
        "mode", "resolution", "aspect", "vsync", "show_fps", "input", "steer_dead_zone", "trigger_dead_zone", "steer_sensitivity", "steer_curve",
        "pedal_curve", "master", "music", "sfx", "mixing",
    ];
    for row in m.tabs.iter_mut().flat_map(|t| &mut t.rows) {
        if matches!(row, Row::Item { item, .. } if item.id == "mixing") {
            *row = top(choice(
                "mixing",
                "Sound effect mixing",
                &["Original (22 kHz)", "Full rate (44.1 kHz)"],
                (!s.original_mixing) as usize,
                "Original: mixed at 22050 Hz like the game's own sound driver. Full: smoother pitch changes.",
            ));
        }
    }
    for t in &mut m.tabs {
        match t.title.as_str() {
            "Display" | "Controls" | "Audio" => t.rows.retain(|r| match r {
                Row::Group { .. } => false,
                Row::Item { item, .. } => keep.contains(&item.id.as_str()),
                _ => true,
            }),
            "Graphics" => {
                // (the options of the picture's own renderer shared with Hi-Octane; not yet its draw distance)
                t.rows = hioctane_graphics(s);
                for row in &mut t.rows {
                    if matches!(row, Row::Item { item, .. } if item.id == "view_distance") {
                        *row = top(choice(
                            "lighting",
                            "Night lighting",
                            &["Original (17 steps)", "Smooth", "Modern headlights"],
                            s.lighting as usize,
                            "Modern Renderer. Smooth: the same light without bands. Modern: two real beams, red rear lights.",
                        ));
                    }
                }
                for row in &mut t.rows {
                    if matches!(row, Row::Item { item, .. } if item.id == "renderer") {
                        *row = top(choice(
                            "renderer",
                            "Renderer",
                            &["Original (software)", "Modern Renderer"],
                            s.native_renderer as usize,
                            "Original: the 1996 picture. Modern Renderer: cars and scenery at full resolution. Applies when a stage starts.",
                        ));
                    }
                    if matches!(row, Row::Item { item, .. } if item.id == "frame_rate") {
                        *row = top(choice(
                            "frame_rate",
                            "Stage frame rate",
                            &["Original (50 steps a second)", "Interpolated (smooth)"],
                            s.interpolate as usize,
                            "Modern Renderer: a frame at every display refresh, between the driving's 50 steps a second.",
                        ));
                    }
                    if matches!(row, Row::Item { item, .. } if item.id == "hud") {
                        *row = top(choice(
                            "hud",
                            "Instruments",
                            &["Original (centred)", "Spread out"],
                            s.hud_spread as usize,
                            "Widescreen, Modern Renderer. Spread out: speed, times, mirror and rev counter at the sides of the screen.",
                        ));
                    }
                }
            }
            "Gameplay" => {
                t.rows = vec![
                    section("Driving"),
                    top(choice(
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
                ]
            }
            _ => {}
        }
    }
    m.heading = "RAC RALLY SETTINGS".into();
    m
}

/// Hi-Octane's Graphics tab: what its picture uses (its native renderer or its own software picture; none of
/// Screamer Rally's Glide options).
fn hioctane_graphics(s: &Settings) -> Vec<Row> {
    vec![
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
        top(number(
            "view_distance",
            "Draw distance",
            s.view_distance as i32,
            (100, 300, 50),
            "%",
            "Modern Renderer: how far the track, craft and fog reach. 100% = the original game's view.",
        )),
        top(choice(
            "hud",
            "Race HUD",
            &["Original (centred)", "Spread out"],
            s.hud_spread as usize,
            "Widescreen, Modern Renderer. Spread out: position, times, kills and map at the sides of the screen.",
        )),
        section("Frame rate & VSync"),
        top(choice(
            "frame_rate",
            "Race frame rate",
            &["Original (the game's steps)", "Interpolated (smooth)"],
            s.interpolate as usize,
            "Modern Renderer: extra frames between the game's steps (the game speed under Gameplay), shown one step later.",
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
            "Original: the 1995 picture (4:3). Modern Renderer: widescreen, smooth. Applies when a race starts.",
        )),
    ]
}

/// The menu for Hi-Octane (`hioctane`: its game speed, its Graphics tab, its heading) or Screamer.
fn build_for(s: &Settings, crt: &sr_crt::SharedCrt, hioctane: bool) -> Menu {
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
            ]
            .into_iter()
            // (Hi-Octane's menus are 2D pictures)
            .chain((!hioctane).then(|| sub(choice(
                    "wide_menus",
                    "Widescreen menus",
                    ON_OFF,
                    s.wide_menus as usize,
                    "Wider than 4:3: the 3D scenes of the menus fill the width; 2D pictures keep black sides.",
                ))))
            .collect(),
        },
        Tab {
            title: "Graphics".into(),
            page: 0,
            rows: if hioctane { hioctane_graphics(s) } else { vec![
                    section("Picture quality"),
                    top({
                        let (options, index) = crate::display::render_scale_options(s);
                        choice("render_scale", "Render scale", &options.iter().map(String::as_str).collect::<Vec<_>>(), index, crate::display::RENDER_SCALE_HINT)
                    }),
                    top(choice(
                        "filter",
                        "Texture filtering",
                        &["Sharp (nearest)", "Smooth (bilinear)", "As the game asks"],
                        match s.filter {
                            sr_render::Filter::Nearest => 0,
                            sr_render::Filter::Bilinear => 1,
                            sr_render::Filter::Game => 2,
                        },
                        "Nearest keeps the original texels crisp at any resolution.",
                    )),
                    advanced("Rarely changed: how overlaps and vertex positions are worked out (the 1997 way or exact)."),
                    sub(choice(
                        "depth",
                        "Hidden surfaces",
                        &["Depth buffer (correct)", "Polygon sorting (original)"],
                        (!s.depth_buffer) as usize,
                        "The game sorts polygons and sometimes draws a far one over a near one; the depth buffer resolves every pixel.",
                    )),
                    sub(choice(
                        "precise",
                        "Precise geometry",
                        ON_OFF,
                        s.precise_geometry as usize,
                        "Exact vertex positions: no wobbling polygons or seams at high resolutions.",
                    )),
                    section("Frame rate & VSync"),
                    top(choice(
                        "frame_rate",
                        "Race frame rate",
                        &["Original (the game's steps)", "Interpolated (smooth)"],
                        s.interpolate as usize,
                        "Extra frames between the game's simulation steps (shown one step, 30 ms at 33 per second, later).",
                    )),
                    sub(choice("fps_cap", "Frame rate limit", FPS_CAP_NAMES, fps_cap_index(s.fps_cap), "With VSync off and interpolated frames. VSync on: one frame per display refresh.")),
                    top(choice("vsync", "VSync", ON_OFF, s.vsync as usize, "Off: no waiting for the display (may tear on screens without variable refresh).")),
                    top(choice("show_fps", "Show frame rate", ON_OFF, s.show_fps as usize, "Frames per second in the bottom-left corner.")),
                    section("World & detail"),
                    top(choice(
                        "detail",
                        "Detail",
                        &["Maximum (all distances)", "Original (lower when far)"],
                        (!s.max_detail) as usize,
                        "Cars, track and scenery at their highest detail at any distance.",
                    )),
                    top(choice(
                        "visibility",
                        "World drawn",
                        &["Original (game's lists)", "Extended"],
                        s.visibility.min(1) as usize,
                        "Original: the game's hand-made lists (objects pop up). Extended: all it shows from the track in view.",
                    )),
                    section("Renderer"),
                    top(choice(
                        "renderer",
                        "Renderer",
                        &["Original (Glide)", "Modern Renderer"],
                        s.native_renderer as usize,
                        "Modern Renderer: the world drawn by a new renderer from the game's own data. Applies from the next race.",
                    )),
                    sub(choice(
                        "camera_collision",
                        "Camera collision",
                        ON_OFF,
                        s.camera_collision as usize,
                        "Modern Renderer: the chase cameras stay in front of walls instead of cutting through them.",
                    )),
                ] },
        },
        Tab {
            title: "Audio".into(),
            page: 0,
            rows: vec![
                section("Volume"),
                top(number("master", "Master volume", pct(s.master_volume), (0, 100, 5), "%", "On top of the game's own volume settings.")),
                if hioctane {
                    top(number("music", "Music", pct(s.music_volume), (0, 100, 5), "%", "The game's music (Sound Blaster FM)."))
                } else {
                    top(number("music", "Music (CD)", pct(s.music_volume), (0, 100, 5), "%", "The original CD soundtrack, read from your disc image."))
                },
                top(number("sfx", "Sound effects", pct(s.sfx_volume), (0, 100, 5), "%", "Engines, collisions, menus.")),
                section("Mixing"),
                top(choice(
                    "mixing",
                    "Sound effect mixing",
                    &["Original (11 kHz)", "Full rate (44.1 kHz)"],
                    (!s.original_mixing) as usize,
                    if hioctane {
                        "Original: mixed at 11025 Hz like a 1990s Sound Blaster driver. Full: smoother pitch changes."
                    } else {
                        "Original: mixed at 11025 Hz like the 1997 sound driver. Full: smoother pitch changes."
                    },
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
                top(choice("menu_buttons", "Controller menu buttons", ON_OFF, s.menu_buttons as usize, "D-pad = arrows, A = Enter, B / Start = Esc, Back = this menu.")),
                top(choice(
                    "vibration",
                    "Vibration",
                    &["Off", "Low", "Medium", "High"],
                    p.vibration.index(),
                    "Controller motors in races: impacts, landings, the road surface. Not with the keyboard.",
                )),
                section("Controller dead zones"),
                top(number("steer_dead_zone", "Steering dead zone", pct(p.steer_dead_zone), (0, 50, 1), "%", "Stick travel ignored around the centre.")),
                top(number("trigger_dead_zone", "Trigger dead zone", pct(p.trigger_dead_zone), (0, 50, 1), "%", "Trigger travel ignored at rest.")),
                advanced("Rarely changed: the game's own joystick dead zone."),
                sub(choice(
                    "compensate",
                    "Remove the game's dead zone",
                    ON_OFF,
                    p.compensate_game_dead_zone as usize,
                    "The game ignores the first 10% of joystick travel; On = only the dead zones above apply.",
                )),
                section("Controller response"),
                top(number("steer_sensitivity", "Steering sensitivity", pct(p.steer_sensitivity), (50, 200, 5), "%", "Multiplier on the stick before the game's own steering curve.")),
                top(choice("steer_curve", "Steering response", CURVE_NAMES, curve_index(p.steer_curve), "Higher = finer control near the centre.")),
                top(choice("pedal_curve", "Pedal response", CURVE_NAMES, curve_index(p.pedal_curve), "Higher = finer control at light throttle and brake.")),
            ]
            .into_iter()
            // Hi-Octane: its own button map (`hioctane_keys`: the menu buttons not used), no vibration, the game's
            // dead zone left as it is (`hioctane_pad`)
            .filter(|r| {
                !hioctane
                    || !matches!(r, Row::Group { .. })
                        && !matches!(r, Row::Item { item, .. } if ["menu_buttons", "vibration", "compensate"].contains(&item.id.as_str()))
            })
            .collect(),
        },
        Tab {
            title: "Gameplay".into(),
            page: 0,
            rows: [
                if hioctane {
                    vec![
                        section("Speed"),
                        top(number(
                            "game_speed",
                            "Game speed",
                            s.game_speed as i32,
                            (15, 30, 1),
                            " steps/s",
                            "One race step per picture: the game ran as fast as the PC could. 22 = as in 1995.",
                        )),
                    ]
                } else {
                    Vec::new()
                },
                if hioctane { Vec::new() } else { vec![
                section("Game"),
                top(choice(
                    "unlock_all",
                    "Unlock all content",
                    ON_OFF,
                    s.unlock_all as usize,
                    "All tracks, championships and the bonus car. Your saved progress is not changed.",
                )),
                top(choice(
                    "conditions",
                    "Race conditions",
                    &["Game's choice", "Day", "Night", "Fog", "No fog"],
                    s.conditions.min(sr_runtime::conditions::NO_FOG) as usize,
                    "No fog clears foggy stages and keeps night races dark. Changes apply mid-race.",
                )),
                section("Driving"),
                top(choice(
                    "autopilot",
                    "Autopilot",
                    if sr_runtime::autopilot::locked_off() { &["Off"] } else { ON_OFF },
                    sr_runtime::autopilot::is_on() as usize,
                    if sr_runtime::autopilot::locked_off() {
                        "Manual driving is locked on for this profile."
                    } else {
                        "The game's own AI drives your car. Tab or the left stick click switch it at any time."
                    },
                )),
                advanced("Rarely changed: the simulation rate, which the car physics depends on."),
                sub(choice(
                    "sim_rate",
                    "Simulation rate",
                    &["33 per second (1997)", "50 per second", "25 per second"],
                    match s.simulation_rate {
                        0..=27 => 2,
                        28..=40 => 0,
                        _ => 1,
                    },
                    "The car physics depends on it: at 33, cars handle as on 1997 PCs. The picture stays smooth.",
                )),
                ] },
            ]
            .concat(),
        },
        crate::crt_menu::tab(s, crt),
    ];
    let mut m = Menu::new(tabs);
    if hioctane {
        m.heading = "HI-OCTANE SETTINGS".into();
    }
    m.toast_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(8));
    update_inactive(&mut m);
    m
}

/// Dim the options that have no effect with the current values of the ones they depend on.
fn update_inactive(menu: &mut Menu) {
    if let Some(i) = menu.item_mut("autopilot") {
        i.inactive = sr_runtime::autopilot::locked_off();
    }
    // the limit paces interpolated frames only (`interp` and `native::menus` read it then)
    let interpolated = index(menu, "frame_rate") == 1;
    let vsync = index(menu, "vsync") == 1;
    // in 4:3 the picture is pillarboxed: there is no width for the menus' scenes to fill
    let wide = sr_render::Aspect::from_index(index(menu, "aspect")) != sr_render::Aspect::Classic4x3;
    if let Some(i) = menu.item_mut("fps_cap") {
        i.inactive = !interpolated || vsync;
    }
    if let Some(i) = menu.item_mut("wide_menus") {
        i.inactive = !wide;
    }
    // camera collision corrects the native renderer's camera only
    let native = index(menu, "renderer") == 1;
    if let Some(i) = menu.item_mut("camera_collision") {
        i.inactive = !native;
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
                sr_render::window::set_mode(ctx.hwnd, crate::session_window_mode(s.window));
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
            "wide_menus" => {
                s.wide_menus = index(menu, "wide_menus") == 1;
                sr_runtime::widescreen::MENUS_WIDE.store(s.wide_menus, Relaxed);
            }
            "aspect" => {
                crate::display::apply_aspect(ctx, &mut s, index(menu, id));
                display = true;
            }
            "filter" => {
                let i = index(menu, "filter");
                s.filter = [sr_render::Filter::Nearest, sr_render::Filter::Bilinear, sr_render::Filter::Game][i.min(2)];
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
            "depth" => {
                s.depth_buffer = index(menu, "depth") == 0;
                ctx.live.depth.store(s.depth_buffer, Relaxed);
            }
            "detail" => {
                s.max_detail = index(menu, "detail") == 0;
                sr_runtime::lod::set_forced(s.max_detail);
            }
            "visibility" => {
                s.visibility = index(menu, "visibility").min(1) as u8;
                sr_runtime::visibility::set_mode(s.visibility);
            }
            "precise" => {
                s.precise_geometry = index(menu, "precise") == 1;
                sr_runtime::subpixel::set_enabled(s.precise_geometry);
            }
            "renderer" => {
                s.native_renderer = index(menu, "renderer") == 1;
                sr_runtime::native::frame::set_requested(crate::session_native_renderer(s.native_renderer));
            }
            "camera_collision" => {
                s.camera_collision = index(menu, "camera_collision") == 1;
                sr_runtime::native::camera::set_enabled(s.camera_collision);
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
            "menu_buttons" => s.menu_buttons = index(menu, "menu_buttons") == 1,
            "steer_dead_zone" => s.pad.steer_dead_zone = num(menu, id) as f32 / 100.0,
            "trigger_dead_zone" => s.pad.trigger_dead_zone = num(menu, id) as f32 / 100.0,
            "steer_sensitivity" => s.pad.steer_sensitivity = num(menu, id) as f32 / 100.0,
            "steer_curve" => s.pad.steer_curve = CURVES[index(menu, id).min(CURVES.len() - 1)],
            "pedal_curve" => s.pad.pedal_curve = CURVES[index(menu, id).min(CURVES.len() - 1)],
            "compensate" => s.pad.compensate_game_dead_zone = index(menu, id) == 1,
            "vibration" => s.pad.vibration = sr_input::rumble::Level::ALL[index(menu, id).min(3)],
            "game_speed" => {
                s.game_speed = num(menu, id).clamp(15, 30) as u32;
                sr_runtime::pacing::set_game_hz(s.game_speed);
            }
            "view_distance" => {
                s.view_distance = num(menu, id).clamp(100, 300) as u32;
                sr_runtime::profile::hioctane_scene::set_view_distance(s.view_distance);
            }
            "hud" => {
                s.hud_spread = index(menu, id) == 1;
                sr_runtime::profile::hioctane_hud::set_spread(s.hud_spread);
            }
            "lighting" => {
                s.lighting = index(menu, id) as u8;
                sr_runtime::profile::racrally_scene::set_lighting(s.lighting);
            }
            "auto_first_gear" => {
                s.auto_first_gear = index(menu, id) == 1;
                sr_runtime::profile::racrally::set_auto_first(s.auto_first_gear);
            }
            "steady_headlights" => {
                s.steady_headlights = index(menu, id) == 1;
                sr_runtime::profile::racrally::set_steady_lights(s.steady_headlights);
            }
            "sim_rate" => {
                s.simulation_rate = [33, 50, 25][index(menu, "sim_rate").min(2)];
                sr_runtime::pacing::set_rate(s.simulation_rate);
            }
            "autopilot" => {
                sr_runtime::autopilot::set(index(menu, "autopilot") == 1);
            }
            "conditions" => {
                s.conditions = index(menu, "conditions").min(sr_runtime::conditions::NO_FOG as usize) as u8;
                sr_runtime::conditions::set(s.conditions);
            }
            "unlock_all" => {
                s.unlock_all = index(menu, "unlock_all") == 1;
                sr_runtime::unlock::set_enabled(s.unlock_all);
            }
            _ => {}
        }
    }
    // (Hi-Octane: its own buttons over the player's dead zones and curves; else every change here put Rally's map
    // on the controller, the weapons and the view lost)
    *ctx.pad.lock().unwrap() = if HIOCTANE.load(Relaxed) {
        crate::hioctane_pad(&s.pad)
    } else if RACRALLY.load(Relaxed) {
        crate::racrally_pad(&s.pad)
    } else {
        s.pad.clone()
    };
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
    fn hioctane_game_speed_shown_and_fitting() {
        let m = build_for(&Settings::default(), &sr_crt::CrtLive::new(Default::default(), None), true);
        assert!(m.layout_problems().is_empty(), "{:#?}", m.layout_problems());
        assert!(matches!(m.item("game_speed").map(|i| &i.value), Some(Value::Number { value: 22, min: 15, max: 30, .. })));
        assert!(matches!(m.item("view_distance").map(|i| &i.value), Some(Value::Number { value: 300, min: 100, max: 300, .. })));
        assert!(m.item("hud").is_some());
        for (w, h, scale) in [(1280, 720, 2), (960, 720, 2), (1280, 800, 2)] {
            let l = Layout::new(&m, w, h);
            assert_eq!((l.scale, l.scrolls), (scale, false), "{w} x {h}");
        }
    }

    #[test]
    fn racrally_menu_fitting() {
        let m = build_racrally(&Settings::default(), &sr_crt::CrtLive::new(Default::default(), None));
        assert!(m.layout_problems().is_empty(), "{:#?}", m.layout_problems());
        assert!(matches!(m.item("auto_first_gear").map(|i| &i.value), Some(Value::Choice { index: 1, .. })));
        assert!(matches!(m.item("steady_headlights").map(|i| &i.value), Some(Value::Choice { index: 1, .. })));
        assert!(m.item("renderer").is_some() && m.item("filter").is_some() && m.item("render_scale").is_some() && m.item("view_distance").is_none());
        assert!(matches!(m.item("frame_rate").map(|i| &i.value), Some(Value::Choice { index: 1, .. })) && m.item("fps_cap").is_some());
        assert!(matches!(m.item("lighting").map(|i| &i.value), Some(Value::Choice { index: 1, .. })));
        assert!(matches!(m.item("hud").map(|i| &i.value), Some(Value::Choice { index: 1, .. })));
        assert!(m.item("mode").is_some() && m.item("steer_dead_zone").is_some() && m.item("autopilot").is_none() && m.item("music").is_some() && m.item("sfx").is_some());
        assert!(matches!(m.item("mixing").map(|i| &i.value), Some(Value::Choice { options, .. }) if options[0].contains("22 kHz")));
    }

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
            "mode", "resolution", "wide_menus", "aspect", "render_scale", "filter", "vsync", "frame_rate", "depth", "detail", "visibility", "precise", "renderer", "show_fps", "fps_cap", "master",
            "music", "sfx", "mixing", "input", "menu_buttons", "steer_dead_zone", "trigger_dead_zone", "steer_sensitivity", "steer_curve", "pedal_curve", "compensate", "sim_rate",
            "autopilot", "unlock_all", "conditions", "vibration", "camera_collision",
        ] {
            assert!(ids.contains(&id), "{id} missing");
        }
        assert_eq!(ids.len(), 33);
        // every tab, every group open, without scrolling at 720p, 1080p and 2160p, 16:9 and 4:3
        for (w, h, scale) in [(1280, 720, 2), (960, 720, 2), (1920, 1080, 2), (1440, 1080, 2), (3840, 2160, 4), (2880, 2160, 4)] {
            let l = Layout::new(&m, w, h);
            assert_eq!((l.scale, l.scrolls), (scale, false), "{w} x {h}");
        }
    }

    #[test]
    fn dependent_options_dimmed() {
        let mut s = Settings::default();
        s.interpolate = false;
        s.aspect = sr_render::Aspect::Classic4x3;
        let crt = sr_crt::CrtLive::new(Default::default(), None);
        let m = build(&s, &crt);
        assert!(m.item("fps_cap").unwrap().inactive);
        assert!(m.item("wide_menus").unwrap().inactive);
        s.interpolate = true;
        for a in [sr_render::Aspect::Auto, sr_render::Aspect::Wide16x9, sr_render::Aspect::Wide21x9, sr_render::Aspect::Wide32x9] {
            s.aspect = a;
            let m = build(&s, &crt);
            // (VSync on: the display is the limit)
            assert!(m.item("fps_cap").unwrap().inactive);
            assert!(!m.item("wide_menus").unwrap().inactive);
        }
        s.vsync = false;
        assert!(!build(&s, &crt).item("fps_cap").unwrap().inactive);
    }
}
