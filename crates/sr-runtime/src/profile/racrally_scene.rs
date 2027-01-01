//! Stage 4: RAC Rally's road, scenery and cars for the native renderer (`sr_scene`), read from the game's memory and its work
//! file.
//!
//! At a stage's load the game writes its whole geometry to `C:\SR\VAR\CRSFILE1`, in blocks of 16 sections across the
//! road; it keeps eight blocks in memory and draws, far to near, the quads and the sprites (trees, people) of the
//! sections around the car. Here the file is read once per stage (`Stage`) and the sections around the view are built
//! into one mesh at every drawn frame.
//!
//! Units: the game's 16.16 coordinates (x, y down, z) times `SCALE` are the scene's. The game's view is (point -
//! position `[eeb7c]`) through the matrix `[ee37c]` (row vectors), z negative forward, focal `[edfc8]` about the view's
//! centre.
//!
//! Cars: the game works out each car's matrices (body, shadow, wheels), then its drawing is passed over (`car_shadow`,
//! `car_body`) and the same matrices place the car's model in the mesh.
//!
//! Rain and snow: the particles of the sections `41568` would draw, worked out as it does and over the whole width of a
//! widescreen view (`fall`). The drops on the windscreen are a layer of their own under the dashboard (`drops`).
//!
//! What the game still draws itself in the main view (the dashboard) lies over the native view: during it the
//! game's world textures and sprites are swapped for copies of one index (`KEY`), its backdrop for a fill of it
//! (`backdrop`), and the native view shows wherever the index is left (`vga::Underlay`). The originals are back before the
//! mirror and the instruments (`view_done`).
//!
//! `SR_RAC_NATIVE=0`: off. `SR_RAC_CPU=DIR,FRAME[,FRAME...]` (diagnostics, headless): at those drawn frames the game's
//! picture (`gameN.ppm`), the scene drawn on the CPU with the same view (`cpuN.ppm`) and the two together
//! (`mixN.ppm`); with `SR_RAC_NATIVE=fake` the game draws its own world, to compare. `SR_RAC_WEATHER`: `weather`.
//! `SR_RAC_LIGHTS=0..3`: the player's headlights, 0 = both broken. `SR_RAC_FALL=0..65536`: how much rain or snow falls. `SR_RAC_FOG=0..255`: how thick the fog is. `SR_RAC_WIDE=N`: the mixed pictures as a widescreen
//! display shows them, N pixels wider on each side.

use std::sync::Mutex;

use crate::Machine;
use crate::cpu::HookFrame;
use crate::hooks::HookResult;
use crate::mem;
use crate::native::scene::{Blend, Beams, Camera, Combine, DistanceShade, FrameData, FrameMesh, Material, Mesh, MeshRange, Mipmaps, Projection, SceneData, TexFormat, TextureData, TextureUpdate, Vertex, View, Wrap};

// link addresses
/// The blocks in the work file: offset, length.
const BLOCKS: u32 = 0x99db0;
const MAX_BLOCKS: u32 = 0x200;
const SECTIONS: u32 = 0x1404f2;
const WORK_FILE: &str = "C:\\SR\\VAR\\CRSFILE1";
/// 16 bytes per texture: picture, flag, height, holes (u8), repeat shifts of u and v (u8 each).
const TEXTURES: u32 = 0xeebc4;
const SPRITE_SIZES: u32 = 0x1421e6;
const SPRITES: u32 = 0xefbc4;
/// The palette the stage fades to: blue, green, red, 0 (8 bits).
const PALETTE: u32 = 0x9c1b0;
const VIEW_POS: u32 = 0xeeb7c;
const VIEW_ROT: u32 = 0xee37c;
const HEADING: u32 = 0xeeb88;
const FOCAL: u32 = 0xedfc8;
const CENTRE: u32 = 0xee96c;
const VIEW_SIZE: u32 = 0xee95c;
const VIEW_AT: u32 = 0xedf78;
const VIEW_BUF: u32 = 0xee89c;
/// The scale of the view (256 = whole).
const VIEW_SCALE: u32 = 0xedde4;
const SECTION_AT: u32 = 0xeebc0;
const RANGE: u32 = 0xedf6c;
const BACKDROP: u32 = 0x8bd14;
const HORIZON: u32 = 0xe2538;
const WEATHER: u32 = 0x1404f6;
/// Night or fog: distances through `SHADE_OF` (a level per unit of distance) and `SHADES` (17 levels x 256 colours).
const SHADED: u32 = 0xf9204;
const SHADE_LIMIT: u32 = 0xee974;
const SHADE_OF: u32 = 0xf9310;
const SHADES: u32 = 0xf9810;
const SHADES_LEN: u32 = 0x1100;
const CAMERA_KIND: u32 = 0xededc;
/// The cars' records (400h each; +1Ch: the headlights' state) and the player's number.
const CARS: u32 = 0x10293c;
const PLAYER: u32 = 0x123214;
const IN_MIRROR: u32 = 0xedfa8;
/// The smoke's blend tables and pictures: 16 pairs (table, sprite id), and the table of the first kind.
const SMOKE_KINDS: u32 = 0x8b13c;
const SMOKE_TABLE: u32 = 0xfcb10;
/// The smoke and dust puffs of the main view (`408c1` copies them): 64 of each: kind (0 none, 1, 2), age, x, y, z,
/// section.
const PUFFS: u32 = 0x101878;
/// Per section 64 bytes; the word at +2Ch: its ground (low byte), of 16 bytes each, whose first's low nibble is the
/// puffs' pair in `SMOKE_KINDS`.
const SECTION_INFO: u32 = 0x8bd0c;
const GROUNDS: u32 = 0x1405e8;
/// The full colour of the first table's puffs (smoke) and of the other's (dust), as the tables have them.
const SMOKE: [u8; 3] = [216, 216, 216];
const DUST: [u8; 3] = [208, 184, 160];

/// In `35c52` (the backdrop): the horizon is worked out, nothing drawn yet; and a plain `ret`.
const BACKDROP_AT: u32 = 0x35c57;
const BACKDROP_RET: u32 = 0x35ce6;
/// After the main view (before the mirror and the instruments).
const VIEW_DONE: u32 = 0x37165;
/// Night: the flat colour of a quad past the headlights set (`mov [ee914], 6060606h`), and its drawing.
const DARK_QUAD: u32 = 0x33a9a;
const DARK_QUAD_DRAWN: u32 = 0x33aa4;
const FLAT_COLOUR: u32 = 0xee914;
const STAGE_START: u32 = 0x20f12;
/// A stage's weather chosen: `mov [1404f6], eax`.
const WEATHER_SET: u32 = 0x27ca6;

/// The index that marks "3D here": no car, instrument or other thing the game draws in a stage uses it (counted over
/// the cars' pictures and the finished frames of the survey's stages).
const KEY: u8 = 151;

/// Scene units per unit of the game's.
const SCALE: f64 = 64.0;
/// The game's near plane, 1/16.
const NEAR: f64 = 1.0 / 16.0;
/// Sprites stand this much nearer than their foot (units): the game draws them after their section's quads.
const SPRITE_PULL: f64 = 3.0;
/// Quads no farther apart than this (units) are in one plane (`coincide`); the later one is drawn this much nearer, at
/// most this part of its distance.
const SAME_PLANE: f64 = 0.3;
const OVER_PULL: f64 = 1.0;
const OVER_PART: f64 = 0.01;
/// The backdrop's depth (units), behind everything.
const FAR: f64 = 60_000.0;
/// How much nearer than the ground a car and its shadow are drawn, and a wheel's face than the body.
const CAR_PULL: f64 = 1.5;
const WHEEL_PULL: f64 = 0.4;
/// The drawing of one car (`412b3`): its matrices are ready where the shadow's part (`37745`) starts; the body and
/// wheels' is `37812`.
const CAR_SHADOW: u32 = 0x37745;
const CAR_SHADOW_RET: u32 = 0x37775;
const CAR_BODY: u32 = 0x37812;
const CAR_BODY_RET: u32 = 0x379b0;
/// In `412b3`: `cmp edx, [ee974]`, edx the car's place in the shading: past it the game leaves the car out. And what
/// follows for a car that is drawn.
const CAR_LIMIT: u32 = 0x4141e;
const CAR_WITHIN: u32 = 0x4142a;
/// The car being drawn: its number x 8, type, tail lights (1 = brakes, 2 = on), headlights, darkness, its section's.
const CAR_SLOT: u32 = 0x100c9c;
const CAR_KIND: u32 = 0x100960;
const CAR_TAIL: u32 = 0x1009b0;
const CAR_HEAD: u32 = 0x1009b4;
const CAR_LEVEL: u32 = 0xee98c;
/// Per car its section, for the drawing order.
const CAR_SECTIONS: u32 = 0x1009dc;
const SECTION_SHADE: u32 = 0x1028ca;
/// Per type the models of its parts (body, shadow, wheels; 8 places each): all of them are there in every stage.
const TYPES: u32 = 6;
const TYPE_MODELS: u32 = 0x100ca0;
/// Per slot (a car's 8 to 13: body, shadow, wheels): matrix; per matrix: the turn, the place.
const CAR_MATRICES: u32 = 0x100e80;
const MODEL_TURNS: u32 = 0xee5bc;
const MODEL_PLACES: u32 = 0xee5d8;
/// Per type the pages, the pictures with lights on, the body's sides next to the wheels.
const CAR_PAGES: u32 = 0x8bd9c;
const CAR_LIGHTS: [u32; 3] = [0x100632, 0x10064a, 0x100662];
const CAR_PANELS: [u32; 2] = [0xff95a, 0xff972];
/// Rain and snow of a section (`41568`, esi its record: +2 the section) and the end of it.
const FALL: u32 = 0x41568;
const FALL_RET: u32 = 0x41859;
/// 1 rain, 2 snow; how much of it (of 10000h); its clock; per particle its height and chance; its drift by height.
const FALL_KIND: u32 = 0xf43d0;
const FALL_DENSITY: u32 = 0xf74ac;
const FALL_CLOCK: u32 = 0xf44a4;
const FALL_HEIGHTS: u32 = 0xf44a8;
const FALL_CHANCES: u32 = 0xf48a8;
const FALL_DRIFT: [u32; 2] = [0xf6ca8, 0xf70a8];
/// The view's roll (0 = level) and the lean of the fall with it, by height.
const ROLL: u32 = 0xe2588;
const ROLL_LEAN: u32 = 0xe35bc;
/// The sections in memory (128: their records, whose words at +4.. are their corners), the points.
const SECTION_RECORDS: u32 = 0xc5c64;
const POINTS: u32 = 0xb3c64;
const POINT_BASE: u32 = 0x1011e0;
/// The drops on the windscreen, a byte per pixel from row 52 on (0 none, 1..4 a row of `DROP_BLENDS`); the
/// windscreen's rows.
const DROPS: u32 = 0x8bd54;
const DROP_BLENDS: u32 = 0xfed10;
const DROPS_TOP: u32 = 52;
const WINDSCREEN: [u32; 2] = [0xeddec, 0xeddf0];
/// `40387`: the view (all of the picture in the car) goes white while the car is put back on the road.
const WHITE_VIEW: u32 = 0x403b0;
const WHITE_PICTURE: u32 = 0x403e4;
const WHITE: u8 = 0x3b;
/// The kind of race and the size of the view (0: whole).
const RACE: u32 = 0x8be08;
const VIEW_KIND: u32 = 0xedee0;
const BACKDROP_ROWS: u32 = 380;
const BACKDROP_ABOVE: f64 = 280.0;
const ATLAS_W: u32 = 1024;

/// Texture corners of a quad's corners, by its orientation (`eea5c`).
const TURNS: [[usize; 4]; 8] = [[0, 1, 2, 3], [1, 0, 3, 2], [3, 2, 1, 0], [2, 3, 0, 1], [0, 3, 2, 1], [3, 0, 1, 2], [1, 2, 3, 0], [2, 1, 0, 3]];
const CORNERS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

fn rd(a: u32) -> u32 {
    unsafe { mem::rd32(a) }
}
fn rd16(a: u32) -> u32 {
    (unsafe { mem::rd16(a) }) as u32
}
fn rd8(a: u32) -> u32 {
    (unsafe { mem::rd8(a) }) as u32
}
fn fx(v: u32) -> f64 {
    v as i32 as f64 / 65536.0
}

fn mode() -> &'static str {
    static M: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    M.get_or_init(|| std::env::var("SR_RAC_NATIVE").unwrap_or_else(|_| "1".into()))
}
fn fake() -> bool {
    mode() == "fake"
}

pub fn install(m: &mut Machine) -> Result<(), String> {
    if mode() == "0" {
        return Ok(());
    }
    m.install_observer("rac native: a stage starts", STAGE_START, stage_start)?;
    m.install_observer("rac native: backdrop (the key under the native view)", BACKDROP_AT, backdrop)?;
    m.install_observer("rac native: a quad in the dark", DARK_QUAD, dark_quad)?;
    m.install_observer("rac native: a car far off in the fog", CAR_LIMIT, car_limit)?;
    m.install_observer("rac native: a car's shadow", CAR_SHADOW, car_shadow)?;
    m.install_observer("rac native: a car's body and wheels", CAR_BODY, car_body)?;
    m.install_observer("rac native: main view drawn", VIEW_DONE, view_done)?;
    m.install_observer("rac native: rain or snow over a section", FALL, fall_section)?;
    m.install_observer("rac native: the view goes white", WHITE_VIEW, white)?;
    m.install_observer("rac native: the picture goes white", WHITE_PICTURE, white)?;
    if std::env::var_os("SR_RAC_WEATHER").is_some() {
        m.install_observer("rac native: weather (SR_RAC_WEATHER)", WEATHER_SET, weather)?;
    }
    crate::vga::set_underlay(underlay);
    crate::vga::set_sides(super::racrally_hud::split);
    crate::view::set_hud_reach(super::hioctane_hud::REACH);
    Ok(())
}

/// `SR_RAC_WEATHER=0..6` (diagnostics): every stage's weather (dry, wet, snow, each by day and by night; 6 fog).
fn weather(_: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    if let Some(w) = std::env::var("SR_RAC_WEATHER").ok().and_then(|v| v.parse().ok()).filter(|w| *w <= 6) {
        f.eax = w;
    }
    HookResult::Resume(tramp)
}

// ---------------------------------------------------------------------------------------------------------------
// The stage's geometry (the work file)

#[derive(Clone, Copy, Debug, PartialEq)]
struct Quad {
    corners: [[f64; 3]; 4],
    normals: [[f64; 3]; 2],
    texture: u8,
    turn: u8,
    /// How many quads of its section it lies on (`lying`).
    over: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sprite {
    foot: [f64; 3],
    id: u8,
    mirrored: bool,
    /// Its height, units.
    height: f64,
}

#[derive(Clone, Debug, Default)]
struct Section {
    quads: Vec<Quad>,
    sprites: Vec<Sprite>,
}

/// One block of the work file (number `block`): its sections. None: not a block (cut short, an index out of range).
fn parse_block(d: &[u8], block: u32) -> Option<Vec<Section>> {
    let u16_at = |o: usize| d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let i16_at = |o: usize| u16_at(o).map(|v| v as u16 as i16 as f64);
    let i32_at = |o: usize| d.get(o..o + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap()) as f64 / 65536.0);
    // the indices are of the game's tables, where the block has its slot of eight
    let slot = (block & 7) as usize;
    let (sec_table, sec_base, quad_table, quad_base, verts) = (u16_at(2)?, u16_at(4)?, u16_at(6)?, u16_at(8)?, u16_at(10)?);
    let sections = u16_at(12)?;
    let vertex = |i: usize| {
        let o = verts + 12 * i.checked_sub(slot * 1024)?;
        Some([i32_at(o)?, i32_at(o + 4)?, i32_at(o + 8)?])
    };
    let quad = |i: usize| {
        let o = quad_base + u16_at(quad_table + 2 * i.checked_sub(slot * 512)?)?;
        let (count, tex, one_plane) = (u16_at(o)?, u16_at(o + 2)?, u16_at(o + 4)? != 0);
        if count != 4 {
            return None;
        }
        let n = |o: usize| Some([i16_at(o)?, i16_at(o + 2)?, i16_at(o + 4)?]);
        let first = n(o + 6)?;
        let c = |k: usize| vertex(u16_at(o + 18 + 2 * k)?);
        Some(Quad {
            corners: [c(0)?, c(1)?, c(2)?, c(3)?],
            normals: [first, if one_plane { first } else { n(o + 12)? }],
            texture: tex as u8,
            turn: (tex >> 12) as u8 & 7,
            over: 0,
        })
    };
    let mut out = Vec::with_capacity(sections);
    for i in 0..sections {
        let mut o = sec_base + u16_at(sec_table + 2 * i)?;
        let quads = u16_at(o)?;
        o += 16;
        let mut s = Section::default();
        for _ in 0..quads {
            let (q, sprites) = (u16_at(o)?, u16_at(o + 2)?);
            o += 4;
            s.quads.extend(quad(q));
            for _ in 0..sprites {
                let (v, attr, size) = (u16_at(o)?, u16_at(o + 2)?, u16_at(o + 4)?);
                o += 8;
                if attr & 0xff != 0 {
                    s.sprites.push(Sprite { foot: vertex(v)?, id: attr as u8, mirrored: attr & 0x8000 != 0, height: size as f64 / 2.0 });
                }
            }
        }
        lying(&mut s.quads);
        out.push(s);
    }
    Some(out)
}

/// A wall or fence along a wood stands in the wood's own plane, on the same corners: the game draws it later, so it is
/// seen; by depth alone the two flicker. Counts for each quad the earlier ones it lies on (`Quad::over`).
fn lying(quads: &mut [Quad]) {
    for i in 1..quads.len() {
        let (before, rest) = quads.split_at_mut(i);
        let q = &mut rest[0];
        q.over = before.iter().filter(|p| coincide(p, q)).map(|p| p.over + 1).max().unwrap_or(0);
    }
}

/// Two quads facing the same way, in one plane (within `SAME_PLANE`) and over each other.
fn coincide(p: &Quad, q: &Quad) -> bool {
    let apart = |k: usize| {
        let ends = |q: &Quad| q.corners.iter().fold((f64::MAX, f64::MIN), |(a, b), c| (a.min(c[k]), b.max(c[k])));
        let (a, b) = (ends(p), ends(q));
        a.0 > b.1 + SAME_PLANE || b.0 > a.1 + SAME_PLANE
    };
    if (0..3).any(apart) {
        return false;
    }
    let sub = |a: &[f64; 3], b: &[f64; 3]| -> [f64; 3] { std::array::from_fn(|k| a[k] - b[k]) };
    let cross = |a: &[f64; 3], b: &[f64; 3]| -> [f64; 3] { std::array::from_fn(|k| a[(k + 1) % 3] * b[(k + 2) % 3] - a[(k + 2) % 3] * b[(k + 1) % 3]) };
    // (by the diagonals: a quad may have two corners in one place)
    let normal = |q: &Quad| {
        let n = cross(&sub(&q.corners[2], &q.corners[0]), &sub(&q.corners[3], &q.corners[1]));
        let l = dot(&n, &n).sqrt();
        (l > 1e-6).then(|| n.map(|v| v / l))
    };
    let (Some(np), Some(nq)) = (normal(p), normal(q)) else { return false };
    if dot(&np, &nq) <= 0.0 {
        return false;
    }
    // places spread over b that are within a
    let on = |a: &Quad, n: &[f64; 3], b: &Quad| {
        if b.corners.iter().any(|c| dot(n, &sub(c, &a.corners[0])).abs() > SAME_PLANE) {
            return false;
        }
        let steps = [0.1, 0.3, 0.5, 0.7, 0.9];
        steps.iter().flat_map(|u| steps.iter().map(move |v| (u, v))).any(|(u, v)| {
            let at: [f64; 3] = std::array::from_fn(|k| {
                let c = |i: usize| b.corners[i][k];
                (1.0 - v) * ((1.0 - u) * c(0) + u * c(1)) + v * ((1.0 - u) * c(3) + u * c(2))
            });
            (0..4).all(|i| dot(n, &cross(&sub(&a.corners[(i + 1) % 4], &a.corners[i]), &sub(&at, &a.corners[i]))) > -1e-9)
        })
    };
    on(p, &np, q) || on(q, &nq, p)
}

fn read_stage(m: &Machine) -> Result<Vec<Section>, String> {
    let crate::vfs::Node::HostFile(path) = m.vfs.lookup(WORK_FILE).ok_or("no work file")? else { return Err("the work file is not a file".into()) };
    let file = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let count = rd(m.img.link(SECTIONS));
    let mut out = Vec::new();
    for b in 0..MAX_BLOCKS.min(count.div_ceil(16)) {
        let at = m.img.link(BLOCKS) + 8 * b;
        let (from, len) = (rd(at) as usize, rd(at + 4) as usize);
        let d = from.checked_add(len).and_then(|to| file.get(from..to)).ok_or(format!("block {b}: {from} + {len} beyond the file"))?;
        let mut sections = parse_block(d, b).ok_or(format!("block {b} not understood"))?;
        sections.resize(16, Section::default());
        out.append(&mut sections);
    }
    // the game leaves the last one out (`3366e`)
    out.truncate((count as usize).saturating_sub(1));
    if out.is_empty() { Err("no sections".into()) } else { Ok(out) }
}

// ---------------------------------------------------------------------------------------------------------------
// The cars

/// What a car's side is drawn with.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Paint {
    /// One of the type's pages, and the side's corner in it.
    Page(u8, [u8; 2]),
    Flat(u8),
    Shadow,
}

#[derive(Clone, Debug)]
struct CarQuad {
    corners: Vec<[f64; 3]>,
    normal: [f64; 3],
    /// Texels in the page.
    uv: Vec<[f64; 2]>,
    paint: Paint,
}

/// A type of car: its parts as the game's slots have them (body, shadow, four wheels).
#[derive(Clone, Debug, Default)]
struct CarModel {
    parts: [Vec<CarQuad>; 6],
    /// Sides with their lights on: (side, the corner of its other picture in page 2): the brakes, the tail lights in the
    /// dark, the headlights.
    lights: [Vec<(usize, [u8; 2])>; 3],
    /// The body's sides that must be seen for the wheels' faces to be (the first two wheels, the others).
    panels: [usize; 2],
    /// The wheels' side that lies in the body, and the face.
    wheel: [usize; 2],
    /// Materials of the pages.
    pages: [u32; 3],
}

/// The uv (in 256ths of the axes) of a point of the plane through `axes` (corner, u end, v end).
fn on_axes(p: &[f64; 3], axes: &[[f64; 3]; 3]) -> [f64; 2] {
    let d = |a: &[f64; 3]| std::array::from_fn::<f64, 3, _>(|k| a[k] - axes[0][k]);
    let (u, v, w) = (d(&axes[1]), d(&axes[2]), d(p));
    let (uu, uv, vv, wu, wv) = (dot(&u, &u), dot(&u, &v), dot(&v, &v), dot(&w, &u), dot(&w, &v));
    let det = uu * vv - uv * uv;
    if det.abs() < 1e-12 { [0.0; 2] } else { [(wu * vv - wv * uv) / det * 256.0, (wv * uu - wu * uv) / det * 256.0] }
}

/// A part's sides from its model (`265fc`, `37b2a`, `37d12`): +6 / +8 the sides' offsets and their start, +0Ah the
/// points (3 x i32), +0Eh / +10h how many. A side: corners, picture, normals, corner indices, its texture rectangle.
/// `page`: the type's pages (for the flat colours).
fn car_part(d: &[u8], page: &[u8]) -> Option<Vec<CarQuad>> {
    let w = |o: usize| Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?) as usize);
    let h = |o: usize| Some(i16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?) as f64);
    let (table, start, points, sides, count) = (w(6)?, w(8)?, w(0xa)?, w(0xe)?, w(0x10)?);
    let point = |i: usize| -> Option<[f64; 3]> {
        if i >= count {
            return None;
        }
        let at = points + 12 * i;
        let f = |k: usize| Some(i32::from_le_bytes(d.get(at + 4 * k..at + 4 * k + 4)?.try_into().ok()?) as f64 / 65536.0);
        Some([f(0)?, f(1)?, f(2)?])
    };
    (0..sides)
        .map(|i| {
            let q = start + w(table + 2 * i)?;
            let (n, picture) = (w(q)?, w(q + 2)?);
            if !(3..=16).contains(&n) {
                return None;
            }
            let corners = (0..n).map(|k| point(w(q + 18 + 2 * k)?)).collect::<Option<Vec<_>>>()?;
            let rect = d.get(q + 18 + 2 * n..q + 22 + 2 * n)?;
            let paint = match picture & 0xf00 {
                0x200 => Paint::Shadow,
                0x300 => Paint::Flat(*page.get((picture & 3) << 16 | (rect[1] as usize) << 8 | (rect[0].wrapping_add(1)) as usize)?),
                _ => Paint::Page((picture & 3) as u8, [rect[0], rect[1]]),
            };
            let uv = if let Paint::Page(..) = paint {
                let axes = [point(w(q + 6)?)?, point(w(q + 8)?)?, point(w(q + 0xa)?)?];
                corners.iter().map(|p| on_axes(p, &axes)).collect()
            } else {
                Vec::new()
            };
            Some(CarQuad { corners, normal: [h(q + 0xc)?, h(q + 0xe)?, h(q + 0x10)?], uv, paint })
        })
        .collect()
}

/// The model of a type of car (its pages' materials still to come), and its pages.
fn read_car(m: &Machine, kind: u32) -> Option<(CarModel, &'static [u8])> {
    let g = |a: u32| rd(m.img.link(a));
    let at = g(CAR_PAGES + 4 * kind);
    if !mem::readable(at, 3 << 16) {
        return None;
    }
    let pages = unsafe { mem::slice(at, 3 << 16) };
    let mut c = CarModel { wheel: if kind == 3 { [0, 1] } else { [1, 0] }, ..Default::default() };
    for (k, part) in c.parts.iter_mut().enumerate() {
        let model = g(TYPE_MODELS + 4 * (8 * kind + k as u32));
        let len = (0..16).map(|k| 0x10000 >> k).find(|&n| mem::readable(model, n))?;
        *part = car_part(unsafe { mem::slice(model, len) }, pages)?;
    }
    if c.parts[1].is_empty() || c.parts[2..].iter().any(|p| p.len() < 2) {
        return None;
    }
    for (list, at) in c.lights.iter_mut().zip(CAR_LIGHTS) {
        let mut at = g(at + 4 * kind);
        while list.len() < 64 && mem::readable(at, 12) && rd(at) != 0 {
            list.push((rd(at) as usize, [rd8(at + 4) as u8, rd8(at + 8) as u8]));
            at += 12;
        }
    }
    c.panels = CAR_PANELS.map(|a| g(a + 4 * kind) as usize);
    Some((c, pages))
}

/// A car as the game is about to draw it.
#[derive(Clone, Copy, Debug)]
struct Car {
    /// Its place among the eight.
    slot: u32,
    /// The player's, at night: a level of its own.
    own: bool,
    /// It has its section's shade (trees), not one by distance.
    section_shade: bool,
    kind: u32,
    section: i32,
    /// Per part: model to world, rows of three with the place about the eye last (row vectors).
    parts: [[[f64; 3]; 4]; 6],
    /// The darkness table's row for its pictures, and for its flat sides and shadow.
    levels: [u8; 2],
    /// Which of `CarModel::lights` are on.
    lights: [bool; 3],
    shadow: u8,
}

/// The car `412b3` has just worked out the matrices of.
fn read_car_state(m: &Machine) -> Option<Car> {
    let g = |a: u32| rd(m.img.link(a));
    let slot = g(CAR_SLOT);
    let mut parts = [[[0.0; 3]; 4]; 6];
    for (k, part) in parts.iter_mut().enumerate() {
        let id = g(CAR_MATRICES + 4 * (slot + 8 + k as u32));
        if id == 0 || id > 6 {
            return None;
        }
        let (turn, place) = (g(MODEL_TURNS + 4 * id), g(MODEL_PLACES + 4 * id));
        if !mem::readable(turn, 64) || !mem::readable(place, 64) {
            return None;
        }
        *part = std::array::from_fn(|i| std::array::from_fn(|j| fx(rd(turn + 16 * i as u32 + 4 * j as u32)) + if i == 3 { fx(rd(place + 48 + 4 * j as u32)) } else { 0.0 }));
    }
    let shaded = g(SHADED) != 0;
    let level = if shaded { rd8(m.img.link(CAR_LEVEL)).min(16) as u8 } else { 0 };
    let section = g(SECTION_SHADE).min(16) as u8;
    let fog = g(WEATHER) == 6;
    let tail = g(CAR_TAIL);
    Some(Car {
        slot: slot / 8,
        own: slot / 8 == g(PLAYER) && !fog,
        section_shade: section != 0,
        kind: g(CAR_KIND),
        section: g(CAR_SECTIONS + 4 * (slot / 8)) as i32,
        parts,
        levels: [if section != 0 { section } else { level }, if fog && level <= 2 { 0 } else { level }],
        lights: [tail == 1, tail == 2, g(CAR_HEAD) == 1],
        shadow: if fog && level > 2 { 6 } else { 4 },
    })
}

// ---------------------------------------------------------------------------------------------------------------
// The scene: textures and materials

/// A sprite's place in the atlas: its uv rectangle, its width over its height.
#[derive(Clone, Copy, Debug)]
struct Placed {
    uv: [f32; 4],
    aspect: f64,
}

struct Built {
    sections: Vec<Section>,
    scene: SceneData,
    /// Material per texture.
    mats: Vec<Option<u32>>,
    backdrop: Option<u32>,
    sprites: Vec<Option<Placed>>,
    sprite_mat: u32,
    /// The smoke's pictures: sprite id, material, aspect.
    puffs: Vec<(u32, u32, f64)>,
    /// First textures of the shade tables (four each), one table per texture size.
    tables: Vec<u32>,
    /// The cars' types, their shade table (`Combine::Lookup`: a row is a level) and the material of a flat colour.
    cars: Vec<(u32, CarModel)>,
    car_table: u32,
    flat: u32,
    /// The windscreen's drops: the material, its texture.
    drops: (u32, u32),
    pal: [[u8; 3]; 256],
    keyed: Keyed,
}

/// The copies the game draws the world with under the native view, `KEY` for every texel that is not a hole.
#[derive(Default)]
struct Keyed {
    /// (the table entry's address, the original picture, the copy)
    pictures: Vec<(u32, u32, Vec<u8>)>,
    /// The palette's nearest other colour to the key's.
    instead: u8,
}

fn palette(m: &Machine) -> [[u8; 3]; 256] {
    let at = m.img.link(PALETTE);
    std::array::from_fn(|i| [2, 1, 0].map(|k| rd8(at + 4 * i as u32 + k) as u8))
}

/// As the display shows it: the DAC has 6 bits.
fn shown(c: [u8; 3]) -> u32 {
    let e = |v: u8| ((v & 0xfc) | (v >> 6)) as u32;
    e(c[0]) << 16 | e(c[1]) << 8 | e(c[2])
}

fn rgba(c: [u8; 3]) -> [u8; 4] {
    let [_, r, g, b] = shown(c).to_be_bytes();
    [r, g, b, 255]
}

fn nearest(pal: &[[u8; 3]; 256], to: u8) -> u8 {
    let d = |i: usize| (0..3).map(|k| (pal[i][k] as i32 - pal[to as usize][k] as i32).pow(2)).sum::<i32>();
    (1..=255usize).filter(|&i| i != to as usize).min_by_key(|&i| d(i)).unwrap_or(1) as u8
}

/// A sprite's rows (a u16 offset each from +4; a row: empty pixels at its right, pixel count, the pixels), as indices
/// (0 = a hole), and the bytes the picture takes.
fn sprite_picture(b: &[u8], w: usize, h: usize) -> Option<(Vec<u8>, usize)> {
    let mut px = vec![0u8; w * h];
    let mut end = 4 + 2 * h;
    for y in 0..h {
        let o = u16::from_le_bytes([*b.get(4 + 2 * y)?, *b.get(5 + 2 * y)?]) as usize;
        let (gap, n) = (*b.get(o)? as usize, *b.get(o + 1)? as usize);
        let row = b.get(o + 2..o + 2 + n)?;
        end = end.max(o + 2 + n);
        let left = w.checked_sub(gap + n)?;
        px[y * w + left..y * w + left + n].copy_from_slice(row);
    }
    Some((px, end))
}

/// The same picture with every pixel that is not 0 the key.
fn keyed_sprite(b: &[u8], h: usize, end: usize) -> Vec<u8> {
    let mut out = b[..end].to_vec();
    for y in 0..h {
        let o = u16::from_le_bytes([b[4 + 2 * y], b[5 + 2 * y]]) as usize;
        for v in &mut out[o + 2..o + 2 + b[o + 1] as usize] {
            *v = if *v != 0 { KEY } else { 0 };
        }
    }
    out
}

fn index_texture(w: u32, h: u32, pixels: Vec<u8>) -> TextureData {
    TextureData { width: w, height: h, format: TexFormat::Intensity8, pixels, mipmaps: Mipmaps::None, key: None }
}

/// A shade table for textures of `w` x `h` (`Combine::Ramp`): the first of its four. (No shading until `table_updates`.)
fn add_table(scene: &mut SceneData, w: u32, h: u32, pal: &[[u8; 3]; 256]) -> u32 {
    let first = scene.textures.len() as u32;
    for k in 0..4usize {
        let mut px = vec![0u8; (4 * w * h) as usize];
        for x in 0..64 {
            px[4 * x..4 * x + 4].copy_from_slice(&rgba(pal[64 * k + x]));
            // the colours themselves (`DistanceShade`); the first few are never shaded (`422c9`: the cars' lights)
            let at = 4 * ((DistanceShade::PLAIN_ROW * w) as usize + x);
            let [r, g, b, _] = rgba(pal[64 * k + x]);
            px[at..at + 4].copy_from_slice(&[r, g, b, if 64 * k + x < 5 { 0 } else { 255 }]);
        }
        scene.textures.push(TextureData { width: w, height: h, format: TexFormat::Rgba8, pixels: px, mipmaps: Mipmaps::None, key: None });
    }
    first
}

fn build(m: &Machine) -> Result<Built, String> {
    let sections = read_stage(m)?;
    let l = |a: u32| m.img.link(a);
    let pal = palette(m);
    let mut scene = SceneData::default();
    let mut keyed = Keyed { pictures: Vec::new(), instead: nearest(&pal, KEY) };
    let mut tables: Vec<((u32, u32), u32)> = Vec::new();
    let mut table_for = |scene: &mut SceneData, w: u32, h: u32| match tables.iter().find(|t| t.0 == (w, h)) {
        Some(t) => t.1,
        None => {
            let t = add_table(scene, w, h, &pal);
            tables.push(((w, h), t));
            t
        }
    };

    let mut used = [false; 256];
    let mut used_sprites = [false; 256];
    for s in &sections {
        s.quads.iter().for_each(|q| used[q.texture as usize] = true);
        s.sprites.iter().for_each(|p| used_sprites[p.id as usize] = true);
    }
    let mut mats = vec![None; 256];
    for t in 1..256u32 {
        let entry = l(TEXTURES) + 16 * t;
        let (at, h) = (rd(entry), rd(entry + 8));
        if at == 0 || !matches!(h, 64 | 128 | 256) || !mem::readable(at, 64 * h) {
            continue;
        }
        let holes = rd8(entry + 12) != 0;
        let src = unsafe { mem::slice(at, 64 * h) };
        keyed.pictures.push((entry, at, src.iter().map(|&v| if holes && v == 0 { 0 } else { KEY }).collect()));
        if !used[t as usize] {
            continue;
        }
        // (repeated in the texture itself: the shade-table texels are read without wrapping)
        let (ru, rv) = (1 << rd8(entry + 13).min(3), 1 << rd8(entry + 14).min(3));
        let (w, hh) = (64 * ru, h * rv);
        let mut px = Vec::with_capacity((w * hh) as usize);
        for y in 0..hh {
            let o = (64 * (y % h)) as usize;
            for _ in 0..ru {
                px.extend_from_slice(&src[o..o + 64]);
            }
        }
        let table = table_for(&mut scene, w, hh);
        scene.textures.push(index_texture(w, hh, px));
        let texture = scene.textures.len() as u32 - 1;
        let base = if holes { Material::chroma_key(texture, 0) } else { Material::opaque(texture) };
        mats[t as usize] = Some(scene.materials.len() as u32);
        scene.materials.push(Material { wrap: [Wrap::Clamp; 2], combine: Combine::Ramp { table }, bilinear: true, ..base });
    }

    // the sprites, tallest first in rows of an atlas (a texel apart); the smoke's are the game's own to draw
    let smoke: Vec<u32> = (0..16).map(|k| rd(l(SMOKE_KINDS) + 8 * k + 4)).chain([0x7f, 0x80]).collect();
    let mut pics = Vec::new();
    for id in 1..256u32 {
        let entry = l(SPRITES) + 4 * id;
        let at = rd(entry);
        let (w, h) = (rd16(l(SPRITE_SIZES) + 4 * id), rd16(l(SPRITE_SIZES) + 4 * id + 2));
        if at == 0 || w < 2 || h < 2 || w > 512 || h > 512 || smoke.contains(&id) || !mem::readable(at, 4 + 2 * h) {
            continue;
        }
        // (its size is known from its rows: as far as memory goes)
        let most = (4 + 2 * h + h * (w + 2)).min(0x10000);
        let len = (0..=most / 64).rev().map(|k| most - 64 * k.min(most / 64)).filter(|&n| mem::readable(at, n)).max().unwrap_or(0);
        let b = unsafe { mem::slice(at, len) };
        let Some((px, end)) = sprite_picture(b, w as usize, h as usize) else {
            crate::warn!("rac native: sprite {id} ({w} x {h}) not understood");
            continue;
        };
        keyed.pictures.push((entry, at, keyed_sprite(b, h as usize, end)));
        if used_sprites[id as usize] {
            pics.push((id, w, h, px));
        }
    }
    pics.sort_by_key(|p| std::cmp::Reverse(p.2));
    let (mut x, mut y, mut row) = (0, 0, 0);
    let mut places = Vec::new();
    for &(_, w, h, _) in &pics {
        if x + w + 1 > ATLAS_W {
            (x, y, row) = (0, y + row, 0);
        }
        places.push((x, y));
        x += w + 1;
        row = row.max(h + 1);
    }
    let atlas_h = (y + row).max(64).next_power_of_two();
    let mut atlas = vec![0u8; (ATLAS_W * atlas_h) as usize];
    let mut sprites = vec![None; 256];
    for ((id, w, h, px), &(x, y)) in pics.iter().zip(&places) {
        for r in 0..*h {
            let o = ((y + r) * ATLAS_W + x) as usize;
            atlas[o..o + *w as usize].copy_from_slice(&px[(r * w) as usize..((r + 1) * w) as usize]);
        }
        let (aw, ah) = (ATLAS_W as f32, atlas_h as f32);
        sprites[*id as usize] = Some(Placed { uv: [x as f32 / aw, y as f32 / ah, (x + w) as f32 / aw, (y + h) as f32 / ah], aspect: *w as f64 / *h as f64 });
    }
    let table = table_for(&mut scene, ATLAS_W, atlas_h);
    scene.textures.push(index_texture(ATLAS_W, atlas_h, atlas));
    let sprite_mat = scene.materials.len() as u32;
    scene.materials.push(Material { wrap: [Wrap::Clamp; 2], combine: Combine::Ramp { table }, bilinear: true, ..Material::chroma_key(scene.textures.len() as u32 - 1, 0) });

    let at = rd(l(BACKDROP));
    let backdrop = mem::readable(at, 1024 * BACKDROP_ROWS).then(|| {
        let px = unsafe { mem::slice(at, 1024 * BACKDROP_ROWS) }.to_vec();
        scene.textures.push(TextureData {
            width: 1024,
            height: BACKDROP_ROWS,
            format: TexFormat::Indexed8 { palette: Box::new(std::array::from_fn(|i| shown(pal[i]))) },
            pixels: px,
            mipmaps: Mipmaps::None,
            key: None,
        });
        scene.materials.push(Material { wrap: [Wrap::Repeat, Wrap::Clamp], bilinear: true, ..Material::opaque(scene.textures.len() as u32 - 1) });
        scene.materials.len() as u32 - 1
    });
    // the smoke: a pixel's low four bits are its strength in sixteenths
    let mut puffs = Vec::new();
    for id in [0x7fu32, 0x80] {
        let at = rd(l(SPRITES) + 4 * id);
        let (w, h) = (rd16(l(SPRITE_SIZES) + 4 * id), rd16(l(SPRITE_SIZES) + 4 * id + 2));
        let most = (4 + 2 * h + h * (w + 2)).min(0x10000);
        if at == 0 || w < 2 || h < 2 || !mem::readable(at, most) {
            continue;
        }
        let Some((px, _)) = sprite_picture(unsafe { mem::slice(at, most) }, w as usize, h as usize) else { continue };
        scene.textures.push(TextureData {
            width: w,
            height: h,
            format: TexFormat::Rgba8,
            pixels: px.iter().flat_map(|&v| [255, 255, 255, (v & 15) * 16]).collect(),
            mipmaps: Mipmaps::None,
            key: None,
        });
        puffs.push((id, scene.materials.len() as u32, w as f64 / h as f64));
        scene.materials.push(Material { wrap: [Wrap::Clamp; 2], bilinear: true, ..Material::blended(Some(scene.textures.len() as u32 - 1), Blend::ALPHA) });
    }
    let tables = tables.iter().map(|t| t.1).collect();

    // the cars: 256 x 256 pages, and a texture whose column is the colour for the flat sides
    let car_table = add_table(&mut scene, 256, 256, &pal);
    let combine = Combine::Lookup { table: car_table };
    let mut page = |px: Vec<u8>, bilinear: bool| {
        scene.textures.push(index_texture(256, 256, px));
        let m = Material { wrap: [Wrap::Clamp; 2], combine, bilinear, ..Material::opaque(scene.textures.len() as u32 - 1) };
        // (the second one: the same, painted in the blended surfaces' order, `puffs_and_cars`)
        let again = Material { transparency: Material::blended(None, Blend::ALPHA).transparency, ..m.clone() };
        scene.materials.extend([m, again]);
        scene.materials.len() as u32 - 2
    };
    let flat = page((0..=0xffffu32).map(|i| i as u8).collect(), false);
    let mut cars: Vec<(u32, CarModel)> = Vec::new();
    // every type, not only those of the cars that are here now: against others the game takes a rival left far behind or
    // ahead out of the race and brings in another, of any type (`2af36`, `2b039`)
    for kind in 0..TYPES {
        let (mut c, px) = read_car(m, kind).ok_or(format!("car type {kind} not understood"))?;
        c.pages = std::array::from_fn(|k| page(px[k << 16..(k + 1) << 16].to_vec(), true));
        cars.push((kind, c));
    }
    // (last: over everything else)
    scene.textures.push(TextureData { width: 640, height: 480, format: TexFormat::Rgba8, pixels: vec![0; 4 * 640 * 480], mipmaps: Mipmaps::None, key: None });
    let texture = scene.textures.len() as u32 - 1;
    let drops = (scene.materials.len() as u32, texture);
    scene.materials.push(Material { wrap: [Wrap::Clamp; 2], ..Material::blended(Some(texture), Blend::ALPHA) });
    Ok(Built { sections, scene, mats, backdrop, sprites, sprite_mat, puffs, tables, cars, car_table, flat, drops, pal, keyed })
}

// ---------------------------------------------------------------------------------------------------------------
// A frame

/// The night's and fog's shading by distance (`3439b`).
#[derive(Clone, Copy, Debug)]
struct Shade {
    limit: f64,
    /// The night's cone: 0 = by depth only (fog), 1 = depth and the way aside in the view, 2 = of the car's lights
    /// (their place in the view, the sine and cosine they are turned by).
    cone: u8,
    lights: [f64; 4],
}

impl Shade {
    fn read(m: &Machine) -> Option<Shade> {
        let g = |a: u32| rd(m.img.link(a));
        if g(SHADED) == 0 {
            return None;
        }
        let kind = g(CAMERA_KIND);
        let cone = if g(WEATHER) == 6 || kind == 0xf { 0 } else if kind < 2 { 1 } else { 2 };
        let turn = ((g(0xff580) << 16).wrapping_sub(g(0xff570)) >> 16).wrapping_sub(g(0x123474)) & 0xffff;
        let table = |t: u32| (g(t + 4 * (turn >> 4)) as i32 >> 16) as f64 / 16384.0;
        Some(Shade { limit: fx(g(SHADE_LIMIT)), cone, lights: [fx(g(0x100958)), fx(g(0x10095c)), table(0xa8be8), table(0xa9be8)] })
    }

    /// (`3439b`: 1000000h less the depth, which is negative ahead, less the way aside.)
    /// The vertex colour's red (0..255 for the shading's range, `Combine::Ramp`) for a point of the view (z forward).
    fn red(&self, x: f64, z: f64) -> u8 {
        (self.steps(x, z) / self.limit * 255.0).round() as u8
    }

    /// Its place in `SHADE_OF`.
    fn steps(&self, x: f64, z: f64) -> f64 {
        let (side, ahead) = match self.cone {
            0 => (0.0, z),
            1 => (x.abs(), z),
            _ => {
                let [lx, lz, s, c] = self.lights;
                let (x, z) = (x - lx, -z - lz);
                ((x * c + z * s).abs(), -(z * c - x * s))
            }
        };
        // (below 256: beside the beam; above: along it)
        (256.0 + ahead - side).clamp(0.0, self.limit)
    }
}

/// F12 > Graphics > "Night lighting": in full colour, without steps (else the game's 17 levels in 256 colours).
/// 0: the game's; 1: smooth; 2: smooth, and at night the headlights as two beams (`beams`).
static LIGHTING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);

pub fn set_lighting(kind: u8) {
    LIGHTING.store(kind, std::sync::atomic::Ordering::Relaxed);
}

/// From the lamps to the front wheels' middle: ahead, up; and each lamp from the middle (units, about 0.53 m).
const LAMPS: [f64; 3] = [1.4, 0.5, 1.2];

/// From the rear wheels' middle to the rear lights: back, up. And which way the models' z is.
const TAILS: [f64; 2] = [1.5, 0.7];
const MODEL_BACK: f64 = 1.0;

/// The player's headlights as two beams in the view of `fs`. The game knows four strengths (car record +1Ch), at their
/// brightest 1.5, 1.1, 0.75 and 0.5: both lamps, one of them half gone, one lamp, none (a faint light is left).
fn beams(fs: &FrameState) -> Option<Beams> {
    let s = fs.shade.filter(|s| s.cone > 0 && !fs.fog)?;
    let (lamps, glow) = match fs.lamps {
        0 => ([0.0, 0.0], 0.4),
        1 => ([0.0, 1.0], 0.0),
        2 => ([0.5, 1.0], 0.0),
        _ => ([1.0, 1.0], 0.0),
    };
    let to_view = |d: &[f64; 3]| -> [f64; 3] { std::array::from_fn(|k| dot(&fs.rot[k], d)) };
    let unit = |v: [f64; 3]| -> [f64; 3] { let l = dot(&v, &v).sqrt().max(1e-9); v.map(|c| c / l) };
    // where the game has them ahead (`Shade::steps`), in the view's plane
    let level = if s.cone == 1 { [0.0, 0.0, 1.0] } else { [s.lights[2], 0.0, s.lights[3]] };
    let (at, ahead, aside, up) = match fs.cars.iter().find(|c| c.own) {
        // on the car as it stands and leans: the front wheels, the body's directions
        Some(c) => {
            let rows = [0, 1, 2].map(|i| unit(to_view(&c.parts[0][i])));
            let ahead = if dot(&rows[2], &level) >= 0.0 { rows[2] } else { rows[2].map(|v| -v) };
            // (the view's y is down)
            let up = if rows[1][1] <= 0.0 { rows[1] } else { rows[1].map(|v| -v) };
            let aside = [ahead[1] * up[2] - ahead[2] * up[1], ahead[2] * up[0] - ahead[0] * up[2], ahead[0] * up[1] - ahead[1] * up[0]];
            let mut wheels = [2, 3, 4, 5].map(|k| to_view(&c.parts[k][3]));
            wheels.sort_by(|a, b| dot(b, &ahead).total_cmp(&dot(a, &ahead)));
            let at = std::array::from_fn(|k| (wheels[0][k] + wheels[1][k]) / 2.0 + ahead[k] * LAMPS[0] + up[k] * LAMPS[1]);
            (at, ahead, aside, up)
        }
        // from inside the car: the view's own directions, under and before the eye
        None if s.cone == 1 => ([0.0, 0.8, 1.5], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        // out of sight: the game's place and direction, no height
        None => ([s.lights[0], 0.0, -s.lights[1]], level, [level[2], 0.0, -level[0]], [0.0; 3]),
    };
    let f = |v: [f64; 3]| v.map(|c| c as f32);
    let (mut tails, mut back) = ([[0.0; 4]; 8], [[0.0; 3]; 8]);
    for ((c, t), b) in fs.cars.iter().filter(|c| c.lights[0] || c.lights[1]).zip(&mut tails).zip(&mut back) {
        let z = unit(to_view(&c.parts[0][2])).map(|v| v * MODEL_BACK);
        let mut wheels = [2, 3, 4, 5].map(|k| to_view(&c.parts[k][3]));
        wheels.sort_by(|a, b| dot(b, &z).total_cmp(&dot(a, &z)));
        let up = if c.parts[0][1][1] <= 0.0 { unit(to_view(&c.parts[0][1])) } else { unit(to_view(&c.parts[0][1])).map(|v| -v) };
        let at = f(std::array::from_fn(|k| (wheels[0][k] + wheels[1][k]) / 2.0 + z[k] * TAILS[0] + up[k] * TAILS[1]));
        *t = [at[0], at[1], at[2], if c.lights[0] { 1.8 } else { 0.7 }];
        *b = f(z);
    }
    Some(Beams { at: f(at), ahead: f(ahead), aside: f(aside), up: f(up), apart: LAMPS[2] as f32, lamps, glow, tails, back })
}

/// The game's levels by distance (`SHADE_OF`, whole numbers) as a line without steps through the middle of each, a
/// little rounded: 512 places over the limit (`DistanceShade::curve`).
fn curve(levels: &[u8]) -> Vec<f32> {
    let mut runs: Vec<(usize, usize, f32)> = Vec::new();
    for (i, &l) in levels.iter().enumerate() {
        match runs.last_mut() {
            Some(r) if r.2 == l.min(16) as f32 => r.1 = i + 1,
            _ => runs.push((i, i + 1, l.min(16) as f32)),
        }
    }
    // (the last level where it starts: full darkness is where the game has it)
    let last = runs.len() - 1;
    let knots: Vec<(f32, f32)> = runs.iter().enumerate().map(|(k, r)| (if k == last && k > 0 { r.0 as f32 } else { (r.0 + r.1 - 1) as f32 / 2.0 }, r.2)).collect();
    let line: Vec<f32> = (0..levels.len())
        .map(|i| {
            let x = i as f32;
            let k = knots.partition_point(|p| p.0 <= x);
            match (k.checked_sub(1).map(|k| knots[k]), knots.get(k)) {
                (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0),
                (Some(a), None) => a.1,
                (None, b) => b.map_or(0.0, |b| b.1),
            }
        })
        .collect();
    let round: Vec<f32> = runs
        .iter()
        .flat_map(|r| std::iter::repeat_n(((r.1 - r.0) / 2).clamp(1, 12), r.1 - r.0))
        .enumerate()
        .map(|(i, n)| {
            let n = n.min(i).min(line.len() - 1 - i);
            line[i - n..=i + n].iter().sum::<f32>() / (2 * n + 1) as f32
        })
        .collect();
    (0..512)
        .map(|k| {
            let x = k as f32 / 511.0 * (round.len() - 1) as f32;
            let i = (x as usize).min(round.len().saturating_sub(2));
            let b = round.get(i + 1).copied().unwrap_or(round[i]);
            round[i] + (b - round[i]) * (x - i as f32)
        })
        .collect()
}

/// The game's fog levels by distance at its thinnest; `370ec` takes every so manieth for a thicker one.
const FOG_LEVELS: u32 = 0xf8a04;

/// `SR_RAC_FOG=0..255` (diagnostics): how thick the fog in full colour is all along the stage (the game's changes).
fn fog_density() -> Option<u32> {
    static ENV: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *ENV.get_or_init(|| std::env::var("SR_RAC_FOG").ok()?.parse().ok().filter(|&d| d <= 255))
}

/// `SHADE_OF` as `370ec` makes it, for a density.
fn thick_fog(thinnest: &[u8], density: u32) -> Vec<u8> {
    let step = (256 + 4 * density) as usize;
    std::iter::repeat_n(0, 256).chain((0..768).map(|i| thinnest.get(i * step >> 8).copied().unwrap_or(16).min(16))).collect()
}

/// Where the fog in full colour is complete, in reaches of the game's fog (`fog_reach`).
const FOG_END: f32 = 3.5;

/// How far the game's fog reaches (units): the first place of `SHADE_OF` that is all fog. None: there is none. (The table
/// is filled past `SHADE_LIMIT`, which is 4 units short of that place.)
fn fog_reach(levels: &[u8]) -> Option<f32> {
    levels.iter().skip(256).position(|&l| l >= 16).filter(|&r| r > 0).map(|r| r as f32)
}

/// The fog in full colour, and its limit (as `Shade::limit`). The game's (`370ec`) is slow at first and has the last third
/// of its levels in the last fifth of its reach: a wall. This one is as real fog: every unit of the way takes the same
/// part of what is left to be seen. Half fogged where the game's is (as thick on the whole), and complete, without an
/// edge, at `FOG_END`.
fn fog_curve(reach: f32) -> (f32, Vec<f32>) {
    // (half fogged: level 48 / 7 (`full_shade`), at 0.59 of the reach in the game's table: what makes it so with FOG_END)
    const THICK: f32 = 0.894;
    let limit = 256.0 + FOG_END * reach;
    let rest = (-THICK * FOG_END).exp();
    let level = |d: f32| 16.0 * (1.0 - ((-THICK * d.max(0.0) / reach).exp() - rest) / (1.0 - rest));
    (limit, (0..512).map(|k| level(k as f32 / 511.0 * limit - 256.0).clamp(0.0, 16.0)).collect())
}

/// Sections to draw each way in that fog: as far as it lets see (the game's 40 end before it does where it is thin: hills
/// would come up out of nothing).
fn fog_range(reach: f32) -> i32 {
    const SECTION: f32 = 16.0;
    ((FOG_END * reach / SECTION).ceil() as i32).min(120)
}

/// The frame's shading in full colour. The game mixes its tables' colours so (`422b6`, `4272d`), then takes the nearest
/// of its 256: night (`42240`): 1 1/2 times as bright at level 0, black at 16; fog (`42190`): an eighth of the fog's grey
/// at level 0, all of it at 16. The fog's grey here is the sky's (`FrameState::clear`; the game's tables have A8A8A8h,
/// darker: the farthest hills stood out against the sky).
fn full_shade(fs: &FrameState) -> DistanceShade {
    let (gain, far) = if fs.fog { ([224.0 / 256.0, 14.0 / 256.0], [16, 8, 0].map(|b| (fs.clear >> b & 255) as f32 / 255.0)) } else { ([1.5, 24.0 / 256.0], [0.0; 3]) };
    let base = DistanceShade { cone: 3, lights: [0.0, 0.0, 0.0, 1.0], scale: SCALE as f32, round: 0.0, limit: 1.0, curve: vec![0.0; 512], gain, far, beams: None };
    match (&fs.shade, &fs.curve) {
        (Some(s), Some(c)) => DistanceShade {
            cone: s.cone as u32,
            lights: s.lights.map(|v| v as f32),
            round: if s.cone == 0 { 0.0 } else { BEAM_ROUND },
            limit: c.0,
            curve: c.1.clone(),
            ..base
        },
        _ => base,
    }
}

/// How round the middle of the headlights' cone is in full colour (units; the game's has a crease there).
const BEAM_ROUND: f32 = 4.0;

/// The game's shading as the table textures take it: 17 rows of 256 colours (its darkness levels), then the ramp's
/// 512 levels.
fn shade_rows(m: &Machine, shade: Option<&Shade>) -> Vec<u8> {
    let Some(s) = shade else {
        let mut v: Vec<u8> = (0..17 * 256).map(|i| i as u8).collect();
        v.resize(17 * 256 + 512, 0);
        return v;
    };
    let (of, table) = (m.img.link(SHADE_OF), m.img.link(SHADES));
    let mut v = unsafe { mem::slice(table, SHADES_LEN) }.to_vec();
    v.extend((0..512u32).map(|i| rd8(of + (i as f64 / 511.0 * s.limit) as u32).min(16) as u8));
    v
}

/// The cars' (`Combine::Lookup`): the levels' rows as the game has them, the first the colours themselves.
fn car_rows(m: &Machine) -> Vec<u8> {
    let mut v = unsafe { mem::slice(m.img.link(SHADES), SHADES_LEN) }.to_vec();
    v[..256].iter_mut().enumerate().for_each(|(i, c)| *c = i as u8);
    v
}

#[derive(Clone, Debug)]
struct FrameState {
    /// The kind of camera (`CAMERA_KIND`; `WHITE_KIND`: nothing but white).
    kind: u32,
    pos: [f64; 3],
    /// World to view (x right, y down, z forward), rows.
    rot: [[f64; 3]; 3],
    focal: f64,
    centre: [f64; 2],
    /// The view's rectangle in the picture.
    rect: [f32; 4],
    section: i32,
    range: i32,
    shade: Option<Shade>,
    /// The player's headlights, 0 (both broken) to 3.
    lamps: u8,
    /// Its limit and levels without steps (`curve`, `fog_curve`); it is the fog's.
    curve: Option<std::sync::Arc<(f32, Vec<f32>)>>,
    fog: bool,
    /// The backdrop: its column at the view's middle, the horizon's row in the picture, its scale. None: `clear` only.
    backdrop: Option<(f64, f64, f64)>,
    clear: u32,
    puffs: Vec<Puff>,
    cars: Vec<Car>,
    fall: Vec<Flake>,
    /// Drops on the windscreen: its top row and how many.
    drops: Option<[u32; 2]>,
}

/// A drop of rain or a flake of snow: its place in the view (x right, y down, z forward), its colour and darkness; its
/// size is by the depth of the row it is of.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Flake {
    /// Section, row and column: the same particle in the next step.
    id: u32,
    at: [f64; 3],
    row: f64,
    snow: bool,
    colour: u8,
    level: u8,
}

/// The game's tables of the rain and snow.
struct Fall {
    snow: bool,
    density: u32,
    clock: u32,
    heights: Vec<u32>,
    chances: Vec<u32>,
    drift: [Vec<i32>; 2],
    lean: Option<Vec<i32>>,
}

impl Fall {
    fn read(m: &Machine) -> Fall {
        let g = |a: u32| rd(m.img.link(a));
        let list = |a: u32, n: u32| (0..n).map(|i| g(a + 4 * i)).collect::<Vec<_>>();
        let signed = |a: u32, n: u32| (0..n).map(|i| g(a + 4 * i) as i32).collect::<Vec<_>>();
        Fall {
            snow: g(FALL_KIND) == 2,
            density: g(FALL_DENSITY),
            clock: g(FALL_CLOCK),
            heights: list(FALL_HEIGHTS, 256),
            chances: list(FALL_CHANCES, 256),
            drift: FALL_DRIFT.map(|a| signed(a, 256)),
            lean: (g(ROLL) != 0).then(|| signed(ROLL_LEAN, 1024)),
        }
    }

    /// `41568`: over a section with these corners in the view (z forward): four rows of 64 places between its first two
    /// corners and its last two, each with a particle if its chance is within the density, falling and drifting.
    fn section(&self, number: u32, corners: &[[f64; 3]; 4], mut put: impl FnMut(u32, [f64; 3], f64)) {
        if self.density == 0 || corners.iter().all(|c| c[2] <= NEAR) {
            return;
        }
        let mut k = (self.chances[(number & 255) as usize] & 255) as usize;
        let between = |a: &[f64; 3], b: &[f64; 3], t: f64| std::array::from_fn::<f64, 3, _>(|i| a[i] + (b[i] - a[i]) * t);
        for row in 0..4 {
            let t = row as f64 / 4.0;
            let ends = [between(&corners[0], &corners[3], t), between(&corners[1], &corners[2], t)];
            for column in 0..64 {
                let i = k;
                k = (k + 1) & 255;
                if self.chances[i] & 0xffff >= self.density {
                    continue;
                }
                let p = between(&ends[0], &ends[1], column as f64 / 64.0);
                let height = self.heights[i].wrapping_sub(self.clock << if self.snow { 12 } else { 15 }) & 0x1fffff;
                let lean = self.lean.as_ref().map_or(0.0, |l| l[(height >> 11) as usize] as f64 / 32.0);
                let drift = self.drift.each_ref().map(|d| d[(height >> 13) as usize] as f64 / 65536.0);
                // (its z is backward)
                let at = [p[0] - lean + drift[0], p[1] - height as f64 / 65536.0, p[2] - drift[1]];
                if at[2] > NEAR {
                    put(number << 8 | row << 6 | column, at, p[2]);
                }
            }
        }
    }
}

/// The rain or snow of these sections, in the view of `fs`.
fn read_fall(m: &Machine, fs: &FrameState, sections: &[u32]) -> Vec<Flake> {
    let mut out = Vec::new();
    if sections.is_empty() {
        return out;
    }
    let g = |a: u32| rd(m.img.link(a));
    let f = Fall::read(m);
    let colour = if f.snow { 0x3b } else { 0x3c };
    for &s in sections {
        let record = g(SECTION_RECORDS + 4 * (s & 127));
        if !mem::readable(record, 12) {
            continue;
        }
        let corner = |k: u32| {
            let p = g(POINTS + 4 * (rd16(record + 4 + 2 * k).wrapping_add(g(POINT_BASE)) & 0x3fff));
            mem::readable(p, 12).then(|| {
                let d: [f64; 3] = std::array::from_fn(|i| fx(rd(p + 4 * i as u32)) - fs.pos[i]);
                fs.rot.map(|r| dot(&r, &d))
            })
        };
        let (Some(a), Some(b), Some(c), Some(d)) = (corner(0), corner(1), corner(2), corner(3)) else { continue };
        f.section(s, &[a, b, c, d], |id, at, row| {
            let level = fs.shade.map_or(0, |s| rd8(m.img.link(SHADE_OF) + s.steps(at[0], at[2]) as u32).min(16) as u8);
            out.push(Flake { id, at, row, snow: f.snow, colour, level });
        });
    }
    out.sort_unstable_by_key(|f| f.id);
    out
}

/// The windscreen's drops as the display takes them: 640 pixels a row.
fn read_drops(m: &Machine, pal: &[[u8; 3]; 256], [top, rows]: [u32; 2]) -> Option<Vec<u8>> {
    let at = rd(m.img.link(DROPS)).checked_add(640 * top.checked_sub(DROPS_TOP)?)?;
    if !mem::readable(at, 640 * rows) {
        return None;
    }
    // (`41cbc`: how much of which grey; the last all of one colour)
    let solid = pal[rd8(m.img.link(DROP_BLENDS) + 0x400) as usize];
    let kinds = [[0; 4], [160, 160, 160, 16], [128, 128, 128, 64], [64, 64, 64, 128], [solid[0], solid[1], solid[2], 255]];
    Some(unsafe { mem::slice(at, 640 * rows) }.iter().flat_map(|&d| kinds.get(d as usize).copied().unwrap_or([0; 4])).collect())
}

#[derive(Clone, Copy, Debug)]
struct Puff {
    /// Its place among the 64, and how long it has been there.
    slot: u32,
    age: f64,
    at: [f64; 3],
    height: f64,
    id: u32,
    colour: [u8; 3],
    section: i32,
    /// Kind 1: drawn after its section's cars, the other before them.
    smoke: bool,
}

/// The smoke to draw (`42b14`).
fn read_puffs(m: &Machine, section: i32, range: i32) -> Vec<Puff> {
    let g = |a: u32| rd(m.img.link(a));
    let info = g(SECTION_INFO);
    (0..64u32)
        .filter_map(|i| {
            let f = |k: u32| g(PUFFS + 0x100 * k + 4 * i);
            let (kind, age, s) = (f(0), f(1) as f64, f(5));
            if !matches!(kind, 1 | 2) || (s as i32 - section).abs() > range {
                return None;
            }
            let (table, id, height) = if kind == 1 {
                (m.img.link(SMOKE_TABLE), 0x7f, (2.0 * age + 256.0) / 256.0)
            } else {
                let at = info.wrapping_add(64 * s + 0x2c);
                let ground = if mem::readable(at, 2) { rd8(at) } else { 0 };
                let k = m.img.link(SMOKE_KINDS) + 8 * (rd8(m.img.link(GROUNDS) + 16 * ground) & 15);
                (rd(k), rd(k + 4), (age + 16.0) / 16.0)
            };
            let colour = if table == m.img.link(SMOKE_TABLE) { SMOKE } else { DUST };
            Some(Puff { slot: i, age, at: [2, 3, 4].map(|k| fx(f(k))), height, id, colour, section: s as i32, smoke: kind == 1 })
        })
        .collect()
}


fn frame_state(m: &Machine, pal: &[[u8; 3]; 256]) -> FrameState {
    let g = |a: u32| rd(m.img.link(a));
    let c = |i: u32, j: u32| fx(g(VIEW_ROT + 16 * j + 4 * i));
    let rot = [[c(0, 0), c(0, 1), c(0, 2)], [c(1, 0), c(1, 1), c(1, 2)], [-c(2, 0), -c(2, 1), -c(2, 2)]];
    let (w, h, x0, y0) = (g(VIEW_SIZE) as f64, g(VIEW_SIZE + 4) as f64, g(VIEW_AT) as f64, g(VIEW_AT + 4) as f64);
    let weather = g(WEATHER);
    // (`35d1c`, `35d0c`: night and fog fill the view with one colour)
    let plain = match weather {
        1 | 3 | 5 => Some(5),
        6 => Some(0x1f),
        _ => None,
    };
    let (section, range) = (g(SECTION_AT) as i32, range(g(RANGE) as i32));
    let shade = Shade::read(m);
    let reach = shade.filter(|_| weather == 6).and_then(|_| match fog_density() {
        Some(t) => fog_reach(&thick_fog(unsafe { mem::slice(m.img.link(FOG_LEVELS), 1024) }, t)),
        None => fog_reach(unsafe { mem::slice(m.img.link(SHADE_OF), 1024) }),
    });
    let curve = shade.map(|s| {
        std::sync::Arc::new(match reach {
            Some(r) => fog_curve(r),
            None => (s.limit as f32, curve(unsafe { mem::slice(m.img.link(SHADE_OF), (s.limit as u32).clamp(1, 1023) + 1) })),
        })
    });
    let full = LIGHTING.load(std::sync::atomic::Ordering::Relaxed) > 0;
    FrameState {
        kind: g(CAMERA_KIND),
        pos: [0, 4, 8].map(|k| fx(g(VIEW_POS + k))),
        rot,
        focal: g(FOCAL) as f64,
        centre: [x0 + g(CENTRE) as f64, y0 + g(CENTRE + 4) as f64],
        rect: [x0 as f32, y0 as f32, (x0 + w) as f32, (y0 + h) as f32],
        section,
        range: reach.filter(|_| full).map_or(range, |r| range.max(fog_range(r))),
        puffs: read_puffs(m, section, range),
        cars: Vec::new(),
        fall: Vec::new(),
        drops: None,
        shade,
        curve,
        lamps: rd(m.img.link(CARS) + (g(PLAYER) << 10) + 0x1c).min(3) as u8,
        fog: weather == 6,
        backdrop: plain.is_none().then(|| ((rd16(m.img.link(HEADING)) & 0x7fff) as f64 / 32.0, y0 + g(HORIZON) as i32 as f64, g(VIEW_SCALE) as f64 / 256.0)),
        clear: shown(pal[plain.unwrap_or(0)]),
    }
}

/// Sections drawn each way of the view's (the game: 40, or 32 at a lower detail). `SR_RAC_RANGE` (diagnostics).
fn range(game: i32) -> i32 {
    static ENV: std::sync::OnceLock<Option<i32>> = std::sync::OnceLock::new();
    ENV.get_or_init(|| std::env::var("SR_RAC_RANGE").ok()?.parse().ok()).unwrap_or(game).clamp(1, 1000)
}

// ---------------------------------------------------------------------------------------------------------------
// 60 fps: frames between the driving's steps

/// `FrameState::kind` of an all white view.
const WHITE_KIND: u32 = u32::MAX;
/// Further than this in one step of the driving is a jump (a car put back on the road, another roadside camera), not a
/// move: 100 units a second is far above any car's speed.
const JUMP: f64 = 4.0;
/// The time between steps. The frames are at least that far behind: always between two steps, however the steps and
/// the display's refreshes fall.
const STEP: f64 = 0.02;
/// Older than this the last step is a standing picture's (a pause).
const STALE: f64 = 0.1;

/// The driving's steps as the pictures showed them, each with its time; the newest last.
type History = std::collections::VecDeque<(std::time::Instant, FrameState)>;

/// The frame shown at `at`: the world then, less the steady lag, between the two steps either side of that time, and
/// how far between. None: the newest step as it is (no other before it, a pause, a cut).
fn in_between(history: &History, at: std::time::Instant, lag: &mut super::hioctane_scene::Lag) -> Option<(FrameState, f64)> {
    let newest = history.back()?.0;
    let seen = at.saturating_duration_since(newest).as_secs_f64();
    if seen > STALE {
        return None;
    }
    let w = at.checked_sub(std::time::Duration::from_secs_f64(lag.update(seen, at).max(STEP)))?;
    let mut i = history.len() - 1;
    while i > 1 && history[i - 1].0 > w {
        i -= 1;
    }
    let (a, b) = (history.get(i.checked_sub(1)?)?, &history[i]);
    let gap = b.0.checked_duration_since(a.0)?.as_secs_f64();
    if !(0.001..=STALE).contains(&gap) {
        return None;
    }
    let t = (w.saturating_duration_since(a.0).as_secs_f64() / gap).clamp(0.0, 1.0);
    Some((blend(&a.1, &b.1, t, gap)?, t))
}

fn lerp<const N: usize>(a: &[f64; N], b: &[f64; N], t: f64) -> [f64; N] {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

fn apart(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    (0..3).map(|k| (b[k] - a[k]).powi(2)).sum::<f64>().sqrt()
}

/// Rows of three.
fn turned(a: &[[f64; 3]], b: &[[f64; 3]], t: f64) -> [[f64; 3]; 3] {
    let flat = |m: &[[f64; 3]]| std::array::from_fn::<f64, 9, _>(|k| m[k / 3][k % 3]);
    let r = super::hioctane_scene::lerp_rot(&flat(a), &flat(b), t);
    std::array::from_fn(|i| std::array::from_fn(|j| r[3 * i + j]))
}

/// Between step a and step b, `gap` seconds later: b's world with the camera, the backdrop, the cars, the smoke, the
/// rain and snow moved back towards a. None: a cut (another camera, a jump, a turn of more than 60 degrees).
fn blend(a: &FrameState, b: &FrameState, t: f64, gap: f64) -> Option<FrameState> {
    let jump = JUMP * (gap / STEP).max(1.0);
    let trace: f64 = a.rot.iter().zip(&b.rot).map(|(p, q)| dot(p, q)).sum();
    if a.kind != b.kind || a.rect != b.rect || a.focal != b.focal || a.centre != b.centre || apart(&a.pos, &b.pos) > jump || trace < 2.0 {
        return None;
    }
    let mut fs = b.clone();
    fs.pos = lerp(&a.pos, &b.pos, t);
    fs.rot = turned(&a.rot, &b.rot, t);
    if let (Some(p), Some(q)) = (a.backdrop, b.backdrop) {
        // (its picture is 1024 pixels round)
        let d = q.0 - p.0;
        let d = d - 1024.0 * (d / 1024.0).round();
        fs.backdrop = Some((q.0 - d * (1.0 - t), p.1 + (q.1 - p.1) * t, q.2));
    }
    if let (Some(p), Some(q)) = (a.shade, fs.shade.as_mut()) {
        if p.cone == q.cone {
            q.lights = lerp(&p.lights, &q.lights, t);
        }
    }
    // (their places are about the eye)
    let world = |f: &FrameState, d: &[f64; 3]| -> [f64; 3] { std::array::from_fn(|k| f.pos[k] + d[k]) };
    let eye = fs.pos;
    let about = |p: [f64; 3]| -> [f64; 3] { std::array::from_fn(|k| p[k] - eye[k]) };
    for c in &mut fs.cars {
        let was = a.cars.iter().find(|p| p.slot == c.slot && p.kind == c.kind);
        let was = was.filter(|p| apart(&world(a, &p.parts[0][3]), &world(b, &c.parts[0][3])) <= jump);
        for (k, part) in c.parts.iter_mut().enumerate() {
            let now = world(b, &part[3]);
            let Some(p) = was.map(|p| &p.parts[k]) else {
                part[3] = about(now);
                continue;
            };
            let r = turned(&p[..3], &part[..3], t);
            *part = [r[0], r[1], r[2], about(lerp(&world(a, &p[3]), &now, t))];
        }
    }
    // smoke: a new puff waits for its step (its car is not there yet)
    fs.puffs.retain_mut(|q| {
        let Some(p) = a.puffs.iter().find(|p| p.slot == q.slot && p.smoke == q.smoke && p.age <= q.age && apart(&p.at, &q.at) <= jump) else {
            return t >= 1.0;
        };
        q.at = lerp(&p.at, &q.at, t);
        q.height = p.height + (q.height - p.height) * t;
        true
    });
    // rain and snow: each particle found in both (sorted), but not one that has gone from the ground to the top again
    let place = |f: &FrameState, v: &[f64; 3]| -> [f64; 3] { std::array::from_fn(|k| f.pos[k] + (0..3).map(|r| f.rot[r][k] * v[r]).sum::<f64>()) };
    let mut old = a.fall.iter().peekable();
    let rot = fs.rot;
    fs.fall.retain_mut(|q| {
        while old.next_if(|p| p.id < q.id).is_some() {}
        let mut at = place(b, &q.at);
        if let Some(p) = old.peek().filter(|p| p.id == q.id) {
            let from = place(a, &p.at);
            if apart(&from, &at) <= jump {
                at = lerp(&from, &at, t);
            }
        }
        let d = about(at);
        q.at = rot.map(|r| dot(&r, &d));
        q.at[2] > NEAR
    });
    Some(fs)
}

fn dot(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The mesh being built, in the scene's units about the camera.
struct Builder<'a> {
    fs: &'a FrameState,
    /// Shading in full colour.
    full: Option<&'a DistanceShade>,
    vertices: Vec<Vertex>,
    /// Indices per material.
    lists: Vec<Vec<u32>>,
    /// Blended surfaces, painted in this order after everything in `lists`: material, indices.
    painted: Vec<(u32, Vec<u32>)>,
}

impl Builder<'_> {
    fn push(&mut self, d: [f64; 3], uv: [f32; 2], color: [u8; 4]) -> u32 {
        self.vertices.push(Vertex { pos: d.map(|v| (v * SCALE) as f32), normal: [0.0; 3], uv, color });
        self.vertices.len() as u32 - 1
    }

    /// A corner's shade by its place.
    fn shade(&self, d: &[f64; 3]) -> [u8; 4] {
        match self.full {
            Some(_) => DistanceShade::BY_PLACE,
            None => [self.fs.shade.map_or(255, |s| s.red(dot(&self.fs.rot[0], d), dot(&self.fs.rot[2], d))), 255, 255, 255],
        }
    }

    /// The shade at a place, for a surface all of it (a sprite, a car); `level`: the game's (`Combine::Lookup`).
    fn shade_all(&self, d: &[f64; 3], level: Option<u8>) -> [u8; 4] {
        match (self.full, level) {
            (Some(f), _) if f.beams.is_some() => DistanceShade::BY_PLACE,
            (Some(f), _) if f.cone < 3 => DistanceShade::flat(f.level_at(dot(&self.fs.rot[0], d) as f32, dot(&self.fs.rot[2], d) as f32)),
            (Some(_), _) => DistanceShade::UNSHADED,
            (None, Some(l)) => [4 * l, 255, 255, 255],
            (None, None) => self.shade(d),
        }
    }

    fn quad(&mut self, q: &Quad, mat: u32) {
        let d = q.corners.map(|c| std::array::from_fn::<f64, 3, _>(|k| c[k] - self.fs.pos[k]));
        // the game's test: a side is seen when its normal looks back at the eye
        let seen = [dot(&q.normals[0], &d[0]) <= 0.0, dot(&q.normals[1], &d[2]) <= 0.0];
        if !seen[0] && !seen[1] {
            return;
        }
        // over another quad: nearer along the lines of sight, the same picture
        let k = if q.over == 0 {
            1.0
        } else {
            let far = d.iter().map(|d| dot(d, d)).fold(0.0, f64::max).sqrt();
            1.0 - q.over as f64 * (OVER_PULL / far.max(1e-3)).min(OVER_PART)
        };
        let turn = TURNS[(q.turn & 7) as usize];
        let v: [u32; 4] = std::array::from_fn(|i| {
            let shade = self.shade(&d[i]);
            self.push(d[i].map(|v| v * k), CORNERS[turn[i]], shade)
        });
        let list = &mut self.lists[mat as usize];
        if seen[0] {
            list.extend([v[0], v[1], v[3]]);
        }
        if seen[1] {
            list.extend([v[2], v[3], v[1]]);
        }
    }

    /// Four corners facing the screen: `at` the middle of the lower edge (from the eye), sizes along the screen.
    fn card(&mut self, at: [f64; 3], half: f64, height: f64, uv: [f32; 4], shade: [u8; 4], mat: u32) {
        let [right, down, _] = self.fs.rot;
        let v = [(-half, -height, uv[0], uv[1]), (half, -height, uv[2], uv[1]), (half, 0.0, uv[2], uv[3]), (-half, 0.0, uv[0], uv[3])]
            .map(|(x, y, s, t)| self.push(std::array::from_fn(|k| at[k] + right[k] * x + down[k] * y), [s, t], shade));
        self.lists[mat as usize].extend([v[0], v[1], v[2], v[0], v[2], v[3]]);
    }

    fn sprite(&mut self, s: &Sprite, p: &Placed, mat: u32) {
        let d: [f64; 3] = std::array::from_fn(|k| s.foot[k] - self.fs.pos[k]);
        let z = dot(&self.fs.rot[2], &d);
        if z <= NEAR {
            return;
        }
        // nearer along the line of sight, and smaller by as much: the same picture
        let k = 1.0 - (SPRITE_PULL / z).min(0.25);
        let uv = if s.mirrored { [p.uv[2], p.uv[1], p.uv[0], p.uv[3]] } else { p.uv };
        let shade = self.shade_all(&d, None);
        self.card(d.map(|v| v * k), s.height * p.aspect * k / 2.0, s.height * k, uv, shade, mat);
    }

    /// The backdrop: a picture 1024 pixels round (twice), its row 280 on the horizon, turned with the view's roll about
    /// the horizon's middle.
    fn backdrop(&mut self, (column, horizon, scale): (f64, f64, f64), mat: u32) {
        let fs = self.fs;
        // the world's up on the screen
        let (ux, uy) = (-fs.rot[0][1], -fs.rot[1][1]);
        let n = ux.hypot(uy).max(1e-6);
        let (ux, uy) = (ux / n, uy / n);
        let middle = (fs.rect[0] + fs.rect[2]) as f64 / 2.0;
        const HALF: f64 = 2048.0;
        let at = |x: f64, up: f64| {
            // screen: along the horizon (right of up), and up
            let (sx, sy) = (middle + x * -uy + up * ux, horizon + x * ux + up * uy);
            let (vx, vy) = ((sx - fs.centre[0]) / fs.focal * FAR, (sy - fs.centre[1]) / fs.focal * FAR);
            std::array::from_fn::<f64, 3, _>(|k| fs.rot[0][k] * vx + fs.rot[1][k] * vy + fs.rot[2][k] * FAR)
        };
        let u = |x: f64| ((column + x / scale) / 1024.0) as f32;
        let t = |up: f64| ((BACKDROP_ABOVE - up / scale) / BACKDROP_ROWS as f64) as f32;
        let v = [(-HALF, 1500.0), (HALF, 1500.0), (HALF, -1500.0), (-HALF, -1500.0)].map(|(x, up)| self.push(at(x, up), [u(x), t(up)], [255; 4]));
        self.lists[mat as usize].extend([v[0], v[1], v[2], v[0], v[2], v[3]]);
    }
}

/// When the game draws a car or puff (`334eb`, `3366e`; the greater, the later): the sections from far to near on both
/// sides of the view's, in each the dust, the cars, the smoke; a car a section nearer than it is (`4006b`).
fn when(view: i32, section: i32, car: bool, smoke: bool) -> (i32, i32) {
    let s = if car { section - (section - view).signum() } else { section };
    let turn = 2 * (s - view).abs() - (s > view) as i32;
    (-turn, if car { 1 } else { 2 * smoke as i32 })
}

/// The smoke and dust, with the cars painted again in the game's order: what a car is drawn over does not show through
/// it, wherever it is. (A car's own depth lets it through only where it is seen.) `cars`: their indices by material.
fn puffs_and_cars(w: &mut Builder, b: &Built, cars: Vec<Vec<(u32, Vec<u32>)>>) {
    enum What<'a> {
        Puff([f64; 3], &'a Puff),
        Car(Vec<(u32, Vec<u32>)>),
    }
    let fs = w.fs;
    let mut list: Vec<((i32, i32), f64, What)> = Vec::new();
    for p in &fs.puffs {
        let d: [f64; 3] = std::array::from_fn(|k| p.at[k] - fs.pos[k]);
        let z = dot(&fs.rot[2], &d);
        if z > NEAR {
            list.push((when(fs.section, p.section, false, p.smoke), z, What::Puff(d, p)));
        }
    }
    if list.is_empty() {
        return;
    }
    for (c, drawn) in fs.cars.iter().zip(cars) {
        list.push((when(fs.section, c.section, true, false), dot(&fs.rot[2], &c.parts[0][3]), What::Car(drawn)));
    }
    list.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
    for (_, z, what) in list {
        match what {
            // (over nothing yet: as it is)
            What::Car(drawn) if !w.painted.is_empty() => w.painted.extend(drawn.into_iter().map(|(mat, list)| (mat + 1, list))),
            What::Car(_) => {}
            What::Puff(d, p) => {
                let Some(&(_, mat, aspect)) = b.puffs.iter().find(|m| m.0 == p.id) else { continue };
                let k = 1.0 - (SPRITE_PULL / z).min(0.25);
                let from = w.vertices.len();
                w.card(d.map(|v| v * k), p.height * aspect * k / 2.0, p.height * k, [0.0, 0.0, 1.0, 1.0], [255; 4], mat);
                w.vertices[from..].iter_mut().for_each(|v| v.color = [p.colour[0], p.colour[1], p.colour[2], 255]);
                let drawn = std::mem::take(&mut w.lists[mat as usize]);
                w.painted.push((mat, drawn));
            }
        }
    }
}

/// Rain and snow: the game's shapes, in its pixels: streaks of 2 to 16 rows leaning a little, dots of 1 to 4 pixels.
fn fall(w: &mut Builder, b: &Built) {
    let fs = w.fs;
    for f in &fs.fall {
        let size = f.at[2] / fs.focal;
        // corners in pixels from the particle's own, right and down
        let mut shape = |c: [[f64; 2]; 4]| {
            let ids = c.map(|[x, y]| {
                let v = [f.at[0] + x * size, f.at[1] + y * size, f.at[2]];
                let d = std::array::from_fn(|k| fs.rot[0][k] * v[0] + fs.rot[1][k] * v[1] + fs.rot[2][k] * v[2]);
                let shade = if w.full.is_some() { DistanceShade::BY_PLACE } else { [4 * f.level, 255, 255, 255] };
                w.push(d, [(f.colour as f32 + 0.5) / 256.0, 0.5], shade)
            });
            w.lists[b.flat as usize].extend([ids[0], ids[1], ids[2], ids[0], ids[2], ids[3]]);
        };
        let band = [80.0, 48.0, 24.0].iter().filter(|&&d| f.row <= d).count();
        let block = |x: f64, y: f64, w: f64, h: f64| [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        if f.snow {
            match band {
                0 => shape(block(0.0, 0.0, 1.0, 1.0)),
                1 => shape(block(0.0, 0.0, 2.0, 1.0)),
                2 => shape(block(0.0, 0.0, 2.0, 2.0)),
                _ => {
                    shape(block(1.0, 0.0, 2.0, 1.0));
                    shape(block(0.0, 1.0, 4.0, 2.0));
                    shape(block(1.0, 3.0, 2.0, 1.0));
                }
            }
        } else {
            let rows = (2 << band) as f64;
            let lean = -0.27 * rows;
            shape([[0.0, 0.0], [1.0, 0.0], [1.0 + lean, rows], [lean, rows]]);
        }
    }
}

/// The drops on the windscreen, pixel for pixel on the picture, before everything.
fn drops(w: &mut Builder, b: &Built) {
    let fs = w.fs;
    let Some([top, rows]) = fs.drops else { return };
    let z = 1.5 * NEAR;
    let ids = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(u, v)| {
        let (sx, sy) = (640.0 * u, top as f64 + rows as f64 * v);
        let (x, y) = ((sx - fs.centre[0]) / fs.focal * z, (sy - fs.centre[1]) / fs.focal * z);
        let d = std::array::from_fn(|k| fs.rot[0][k] * x + fs.rot[1][k] * y + fs.rot[2][k] * z);
        w.push(d, [u as f32, (rows as f64 * v / 480.0) as f32], [255; 4])
    });
    w.painted.push((b.drops.0, vec![ids[0], ids[1], ids[2], ids[0], ids[2], ids[3]]));
}

/// Nothing is to be seen at `at` (from the eye) for the fog.
fn lost_in_fog(f: &DistanceShade, rot: &[[f64; 3]; 3], at: &[f64; 3]) -> bool {
    f.cone < 3 && f.level_at(dot(&rot[0], at) as f32, dot(&rot[2], at) as f32) > 15.9
}

/// A car: every part nearer by `CAR_PULL` along the line of sight and smaller by as much (the same picture, above the
/// ground it stands in), the wheels' faces a little more, over the body's sides.
fn car(w: &mut Builder, b: &Built, c: &Car) {
    let Some((_, model)) = b.cars.iter().find(|m| m.0 == c.kind) else { return };
    // (its lights are never fogged: without the car, two specks in the grey)
    if w.fs.fog && w.full.is_some_and(|f| lost_in_fog(f, &w.fs.rot, &c.parts[0][3])) {
        return;
    }
    let turn = |m: &[[f64; 3]; 4], v: &[f64; 3]| std::array::from_fn::<f64, 3, _>(|k| v[0] * m[0][k] + v[1] * m[1][k] + v[2] * m[2][k]);
    let place = |m: &[[f64; 3]; 4], v: &[f64; 3]| {
        let d = turn(m, v);
        std::array::from_fn::<f64, 3, _>(|k| d[k] + m[3][k])
    };
    let seen = |part: usize, i: usize| {
        let (m, Some(q)) = (&c.parts[part], model.parts[part].get(i)) else { return false };
        dot(&turn(m, &q.normal), &place(m, &q.corners[0])) <= 0.0
    };
    let z = dot(&w.fs.rot[2], &c.parts[0][3]).max(1.0);
    let near = 1.0 - (CAR_PULL / z).min(0.25);
    let nearer = 1.0 - ((CAR_PULL + WHEEL_PULL) / z).min(0.27);
    // pictures; flat sides and shadow
    let shade = |level: u8, section: bool| match w.full {
        Some(_) if section || c.own && level > 0 => DistanceShade::flat(level as f32),
        _ => w.shade_all(&c.parts[0][3], Some(level)),
    };
    let shades = [shade(c.levels[0], c.section_shade), shade(c.levels[1], false)];
    let mut draw = |part: usize, i: usize, k: f64| {
        if !seen(part, i) {
            return;
        }
        let q = &model.parts[part][i];
        let (mat, shade) = match q.paint {
            Paint::Page(page, _) => (model.pages[page.min(2) as usize], shades[0]),
            _ => (b.flat, shades[1]),
        };
        // a side with its lights on: another place in page 2
        let lit = c.lights.iter().zip(&model.lights).filter(|l| part == 0 && *l.0).filter_map(|l| l.1.iter().find(|s| s.0 == i)).next_back();
        let (mat, corner) = match (q.paint, lit) {
            (Paint::Page(..), Some(&(_, at))) => (model.pages[2], at),
            (Paint::Page(_, at), None) => (mat, at),
            _ => (mat, [0, 0]),
        };
        let ids: Vec<u32> = (0..q.corners.len())
            .map(|n| {
                let uv = match q.paint {
                    Paint::Page(..) => std::array::from_fn(|a| ((corner[a] as f64 + q.uv[n][a]) / 256.0) as f32),
                    Paint::Flat(colour) => [(colour as f32 + 0.5) / 256.0, 0.5],
                    Paint::Shadow => [(c.shadow as f32 + 0.5) / 256.0, 0.5],
                };
                w.push(place(&c.parts[part], &q.corners[n]).map(|v| v * k), uv, shade)
            })
            .collect();
        let list = &mut w.lists[mat as usize];
        (1..ids.len() - 1).for_each(|n| list.extend([ids[0], ids[n], ids[n + 1]]));
    };
    draw(1, 0, near);
    (0..model.parts[0].len()).for_each(|i| draw(0, i, near));
    for wheel in 0..4 {
        draw(2 + wheel, model.wheel[0], near);
        if seen(0, model.panels[wheel / 2]) {
            draw(2 + wheel, model.wheel[1], nearer);
        }
    }
}

fn world_mesh(b: &Built, fs: &FrameState, full: Option<&DistanceShade>) -> FrameMesh {
    let mut w = Builder { fs, full, vertices: Vec::with_capacity(8192), lists: vec![Vec::new(); b.scene.materials.len()], painted: Vec::new() };
    if let (Some(bd), Some(mat)) = (fs.backdrop, b.backdrop) {
        w.backdrop(bd, mat);
    }
    let from = (fs.section - fs.range).max(0) as usize;
    let to = ((fs.section + fs.range + 1).max(0) as usize).min(b.sections.len());
    for s in b.sections.get(from..to).unwrap_or(&[]) {
        for q in &s.quads {
            if let Some(mat) = b.mats[q.texture as usize] {
                w.quad(q, mat);
            }
        }
        for p in &s.sprites {
            if let Some(placed) = &b.sprites[p.id as usize] {
                w.sprite(p, placed, b.sprite_mat);
            }
        }
    }
    let cars = fs.cars.iter().map(|c| {
        let had: Vec<usize> = w.lists.iter().map(Vec::len).collect();
        car(&mut w, b, c);
        w.lists.iter().zip(had).enumerate().filter(|(_, (l, had))| l.len() > *had).map(|(i, (l, had))| (i as u32, l[had..].to_vec())).collect()
    });
    let cars = cars.collect();
    fall(&mut w, b);
    puffs_and_cars(&mut w, b, cars);
    drops(&mut w, b);
    let mut mesh = Mesh { vertices: w.vertices, ..Default::default() };
    let solid = w.lists.into_iter().enumerate().map(|(i, l)| (i as u32, l));
    for (material, list) in solid.chain(w.painted).filter(|(_, l)| !l.is_empty()) {
        let at = mesh.indices.len() as u32;
        mesh.indices.extend(list);
        mesh.ranges.push(MeshRange { material, indices: at..mesh.indices.len() as u32 });
    }
    FrameMesh { origin: fs.pos.map(|v| v * SCALE), mesh: std::sync::Arc::new(mesh), kept: None, scenery: true }
}

fn frame_data(b: &Built, fs: &FrameState) -> FrameData {
    let r = &fs.rot;
    let camera = Camera {
        pos: fs.pos.map(|v| v * SCALE),
        rot: std::array::from_fn(|k| r[k / 3][k % 3] as f32),
        proj: Projection {
            center: fs.centre.map(|v| v as f32),
            scale: [fs.focal as f32; 2],
            near: (NEAR * SCALE) as f32,
            far: (2.0 * FAR * SCALE) as f32,
        },
    };
    let c = fs.clear;
    let view = View { camera, viewport: fs.rect, mirror: false, clear: Some([(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]), fog: None, sky: None };
    let lighting = LIGHTING.load(std::sync::atomic::Ordering::Relaxed);
    let full = (lighting > 0).then(|| std::sync::Arc::new(DistanceShade { beams: if lighting == 2 { beams(fs) } else { None }, ..full_shade(fs) }));
    FrameData { views: vec![view], meshes: vec![world_mesh(b, fs, full.as_deref())], shade: full, ..Default::default() }
}

/// The shade tables' new contents: the world's (`shade_rows`) for every texture size, the cars' (`car_rows`).
fn table_updates(b: &Built, rows: &[u8]) -> Vec<TextureUpdate> {
    let (world, cars) = rows.split_at(17 * 256 + 512);
    let mut out = Vec::with_capacity(5 * b.tables.len() + 5);
    for (t, rows) in b.tables.iter().map(|&t| (t, world)).chain([(b.car_table, cars)]) {
        let (levels, ramp) = rows.split_at(17 * 256);
        for k in 0..4usize {
            let pixels = (0..17).flat_map(|r| levels[256 * r + 64 * k..][..64].iter().flat_map(|&i| rgba(b.pal[i as usize]))).collect();
            out.push(TextureUpdate { texture: t + k as u32, rect: Some([0, 0, 64, 17]), pixels });
        }
        if ramp.is_empty() {
            continue;
        }
        out.push(TextureUpdate { texture: t, rect: Some([0, 32, 64, 8]), pixels: ramp.iter().flat_map(|&l| [l, l, l, 255]).collect() });
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// The game's drawing

#[derive(Default)]
struct Native {
    /// The renderer setting, read when a stage starts.
    on: bool,
    failed: bool,
    built: Option<Built>,
    /// Counts the scenes built; the one the renderer has.
    number: u32,
    uploaded: u32,
    /// The world is being drawn with the keyed copies; the tables' bytes to put back.
    swapped: bool,
    saved: Vec<(u32, u8)>,
    /// The last main views (`History`), and whether the newest is of the picture about to be shown.
    history: History,
    fresh: bool,
    /// How far the frames are behind the driving's steps.
    lag: super::hioctane_scene::Lag,
    smooth: Smooth,
    /// The shade tables' rows, as last made, and whether the renderer has them.
    rows: Vec<u8>,
    rows_sent: bool,
    /// The cars of the main view being drawn.
    cars: Vec<Car>,
    /// The car whose shadow's turn it was is the game's to draw (`car_shadow`); the log has had a line about one.
    by_game: bool,
    told: bool,
    /// Its sections with rain or snow.
    fall: Vec<u32>,
    /// It is all white (`WHITE_VIEW`).
    white: bool,
    /// Textures changed since the renderer last had them; the drops it has; the next page to look at (`car_page`).
    updates: Vec<TextureUpdate>,
    drops: Vec<u8>,
    page: usize,
    frames: u64,
}

static NATIVE: Mutex<Option<Native>> = Mutex::new(None);

fn with_native<R>(f: impl FnOnce(&mut Native) -> R) -> R {
    f(NATIVE.lock().unwrap().get_or_insert_with(Native::default))
}

fn stage_start(_: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    with_native(|n| {
        n.put_back();
        let frames = n.frames;
        let number = n.number;
        let uploaded = n.uploaded;
        *n = Native { on: fake() || crate::native::frame::requested(), frames, number, uploaded, ..Default::default() };
        crate::info!("rac native: a stage starts, {}", if n.on { "Modern Renderer" } else { "original software renderer" });
    });
    HookResult::Resume(tramp)
}

impl Native {
    /// The world's pictures become the key's.
    fn swap(&mut self, m: &Machine) {
        let Some(b) = &self.built else { return };
        for (entry, original, copy) in &b.keyed.pictures {
            if rd(*entry) == *original {
                unsafe { mem::wr32(*entry, copy.as_ptr() as usize as u32) };
            }
        }
        // the tables the game draws through (the shades, the smoke's blends: a row per level, a column per colour under
        // it): the key stays the key, and nothing else becomes it
        let mut tables = vec![m.img.link(SMOKE_TABLE)];
        if rd(m.img.link(SHADED)) != 0 {
            tables.push(m.img.link(SHADES));
        }
        for k in 0..16 {
            let t = rd(m.img.link(SMOKE_KINDS) + 8 * k);
            if !tables.contains(&t) && mem::readable(t, SHADES_LEN) {
                tables.push(t);
            }
        }
        self.saved.clear();
        let tables = tables.into_iter().map(|t| (t, SHADES_LEN)).chain([(m.img.link(DROP_BLENDS), 0x500)]);
        for (t, len) in tables {
            for (i, v) in unsafe { mem::slice_mut(t, len) }.iter_mut().enumerate() {
                let new = if i & 0xff == KEY as usize { KEY } else if *v == KEY { b.keyed.instead } else { continue };
                if new != *v {
                    self.saved.push((t + i as u32, *v));
                    *v = new;
                }
            }
        }
        self.swapped = true;
    }

    fn put_back(&mut self) {
        if !std::mem::take(&mut self.swapped) {
            return;
        }
        for (entry, original, copy) in self.built.iter().flat_map(|b| &b.keyed.pictures) {
            if rd(*entry) == copy.as_ptr() as usize as u32 {
                unsafe { mem::wr32(*entry, *original) };
            }
        }
        for (at, v) in self.saved.drain(..) {
            unsafe { mem::wr8(at, v) };
        }
    }
}

/// The player's damage in the log, every two seconds while it grows (car record +16Ch.., 32 bits = 100%; +1B0h, the
/// front's, decides the headlights +1Ch; `28702`: none in race kind 3 with `[72559]` set).
fn log_damage(m: &Machine) {
    static LAST: Mutex<Option<(std::time::Instant, [u32; 21])>> = Mutex::new(None);
    let car = m.img.link(CARS) + (rd(m.img.link(PLAYER)) << 10);
    let now: [u32; 21] = std::array::from_fn(|i| rd(car + 0x16c + 4 * i as u32));
    let mut last = LAST.lock().unwrap();
    if last.as_ref().is_some_and(|(at, was)| at.elapsed().as_secs_f64() < 2.0 || *was == now) {
        return;
    }
    *last = Some((std::time::Instant::now(), now));
    let percent = |v: u32| v as f64 / u32::MAX as f64 * 100.0;
    let all: Vec<String> = now.iter().map(|&v| format!("{:.2}", percent(v))).collect();
    crate::info!(
        "rac damage: front {:.3}%, headlights {}, race kind {}, no damage {}, counted {}; all: {}",
        percent(now[17]),
        rd(car + 0x1c),
        rd(m.img.link(RACE)),
        rd8(m.img.link(0x72559)),
        rd(car + 0x160),
        all.join(" ")
    );
}

/// The main view's backdrop: under the native view, its fill with the key instead, and the world's pictures keyed.
fn backdrop(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    // diagnostics: the player's headlights, 0 (both broken) to 3, as crashes leave them
    static LIGHTS: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    if let Some(l) = LIGHTS.get_or_init(|| std::env::var("SR_RAC_LIGHTS").ok()?.parse().ok().filter(|&l| l <= 3)) {
        unsafe { mem::wr32(m.img.link(CARS) + (rd(m.img.link(PLAYER)) << 10) + 0x1c, *l) };
        // (its table too: the game takes it when a light breaks; not by day or in fog)
        if rd8(m.img.link(SHADE_OF)) == 16 {
            unsafe { std::ptr::copy(m.img.link(0xf7904 + (*l << 10)) as *const u8, m.img.link(SHADE_OF) as *mut u8, 509) };
        }
    }
    static DENSITY: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    if let Some(d) = DENSITY.get_or_init(|| std::env::var("SR_RAC_FALL").ok()?.parse().ok()) {
        unsafe { mem::wr32(m.img.link(FALL_DENSITY), (*d).min(0x10000)) };
    }
    if rd(m.img.link(IN_MIRROR)) != 0 {
        return HookResult::Resume(tramp);
    }
    log_damage(m);
    let mm: &Machine = m;
    let keyed = with_native(|n| {
        if !n.on || n.failed {
            return false;
        }
        if n.built.is_none() {
            let t = std::time::Instant::now();
            match build(mm) {
                Ok(b) => {
                    let (q, s) = b.sections.iter().fold((0, 0), |a, s| (a.0 + s.quads.len(), a.1 + s.sprites.len()));
                    crate::info!(
                        "rac native: {} sections, {q} quads, {s} sprites, {} materials, {} textures, in {} ms",
                        b.sections.len(),
                        b.scene.materials.len(),
                        b.scene.textures.len(),
                        t.elapsed().as_millis()
                    );
                    n.built = Some(b);
                    n.number += 1;
                    n.rows.clear();
                }
                Err(e) => {
                    crate::warn!("rac native: this stage with the original renderer: {e}");
                    n.failed = true;
                    return false;
                }
            }
        }
        n.cars.clear();
        n.fall.clear();
        if !fake() {
            n.swap(mm);
        }
        !fake()
    });
    if !keyed {
        return HookResult::Resume(tramp);
    }
    let g = |a: u32| rd(m.img.link(a));
    let (buf, w, h) = (g(VIEW_BUF), g(VIEW_SIZE).min(640), g(VIEW_SIZE + 4).min(480));
    for y in 0..h {
        unsafe { mem::slice_mut(buf + 640 * y, w) }.fill(KEY);
    }
    HookResult::Resume(m.img.link(BACKDROP_RET))
}

/// A section of the main view with rain or snow: drawn by the native view.
fn fall_section(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let section = rd16(f.esi + 2);
    let skip = with_native(|n| {
        if n.built.is_some() {
            n.fall.push(section);
        }
        n.swapped
    });
    HookResult::Resume(if skip { m.img.link(FALL_RET) } else { tramp })
}

/// The main view's white (`mov eax, 3b3b3b3b`, 5 bytes) with the key instead: the native view is white, all of it.
fn white(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    if fake() || rd(m.img.link(IN_MIRROR)) != 0 || !with_native(|n| n.built.is_some()) {
        return HookResult::Resume(tramp);
    }
    with_native(|n| n.white = true);
    f.eax = u32::from_ne_bytes([KEY; 4]);
    // (in the car edi has just been set to the whole picture)
    let at = if rd(m.img.link(CAMERA_KIND)) == 0 { WHITE_PICTURE } else { WHITE_VIEW };
    HookResult::Resume(m.img.link(at + 5))
}

/// The cars' pictures get dirty and clean again (`41ae8`, `41b44`): one page a frame is looked at.
fn car_page(m: &Machine, b: &mut Built, turn: usize) -> Option<TextureUpdate> {
    let (kind, model) = b.cars.get(turn / 3 % b.cars.len().max(1))?;
    let page = turn % 3;
    let texture = b.scene.materials.get(model.pages[page] as usize)?.texture?;
    let at = rd(m.img.link(CAR_PAGES + 4 * kind)) + ((page as u32) << 16);
    if !mem::readable(at, 0x10000) {
        return None;
    }
    let now = unsafe { mem::slice(at, 0x10000) };
    let had = &mut b.scene.textures.get_mut(texture as usize)?.pixels;
    if had.as_slice() == now {
        return None;
    }
    had.copy_from_slice(now);
    Some(TextureUpdate { texture, rect: None, pixels: now.to_vec() })
}

fn dark_quad(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    if with_native(|n| n.swapped) {
        unsafe { mem::wr32(m.img.link(FLAT_COLOUR), u32::from_ne_bytes([KEY; 4])) };
        return HookResult::Resume(m.img.link(DARK_QUAD_DRAWN));
    }
    HookResult::Resume(tramp)
}

/// A car of the main view in fog, past the place where the game's is complete: the game leaves it out. The fog in full
/// colour lets see further (`fog_curve`), so it is drawn here as well, until `car` finds it all in the fog.
fn car_limit(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    let g = |a: u32| rd(m.img.link(a));
    let past = f.edx as i32 >= g(SHADE_LIMIT) as i32;
    if past && g(WEATHER) == 6 && LIGHTING.load(std::sync::atomic::Ordering::Relaxed) > 0 && with_native(|n| n.swapped) {
        f.edx = g(SHADE_LIMIT);
        return HookResult::Resume(m.img.link(CAR_WITHIN));
    }
    HookResult::Resume(tramp)
}

/// A car of the main view, its matrices made: kept for the native view, and not drawn by the game. One the native view
/// cannot draw is left to the game: in its own resolution, but there.
fn car_shadow(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    let mm: &Machine = m;
    let skip = with_native(|n| {
        let Some(b) = n.built.as_ref().filter(|_| rd(mm.img.link(IN_MIRROR)) == 0) else { return false };
        match read_car_state(mm).filter(|c| b.cars.iter().any(|t| t.0 == c.kind)) {
            Some(c) => n.cars.push(c),
            None => {
                n.by_game = n.swapped;
                if !std::mem::replace(&mut n.told, true) {
                    crate::warn!("rac native: car {} (type {}) left to the game", rd(mm.img.link(CAR_SLOT)) / 8, rd(mm.img.link(CAR_KIND)));
                }
                return false;
            }
        }
        n.swapped
    });
    HookResult::Resume(if skip { m.img.link(CAR_SHADOW_RET) } else { tramp })
}

fn car_body(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    let skip = with_native(|n| !std::mem::take(&mut n.by_game) && n.swapped);
    HookResult::Resume(if skip { m.img.link(CAR_BODY_RET) } else { tramp })
}

/// The main view is drawn: the game's own pictures back, the frame's native view made.
fn view_done(m: &mut Machine, _: &mut HookFrame, tramp: u32) -> HookResult {
    let mm: &Machine = m;
    with_native(|n| {
        let keyed = n.swapped;
        n.put_back();
        n.fresh = false;
        let g = |a: u32| rd(mm.img.link(a));
        super::racrally_hud::view((g(CAMERA_KIND) != 0 && g(VIEW_KIND) == 0).then(|| g(RACE)));
        let white = std::mem::take(&mut n.white);
        let Some(b) = n.built.as_mut().filter(|_| keyed || white || fake()) else {
            n.history.clear();
            return;
        };
        let now = super::racrally::last_step(mm).map_or_else(std::time::Instant::now, |s| s.0);
        // (the same step again: its newer picture)
        while n.history.back().is_some_and(|h| h.0 >= now) {
            n.history.pop_back();
        }
        while n.history.len() > 3 {
            n.history.pop_front();
        }
        n.frames += 1;
        n.page = n.page.wrapping_add(1);
        if let Some(u) = car_page(mm, b, n.page) {
            n.updates.retain(|o| o.texture != u.texture);
            n.updates.push(u);
        }
        let b = &*b;
        if white {
            let mut fs = frame_state(mm, &b.pal);
            (fs.kind, fs.range, fs.section, fs.backdrop, fs.clear) = (WHITE_KIND, 0, -1, None, shown(b.pal[WHITE as usize]));
            fs.puffs.clear();
            n.history.push_back((now, fs));
            n.fresh = true;
            return;
        }
        let t = std::time::Instant::now();
        let mut fs = frame_state(mm, &b.pal);
        fs.cars = std::mem::take(&mut n.cars);
        fs.fall = read_fall(mm, &fs, &n.fall);
        if g(CAMERA_KIND) == 0 && g(FALL_KIND) != 0 {
            let [top, bottom] = WINDSCREEN.map(g);
            let rows = [top, bottom.saturating_sub(top).min(480)];
            if let Some(px) = read_drops(mm, &b.pal, rows) {
                fs.drops = Some(rows);
                if px != n.drops {
                    n.updates.retain(|o| o.texture != b.drops.1);
                    n.updates.push(TextureUpdate { texture: b.drops.1, rect: Some([0, 0, 640, rows[1]]), pixels: px.clone() });
                    n.drops = px;
                }
            }
        }
        let mut rows = shade_rows(mm, fs.shade.as_ref());
        rows.extend(car_rows(mm));
        if rows != n.rows {
            (n.rows, n.rows_sent) = (rows, false);
        }
        if n.frames % 300 == 1 {
            let read = t.elapsed();
            let mesh = world_mesh(b, &fs, None).mesh;
            crate::debug!(
                "rac native: frame {}: section {}, {} triangles in {} ranges, read in {:.2} ms, made in {:.2} ms",
                n.frames,
                fs.section,
                mesh.indices.len() / 3,
                mesh.ranges.len(),
                read.as_secs_f64() * 1000.0,
                (t.elapsed() - read).as_secs_f64() * 1000.0
            );
        }
        n.history.push_back((now, fs));
        n.fresh = true;
    });
    HookResult::Resume(tramp)
}

/// At every shown picture (`vga::frame`): the native view under the key.
fn underlay(b: &mut dyn crate::glide::Backend, _size: (u32, u32), pixels: &mut [u8]) -> Option<u8> {
    let mut g = NATIVE.lock().unwrap();
    let n = g.as_mut()?;
    let built = n.built.as_ref()?;
    let newest = n.history.back()?;
    // a picture without a new view (a pause) still shows the last one, a menu's does not
    if !n.fresh && pixels.iter().filter(|&&i| i == KEY).count() * 5 < pixels.len() {
        return None;
    }
    if n.uploaded != n.number {
        if let Err(e) = b.native_scene(&built.scene) {
            crate::warn!("rac native: the renderer refused the scene: {e}");
            n.failed = true;
            return None;
        }
        n.uploaded = n.number;
        n.rows_sent = false;
        n.drops.clear();
    }
    let start = std::time::Instant::now();
    let at = crate::vga::show_at();
    let between = if crate::interp::enabled() { in_between(&n.history, at, &mut n.lag) } else { None };
    if crate::interp::enabled() && n.fresh {
        n.smooth.frame(at, newest.0, between.as_ref().map(|b| b.1));
    }
    let mut fd = frame_data(built, between.as_ref().map_or(&newest.1, |b| &b.0));
    fd.texture_updates = if std::mem::replace(&mut n.rows_sent, true) { Vec::new() } else { table_updates(built, &n.rows) };
    fd.texture_updates.append(&mut n.updates);
    // a fade: the DAC against the stage's palette
    let sum = |p: &mut dyn Iterator<Item = u8>| p.map(|v| v as u32).sum::<u32>();
    let full = sum(&mut built.pal.iter().flatten().map(|v| v >> 2)).max(1);
    let now = sum(&mut crate::vga::palette().iter().flatten().map(|v| v & 63));
    if now < full {
        crate::vga::set_dim((((full - now) as f64 / full as f64 * 255.0).round() as u32 & !7) as u8);
    }
    if let Err(e) = b.native_frame(&fd).and_then(|_| b.native_view(&fd, 0).map(|_| ())) {
        crate::warn!("rac native: {e}");
        return None;
    }
    n.smooth.draw = n.smooth.draw.max(start.elapsed().as_secs_f64() * 1000.0);
    Some(KEY)
}

/// The picture about to be shown is a native view the renderer has had the scene of: the frames between the steps
/// apply.
pub fn smooth_active() -> bool {
    NATIVE.lock().unwrap().as_ref().is_some_and(|n| n.fresh && !n.failed && n.built.is_some() && !n.history.is_empty())
}

/// The picture has had all its frames: what is shown next is another.
pub fn shown_all() {
    if let Some(n) = NATIVE.lock().unwrap().as_mut() {
        n.fresh = false;
    }
}

/// How smooth the frames are, in the log every ten seconds of driving.
#[derive(Default)]
struct Smooth {
    since: Option<std::time::Instant>,
    /// The last frame's time, its world's step and place after it.
    last: Option<std::time::Instant>,
    step: Option<std::time::Instant>,
    frames: u32,
    steps: u32,
    /// Shown as the newest step stands.
    plain: u32,
    /// Gaps between frames of more than one and a half refreshes at 60 Hz; the longest; the longest draw (ms).
    late: u32,
    longest: f64,
    draw: f64,
}

impl Smooth {
    fn frame(&mut self, at: std::time::Instant, step: std::time::Instant, t: Option<f64>) {
        let gap = self.last.replace(at).map_or(f64::MAX, |l| at.saturating_duration_since(l).as_secs_f64() * 1000.0);
        if gap > 500.0 {
            *self = Smooth { since: Some(at), last: Some(at), step: Some(step), ..Default::default() };
            return;
        }
        self.frames += 1;
        self.steps += (self.step.replace(step) != Some(step)) as u32;
        self.plain += t.is_none() as u32;
        self.late += (gap > 25.0) as u32;
        self.longest = self.longest.max(gap);
        let span = self.since.map_or(0.0, |s| at.saturating_duration_since(s).as_secs_f64());
        if span >= 10.0 {
            let tm = crate::vga::take_timing();
            crate::info!(
                "rac smooth: {:.1} frames a second from {:.1} steps, {} not between steps, {} gaps over 25 ms (longest {:.1} ms), longest draw {:.1} ms, {} refreshes of {:.2} ms missed",
                self.frames as f64 / span,
                self.steps as f64 / span,
                self.plain,
                self.late,
                self.longest,
                self.draw,
                tm.missed,
                tm.slot
            );
            *self = Smooth { since: Some(at), last: Some(at), step: Some(step), ..Default::default() };
        }
    }
}

/// `SR_RAC_CPU` (diagnostics), at every shown stage picture.
pub fn present() {
    static SPEC: std::sync::OnceLock<Option<(std::path::PathBuf, Vec<u64>)>> = std::sync::OnceLock::new();
    let Some((dir, frames)) = SPEC.get_or_init(|| {
        let v = std::env::var("SR_RAC_CPU").ok()?;
        let (dir, list) = v.split_once(',')?;
        Some((dir.into(), list.split(',').filter_map(|f| f.trim().parse().ok()).collect()))
    }) else {
        return;
    };
    let mut g = NATIVE.lock().unwrap();
    let Some(n) = g.as_mut() else { return };
    let number = n.frames;
    if !n.fresh || !frames.contains(&number) {
        return;
    }
    // `SR_RAC_HALF=0.5`: the view that far between the last two steps, not the newest
    static HALF: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    let half = *HALF.get_or_init(|| std::env::var("SR_RAC_HALF").ok()?.parse().ok());
    let steps = n.history.len();
    let made = half.filter(|_| steps > 1).and_then(|t| {
        let (a, b) = (&n.history[steps - 2], &n.history[steps - 1]);
        let gap = (b.0 - a.0).as_secs_f64();
        let made = blend(&a.1, &b.1, t, gap);
        let moved = |x: &FrameState, y: &FrameState| (apart(&x.pos, &y.pos), x.cars.len(), x.puffs.len(), x.fall.len());
        crate::info!("rac native: frame {number}: {t} between steps {:.1} ms apart: {}, moved, cars, puffs, flakes {:?}", gap * 1000.0, made.is_some(), moved(&a.1, &b.1));
        made
    });
    let (Some(b), Some((_, newest)), Some((w, h, px))) = (n.built.as_mut(), n.history.back(), crate::vga::picture()) else { return };
    let fd = frame_data(b, made.as_ref().unwrap_or(newest));
    for u in table_updates(b, &n.rows).into_iter().chain(n.updates.drain(..)) {
        let t = &mut b.scene.textures[u.texture as usize];
        let [_, top, wide, _] = u.rect.unwrap_or([0, 0, t.width, t.height]).map(|v| v as usize);
        let texel = if matches!(t.format, TexFormat::Rgba8) { 4 } else { 1 };
        for (r, row) in u.pixels.chunks_exact(texel * wide).enumerate() {
            let o = texel * (top + r) * t.width as usize;
            t.pixels[o..o + texel * wide].copy_from_slice(row);
        }
    }
    static WIDE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let wide = *WIDE.get_or_init(|| std::env::var("SR_RAC_WIDE").ok().and_then(|v| v.parse().ok()).unwrap_or(0).min(1000));
    let mut view = fd.views[0].clone();
    view.camera.proj.center[0] += wide as f32;
    let across = w as usize + 2 * wide;
    let all = super::hioctane_scene::cpu_render(&b.scene, &fd.meshes, &view, fd.shade.as_deref(), across, h as usize);
    let scene: Vec<u32> = all.chunks_exact(across).flat_map(|r| &r[wide..wide + w as usize]).copied().collect();
    let dac = crate::vga::palette();
    let game: Vec<u32> = px.iter().map(|&i| shown(dac[i as usize].map(|v| v << 2))).collect();
    // (as `vga::compose` and `Backend::lfb_write` place the pieces)
    let (mut mix, mut sides) = (all, Vec::new());
    let split = wide > 0 && super::racrally_hud::split(&px, KEY, &mut sides);
    for moved in [false, true] {
        for (k, &g) in game.iter().enumerate().filter(|&(k, _)| px[k] != KEY && (split && sides[k]) == moved) {
            let (x, y) = (k % w as usize, k / w as usize);
            let reach = if moved { wide.min(super::hioctane_hud::REACH as usize) } else { 0 };
            mix[y * across + if x < w as usize / 2 { wide + x - reach } else { wide + x + reach }] = g;
        }
    }
    let _ = std::fs::create_dir_all(dir);
    for (name, p, w) in [("game", &game, w), ("cpu", &scene, w), ("mix", &mix, across as u32)] {
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        out.extend(p.iter().flat_map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8]));
        let _ = std::fs::write(dir.join(format!("{name}{number}.ppm")), out);
    }
    crate::info!("rac native: pictures of frame {number} written");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A block (number 9: slot 1) of one section: a quad with a mirrored sprite on its second corner.
    fn block() -> Vec<u8> {
        let mut d = vec![0u8; 256];
        let mut w = |o: usize, v: u16| d[o..o + 2].copy_from_slice(&v.to_le_bytes());
        for (o, v) in [(2, 20), (4, 24), (6, 60), (8, 64), (10, 100), (12, 1), (14, 1), (16, 4)] {
            w(o, v);
        }
        w(20, 0);
        w(24, 1); // the section: one quad
        w(40, 512); // the quad's index, in slot 1
        w(42, 1); // one sprite
        for (o, v) in [(44, 1025), (46, 0x8000 | 79), (48, 6)] {
            w(o, v);
        }
        w(60, 0);
        for (o, v) in [(64, 4), (66, 0x3000 | 17), (68, 0), (70, 1), (76, (-2i16) as u16)] {
            w(o, v);
        }
        for k in 0..4 {
            w(82 + 2 * k, 1024 + k as u16);
        }
        for k in 0..4usize {
            d[100 + 12 * k..104 + 12 * k].copy_from_slice(&((k as i32 + 1) << 16).to_le_bytes());
        }
        d
    }

    #[test]
    fn a_block_is_read() {
        let s = parse_block(&block(), 9).unwrap();
        assert_eq!(s.len(), 1);
        let q = s[0].quads[0];
        assert_eq!((q.texture, q.turn), (17, 3));
        assert_eq!(q.corners.map(|c| c[0]), [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(q.normals, [[1.0, 0.0, 0.0], [-2.0, 0.0, 0.0]]);
        assert_eq!(s[0].sprites, [Sprite { foot: [2.0, 0.0, 0.0], id: 79, mirrored: true, height: 3.0 }]);
        // cut short, or read as another slot's: refused, not read past
        assert!(parse_block(&block()[..120], 9).is_none());
        assert!(parse_block(&[], 0).is_none());
    }

    /// A wall 2 high and a wood 20 high on the same corners, as along stage 17 (section 1370).
    fn wall_and_wood() -> Vec<Quad> {
        let quad = |x0: f64, x1: f64, top: f64, flip: bool| {
            let (a, b) = if flip { ([x1, 0.0, 16.0], [x0, 0.0, 0.0]) } else { ([x0, 0.0, 0.0], [x1, 0.0, 16.0]) };
            let up = |c: [f64; 3]| [c[0], -top, c[2]];
            let n = if flip { -1.0 } else { 1.0 };
            Quad { corners: [up(a), up(b), b, a], normals: [[16.0 * n, 0.0, -4.0 * n]; 2], texture: 1, turn: 4, over: 0 }
        };
        // the near sides (wood, wall), another wall across the road, then the far sides (wall, wood)
        vec![quad(0.0, 4.0, 20.0, false), quad(0.0, 4.0, 2.0, false), quad(30.0, 34.0, 2.0, false), quad(0.0, 4.0, 2.0, true), quad(0.0, 4.0, 20.0, true)]
    }

    #[test]
    fn racrally_a_wall_lies_on_its_wood() {
        let mut quads = wall_and_wood();
        lying(&mut quads);
        assert_eq!(quads.iter().map(|q| q.over).collect::<Vec<_>>(), [0, 1, 0, 0, 1]);
        // drawn: the same places on the screen, nearer than the wood wherever the two meet
        let fs = FrameState { pos: [60.0, -3.0, -40.0], ..step(0.0, 0.0, 0.0) };
        let mut w = Builder { fs: &fs, full: None, vertices: Vec::new(), lists: vec![Vec::new()], painted: Vec::new() };
        for q in &mut quads[..2] {
            q.normals = [[0.0; 3]; 2];
            w.quad(q, 0);
        }
        let at = |i: usize| w.vertices[i].pos.map(|v| v as f64 / SCALE);
        for (wood, wall) in [(2, 6), (3, 7)] {
            let (a, b) = (at(wood), at(wall));
            let k = b[0] / a[0];
            assert!((0.98..0.9999).contains(&k), "{k}");
            (0..3).for_each(|i| assert!((b[i] - a[i] * k).abs() < 1e-3));
        }
    }

    #[test]
    fn a_sprite_picture_and_its_keyed_copy() {
        // two rows of 4: `. 5 0 .` and `7 8 9 1`
        let b = [0, 0, 0, 0, 8, 0, 12, 0, 1, 2, 5, 0, 0, 4, 7, 8, 9, 1, 99];
        let (px, end) = sprite_picture(&b, 4, 2).unwrap();
        assert_eq!(px, [0, 5, 0, 0, 7, 8, 9, 1]);
        assert_eq!(end, 18);
        let k = keyed_sprite(&b, 2, end);
        assert_eq!(sprite_picture(&k, 4, 2).unwrap().0, [0, KEY, 0, 0, KEY, KEY, KEY, KEY]);
        assert!(sprite_picture(&b[..15], 4, 2).is_none());
    }

    #[test]
    fn a_car_part_is_read() {
        // one side of four corners on x, y = 0..2, its texture axes the same corners; page 1, rectangle from (10, 20)
        let mut d = vec![0u8; 20];
        let mut put = |at: usize, v: &[u16]| v.iter().enumerate().for_each(|(i, v)| d[at + 2 * i..at + 2 * i + 2].copy_from_slice(&v.to_le_bytes()));
        put(6, &[18, 20, 60]);
        put(14, &[1, 4]);
        put(18, &[0]);
        for v in [4u16, 0x101, 0, 0, 1, 3, 0, 0, 5, 0, 1, 2, 3] {
            d.extend(v.to_le_bytes());
        }
        d.extend([10, 20, 73, 83]);
        d.resize(60, 0);
        for (x, y) in [(0, 0), (2, 0), (2, 2), (0, 2)] {
            [x << 16, y << 16, 0i32].iter().for_each(|v| d.extend(v.to_le_bytes()));
        }
        let page = vec![0u8; 3 << 16];
        let q = &car_part(&d, &page).unwrap()[0];
        assert_eq!((q.corners.len(), q.corners[2], q.normal, q.paint), (4, [2.0, 2.0, 0.0], [0.0, 0.0, 5.0], Paint::Page(1, [10, 20])));
        assert_eq!(q.uv, [[0.0, 0.0], [256.0, 0.0], [256.0, 256.0], [0.0, 256.0]]);
        assert!(car_part(&d[..d.len() - 4], &page).is_none());
    }

    #[test]
    fn shades_by_distance() {
        let fog = Shade { limit: 764.0, cone: 0, lights: [0.0; 4] };
        assert!(fog.red(500.0, 10.0) == fog.red(0.0, 10.0) && fog.red(0.0, 10.0) < fog.red(0.0, 300.0));
        assert_eq!(fog.red(0.0, 5000.0), 255);
        let night = Shade { cone: 1, ..fog };
        assert!(night.red(-50.0, 100.0) == night.red(50.0, 100.0) && night.red(50.0, 100.0) < night.red(0.0, 100.0));
    }

    /// `41568`: 4 x 64 places over the section, those within the density, falling by the clock and wrapping round.
    #[test]
    fn a_section_of_rain() {
        let corners = [[-8.0, 2.0, 20.0], [8.0, 2.0, 20.0], [8.0, 2.0, 16.0], [-8.0, 2.0, 16.0]];
        let mut f = Fall {
            snow: false,
            density: 100,
            clock: 0,
            heights: vec![4 << 16; 256],
            chances: vec![0xffff; 256],
            drift: [vec![0; 256], vec![0; 256]],
            lean: None,
        };
        let run = |f: &Fall| {
            let mut v = Vec::new();
            f.section(0x205, &corners, |_, at, row| v.push((at, row)));
            v
        };
        assert!(run(&f).is_empty());
        // section 5 starts at particle 254: 255 is the second and 1 the fourth of the first row, 64 the third of the next
        (f.chances[5], f.chances[255], f.chances[1], f.chances[64]) = (254, 0x1_0063, 99, 0);
        let v = run(&f);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0], ([-8.0 + 16.0 / 64.0, -2.0, 20.0], 20.0));
        assert_eq!(v[1].0[0], -8.0 + 3.0 * 16.0 / 64.0);
        assert_eq!(v[2], ([-7.5, -2.0, 19.0], 19.0));
        // half a unit a step; below the ground it starts again at the top (32 units)
        f.clock = 3;
        assert_eq!(run(&f)[0].0[1], -0.5);
        f.clock = 10;
        assert_eq!(run(&f)[0].0[1], 2.0 - 31.0);
        f.snow = true;
        assert_eq!(run(&f)[0].0[1], 2.0 - (4.0 - 10.0 / 16.0));
        f.density = 0;
        assert!(run(&f).is_empty());
        f.density = 100;
        let mut behind = 0;
        f.section(5, &corners.map(|c| [c[0], c[1], -c[2]]), |_, _, _| behind += 1);
        assert_eq!(behind, 0);
    }

    /// `3366e`: the car over the dust of its own stretch and of the next one nearer, under what is nearer still.
    #[test]
    fn dust_and_cars_in_the_games_order() {
        let (view, car) = (100, when(100, 105, true, false));
        let dust = |s| when(view, s, false, false);
        let smoke = |s| when(view, s, false, true);
        assert!(dust(105) < car && smoke(105) < car && dust(104) < car && dust(110) < car);
        assert!(smoke(104) > car && dust(103) > car && dust(100) > car);
        // behind the view's section it is the other way round, and that side comes first
        assert!(dust(95) < when(view, 95, true, false) && dust(97) > when(view, 95, true, false));
        assert!(dust(95) < dust(105) && dust(105) < dust(96));
        assert_eq!(when(view, view, true, false), (0, 1));
    }

    /// A step of a drive straight on (z) at `x`: the camera, a car ahead of it, a puff, two flakes.
    fn step(x: f64, turn: f64, age: f64) -> FrameState {
        let (s, c) = turn.sin_cos();
        let rot = [[c, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, c]];
        let one = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let view = |p: [f64; 3]| rot.map(|r| dot(&r, &[p[0], p[1], p[2] - x]));
        FrameState {
            kind: 2,
            pos: [0.0, 0.0, x],
            rot,
            focal: 400.0,
            centre: [320.0, 200.0],
            rect: [0.0, 0.0, 640.0, 400.0],
            section: 5,
            range: 40,
            shade: None,
            curve: None,
            lamps: 3,
            fog: false,
            backdrop: Some(((1023.0 + age).rem_euclid(1024.0), 180.0 + age, 1.0)),
            clear: 0,
            // the car keeps ten ahead of the eye and drifts sideways
            cars: vec![Car { slot: 3, own: false, section_shade: false, kind: 1, section: 5, parts: [[one[0], one[1], one[2], [x, 1.0, 10.0]]; 6], levels: [0; 2], lights: [false; 3], shadow: 4 }],
            puffs: vec![Puff { slot: 7, age, at: [0.0, 1.0, 5.0 + age], height: age, id: 1, colour: DUST, section: 5, smoke: false }],
            fall: vec![
                Flake { id: 1, at: view([0.0, -age, 20.0]), row: 20.0, snow: true, colour: 1, level: 0 },
                Flake { id: 4, at: view([1.0, if age > 2.0 { -30.0 } else { 0.0 }, 20.0]), row: 20.0, snow: true, colour: 1, level: 0 },
            ],
            drops: None,
        }
    }

    fn near(a: &[f64], b: &[f64]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
    }

    #[test]
    fn racrally_a_frame_between_two_steps() {
        let (a, b) = (step(1.0, 0.0, 2.0), step(2.0, 0.1, 3.0));
        let m = blend(&a, &b, 0.5, 0.02).unwrap();
        assert!(near(&m.pos, &[0.0, 0.0, 1.5]));
        assert!(near(&m.rot[0], &step(0.0, 0.05, 0.0).rot[0]) && near(&m.rot[2], &step(0.0, 0.05, 0.0).rot[2]), "{:?}", m.rot);
        // the car: about the new eye; the backdrop past its picture's end
        assert!(near(&m.cars[0].parts[0][3], &[1.5, 1.0, 10.0]), "{:?}", m.cars[0].parts[0][3]);
        assert!(near(&[m.backdrop.unwrap().0.rem_euclid(1024.0), m.backdrop.unwrap().1], &[1.5, 182.5]), "{:?}", m.backdrop);
        assert!(near(&m.puffs[0].at, &[0.0, 1.0, 7.5]) && near(&[m.puffs[0].height], &[2.5]));
        // a flake falls; one back at the top does not cross the view
        let world = |f: &Flake| -> [f64; 3] { std::array::from_fn(|k| m.pos[k] + (0..3).map(|r| m.rot[r][k] * f.at[r]).sum::<f64>()) };
        assert!(near(&world(&m.fall[0]), &[0.0, -2.5, 20.0]), "{:?}", world(&m.fall[0]));
        assert!(near(&world(&m.fall[1]), &[1.0, -30.0, 20.0]), "{:?}", world(&m.fall[1]));
        // the ends are the steps themselves
        for (t, s) in [(0.0, &a), (1.0, &b)] {
            let e = blend(&a, &b, t, 0.02).unwrap();
            assert!(near(&e.pos, &s.pos) && near(&e.rot[0], &s.rot[0]) && near(&e.cars[0].parts[0][3], &s.cars[0].parts[0][3]) && near(&e.fall[0].at, &s.fall[0].at));
        }
    }

    #[test]
    fn racrally_no_frame_between_across_a_cut() {
        let (a, b) = (step(1.0, 0.0, 2.0), step(2.0, 0.1, 3.0));
        let but = |f: &dyn Fn(&mut FrameState)| {
            let mut b = b.clone();
            f(&mut b);
            blend(&a, &b, 0.5, 0.02)
        };
        assert!(but(&|b| b.kind = 0).is_none() && but(&|b| b.pos[2] = 30.0).is_none() && but(&|b| b.focal = 500.0).is_none());
        assert!(but(&|b| b.rot = step(0.0, 1.5, 0.0).rot).is_none());
        // a puff in a place used again waits for its step; a car put elsewhere is there at once
        assert!(but(&|b| b.puffs[0].age = 0.0).unwrap().puffs.is_empty());
        let m = but(&|b| b.cars[0].parts.iter_mut().for_each(|p| p[3] = [50.0, 1.0, 10.0])).unwrap();
        assert!(near(&m.cars[0].parts[0][3], &[50.0, 1.0, 10.5]));
    }

    /// 50 steps a second on displays of several rates (at 60 Hz every sixth refresh falls on a step): the world moves
    /// on evenly.
    #[test]
    fn racrally_frames_move_evenly() {
        use std::time::{Duration, Instant};
        for hz in [60.0, 90.0, 144.0] {
            let t0 = Instant::now();
            let s = |t: f64| t0 + Duration::from_secs_f64(t);
            let (mut history, mut lag) = (History::new(), super::super::hioctane_scene::Lag::default());
            let (mut steps, mut moves, mut last) = (0, Vec::new(), None);
            for frame in 0..(10.0 * hz) as u32 {
                let at = 1.0 + frame as f64 / hz;
                // the step due by the refresh after this one has run (`vga::frame_until`)
                while 0.02 * (steps + 1) as f64 <= at - 1.0 {
                    steps += 1;
                    history.push_back((s(1.0 + 0.02 * steps as f64), step(0.4 * steps as f64, 0.0, steps as f64)));
                    while history.len() > 4 {
                        history.pop_front();
                    }
                }
                let Some((f, _)) = in_between(&history, s(at), &mut lag) else { continue };
                if let Some(l) = last.replace(f.pos[2]) {
                    moves.push((f.pos[2] - l) * 0.05 / (1.0 / hz));
                }
            }
            let settled = &moves[moves.len() / 4..];
            assert!(!settled.is_empty() && settled.iter().all(|m| (m - 1.0).abs() < 0.01), "{hz} Hz: {:?}", settled.iter().fold((9.0f64, 0.0f64), |a, &m| (a.0.min(m), a.1.max(m))));
        }
    }

    /// The game's levels at night with both headlights (`[f7904]` + C00h), 0..=508.
    fn night() -> Vec<u8> {
        let runs = [(0, 16), (1, 15), (224, 14), (240, 13), (248, 12), (252, 11), (254, 10), (256, 8), (257, 6), (258, 4), (259, 2), (260, 0), (264, 1), (272, 2), (276, 3), (280, 4), (284, 5), (288, 6), (296, 7), (304, 8), (312, 9), (320, 10), (328, 11), (336, 12), (368, 13), (400, 14), (432, 15)];
        (0..=508).map(|i| runs.iter().rev().find(|r| r.0 <= i).unwrap().1).collect()
    }

    #[test]
    fn racrally_the_nights_levels_without_steps() {
        let (game, c) = (night(), curve(&night()));
        assert_eq!(c.len(), 512);
        let at = |i: usize| c[(i as f32 / 508.0 * 511.0).round() as usize];
        for i in 0..=508 {
            // (as far from the game's as its own steps go, but for the first, the beam's near edge and its tail)
            let steep = (252..=264).contains(&i);
            assert!((at(i) - game[i] as f32).abs() <= if steep { 2.5 } else { 1.05 }, "{i}: {} for {}", at(i), game[i]);
        }
        assert!(at(262) < 0.8, "the beam as bright as the game's: {}", at(262));
        // no steps: past the beam's near edge a level's change takes several units
        assert!((270..500).all(|i| (at(i + 1) - at(i)).abs() < 0.3));
        // fog from the start on, and one level only
        assert!(curve(&[3; 300]).iter().all(|&l| l == 3.0));
    }

    /// The game's fog as `370ec` leaves it: thinnest to thickest (a step of 1 to 4.98 on the table at `f8a04`).
    #[test]
    fn racrally_the_fog_comes_evenly() {
        let thinnest = [(0, 0), (64, 1), (128, 2), (160, 3), (192, 4), (224, 5), (256, 6), (288, 7), (320, 8), (352, 9), (384, 10), (400, 11), (416, 12), (432, 13), (448, 14), (464, 15), (480, 16)];
        let table: Vec<u8> = (0..1024).map(|d| thinnest.iter().rev().find(|t| t.0 <= d).unwrap().1).collect();
        for (density, reach) in [(0, 480.0), (96, 192.0), (255, 97.0)] {
            let levels = thick_fog(&table, density);
            assert_eq!((levels.len(), fog_reach(&levels)), (1024, Some(reach)));
            // (what it was read from before, `SHADE_LIMIT` and no further: no full fog in it, so the game's wall was shown)
            assert_eq!(fog_reach(&levels[..256 + reach as usize - 4 + 1]), None);
            let (limit, c) = fog_curve(reach);
            let at = |d: f32| {
                let i = (256.0 + d).clamp(0.0, limit) / limit * 511.0;
                let k = (i as usize).min(510);
                c[k] + (c[k + 1] - c[k]) * (i - k as f32)
            };
            // clear at the eye, half fogged where the game is, something still to be seen where the game's ends
            assert!(at(0.0) < 0.3 && (at(0.59 * reach) - 48.0 / 7.0).abs() < 0.2 && (9.5..10.5).contains(&at(reach)), "{density}");
            // ever slower, never all at once: a tenth of the reach takes a twelfth of it at most; no edge at its end
            let steps: Vec<f32> = (0..36).map(|k| at((k + 1) as f32 * 0.1 * reach) - at(k as f32 * 0.1 * reach)).collect();
            assert!(steps.iter().all(|s| (-0.001..1.45).contains(s)) && steps.windows(2).all(|w| w[1] < w[0] + 0.05), "{density}: {steps:?}");
            assert!(at(3.3 * reach) > 15.7 && at(FOG_END * reach) > 15.99 && at(9.0 * reach) == 16.0, "{density}");
        }
        assert_eq!((fog_reach(&[3; 300]), fog_reach(&[16; 300])), (None, None));
        // as far as it lets see; in thick fog the game's 40 sections are enough
        assert_eq!([480.0, 192.0, 97.0].map(fog_range), [105, 42, 22]);
    }

    /// (`fba10`, `fa910`: each colour mixed, then the nearest of the palette's: a stage's black to white.)
    #[test]
    fn racrally_full_colour_is_the_games_mix() {
        let mut fs = step(1.0, 0.0, 2.0);
        fs.shade = Some(Shade { limit: 508.0, cone: 1, lights: [0.0; 4] });
        fs.curve = Some(std::sync::Arc::new((508.0, curve(&night()))));
        let d = full_shade(&fs);
        let colour = |d: &DistanceShade, level: f32| {
            let v = DistanceShade::flat(level);
            d.shaded([0.4, 0.2, 0.1], false, [v[0], v[1], v[2]].map(|c| c as f32 / 255.0), [0.0; 3], [0.0; 3]).map(|c| (c * 1000.0).round() as i32)
        };
        assert_eq!((colour(&d, 0.0), colour(&d, 8.0), colour(&d, 16.0)), ([600, 300, 150], [300, 150, 75], [0, 0, 0]));
        // straight ahead 6 units: the brightest; to the side, and far off: dark; the lights of cars: as they are
        let l = [(0.0, 6.0), (60.0, 6.0), (0.0, 250.0)].map(|(x, z)| d.level_at(x, z));
        assert!(l[0] < 0.8 && l[1] > 14.0 && l[2] > 14.5, "{l:?}");
        assert_eq!(d.shaded([1.0, 0.0, 0.0], true, [0.0; 3], [0.0; 3], [0.0; 3]), [1.0, 0.0, 0.0]);
        // the fog's end is the sky's colour
        (fs.fog, fs.clear) = (true, 0xb6b6b6);
        assert_eq!(colour(&full_shade(&fs), 16.0), [714; 3]);
        // by day nothing by its place, a car under trees still
        (fs.fog, fs.shade) = (false, None);
        let d = full_shade(&fs);
        assert_eq!(d.shaded([0.4, 0.2, 0.1], false, [1.0; 3], [0.0; 3], [0.0; 3]), [0.4, 0.2, 0.1]);
        assert_eq!(colour(&d, 8.0), [300, 150, 75]);
    }

    /// Where the game's fog is complete a car is still to be seen in ours, and it goes when there is nothing left of it.
    #[test]
    fn racrally_cars_go_in_the_fog_not_before_it() {
        for reach in [97.0f32, 192.0, 480.0] {
            let (limit, curve) = fog_curve(reach);
            let f = DistanceShade { cone: 0, lights: [0.0, 0.0, 0.0, 1.0], scale: SCALE as f32, round: 0.0, limit, curve, gain: [224.0 / 256.0, 14.0 / 256.0], far: [0.7; 3], beams: None };
            let rot = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            let lost = |reaches: f32| lost_in_fog(&f, &rot, &[3.0, 0.0, (reach * reaches) as f64]);
            assert!(!lost(0.1) && !lost(1.0) && !lost(2.5), "{reach}");
            assert!(lost(FOG_END) && lost(FOG_END + 1.0), "{reach}");
        }
        // by day there is no fog to be lost in
        let day = DistanceShade { cone: 3, limit: 1.0, curve: vec![0.0; 512], ..full_shade(&step(0.0, 0.0, 1.0)) };
        assert!(!lost_in_fog(&day, &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], &[0.0, 0.0, 9000.0]));
    }

    /// Two beams from the front of the car as it stands, one lamp lost at a time.
    #[test]
    fn racrally_headlights_as_beams() {
        let mut fs = step(1.0, 0.0, 2.0);
        fs.rot = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        fs.shade = Some(Shade { limit: 508.0, cone: 1, lights: [0.0; 4] });
        // a car 15 ahead, its model's z to the back; the wheels a little under it
        let body = |x: f64, y: f64, z: f64| [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [x, y, z]];
        fs.cars[0].own = true;
        fs.cars[0].parts = [body(0.0, 3.0, 15.0), body(0.0, 4.0, 15.0), body(-1.5, 3.5, 17.5), body(1.5, 3.5, 17.5), body(-1.5, 3.5, 12.5), body(1.5, 3.5, 12.5)];
        let at = |fs: &FrameState, p: [f32; 3]| beams(fs).unwrap().gain(p, [0.0, 1.0, 0.0])[1];
        let b = beams(&fs).unwrap();
        assert!((b.at[2] - 18.9).abs() < 1e-4 && (b.at[1] - 3.0).abs() < 1e-4 && b.ahead == [0.0, 0.0, 1.0] && b.aside == [1.0, 0.0, 0.0] && b.up == [0.0, -1.0, 0.0], "{b:?}");
        // the same left and right; brightest ahead; dark behind and far off
        let (left, right) = ([-8.0, 4.0, 40.0], [8.0, 4.0, 40.0]);
        assert!((at(&fs, left) - at(&fs, right)).abs() < 1e-5);
        assert!(at(&fs, [0.0, 4.0, 40.0]) > 1.0 && at(&fs, [0.0, 4.0, 5.0]) < 0.3 && at(&fs, [0.0, 4.0, 400.0]) < 0.15);
        // darker with each step of damage, the right lamp the last
        let mut last = f32::MAX;
        for lamps in [3, 2, 1, 0] {
            fs.lamps = lamps;
            let g = at(&fs, [0.0, 4.0, 40.0]);
            assert!(g < last * 0.9, "{lamps}: {g}");
            last = g;
            assert_eq!(at(&fs, right) > at(&fs, left) + 0.01, lamps == 1 || lamps == 2);
        }
        // not in fog, nor by day
        fs.fog = true;
        assert!(beams(&fs).is_none());
        (fs.fog, fs.shade) = (false, None);
        assert!(beams(&fs).is_none());
    }
}
