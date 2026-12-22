//! Hi-Octane's race HUD spread out in a widescreen view: which side each of its pixels follows.
//!
//! The game draws its HUD into the 640x480 back buffer after the 3D view, every piece (frames, digits, bars, the
//! map) as a packed sprite (a row: n > 0 and n pixels, n < 0 skip -n, 0 end of the row), at places from its tables:
//! * `5cee9` (through `5ce9c` at 640x480): esi the rows, dl x dh the size, ebx, ecx the place;
//! * `1df00(x, y, sprite)`: the same blended with the picture (a gauge while it flickers, noise, the reticle).
//! The call says which piece it is (`side_of`: `16640` the HUD's sites, `3cfd0` the map). The shield frame, the race
//! position and the lap time follow the left edge; the weapon frame, the kills and the map the right; everything
//! else (the energy bar, weapons, laps, messages, the reticle on its target) stays in the middle. `split` then
//! takes the pixels that follow a side out of the picture for a layer of their own (`vga::compose`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::Machine;
use crate::cpu::HookFrame;
use crate::hooks::HookResult;
use crate::mem;

const SPRITE: u32 = 0x5cee9;
const BLENDED: u32 = 0x1df00;
/// Bit 0: two views on one screen (its HUDs stay as they are).
const TWO_VIEWS: u32 = 0xb92f6;
const W: i32 = 640;
const H: i32 = 480;
/// The colour of a blended pixel: not known.
const ANY: u16 = 256;
/// Around the map's sprites: its cars' dots.
const MAP_MARGIN: i32 = 6;
/// Game pixels an element moves outwards at most: a 21:9 view's sides (2560x1080, 3440x1440). On wider ones the
/// HUD stays that wide.
pub const REACH: f32 = 260.0;

const LEFT: u8 = 1;
const RIGHT: u8 = 2;
/// A sprite's that stays in the middle, on the map's area too (a message reaches it on tracks with a wide map).
const MIDDLE: u8 = 3;

static SPREAD: AtomicBool = AtomicBool::new(true);

/// The HUD setting: spread out to the view's sides, or in the middle as in 1995.
pub fn set_spread(on: bool) {
    SPREAD.store(on, Ordering::Relaxed);
}

pub(super) fn spread() -> bool {
    SPREAD.load(Ordering::Relaxed)
}

/// The side a piece follows, by its call's return address (link addresses).
fn side_of(caller: u32) -> u8 {
    match caller {
        // the shield frame (and blended), the race position, the lap times' digits
        0x18638 | 0x18663 | 0x189ff | 0x19583 | 0x1967a | 0x1999c | 0x19a86 => LEFT,
        // the weapon frame (and blended), its red bar, the kills
        0x18734 | 0x1875f | 0x1884b | 0x18be0 => RIGHT,
        _ if is_map(caller) => RIGHT,
        _ => MIDDLE,
    }
}

/// `3cfd0`: the map, a set of sprites by track, and its marks.
fn is_map(caller: u32) -> bool {
    (0x3cfd0..0x3d8c0).contains(&caller)
}

struct Hud {
    /// The side of each pixel (0: no sprite's), and the colour its sprite gave it.
    side: Vec<u8>,
    colour: Vec<u16>,
    /// The map's place: x0, y0, x1, y1.
    map: Option<[i32; 4]>,
    /// This view has a HUD to spread.
    on: bool,
    /// (survey) callers and places.
    log: Option<Vec<String>>,
}

static HUD: Mutex<Option<Hud>> = Mutex::new(None);

impl Hud {
    fn new() -> Hud {
        let n = (W * H) as usize;
        Hud { side: vec![0; n], colour: vec![ANY; n], map: None, on: false, log: None }
    }

    fn begin(&mut self) {
        self.side.fill(0);
        self.map = None;
        self.on = true;
        if let Some(l) = &mut self.log {
            l.clear();
        }
    }

    /// A sprite of `size` at `at`: its rows from `next`, byte by byte.
    fn sprite(&mut self, caller: u32, at: (i32, i32), size: (i32, i32), blended: bool, mut next: impl FnMut() -> u8) {
        let side = side_of(caller);
        if let Some(l) = &mut self.log {
            l.push(format!("{caller:x} {at:?} {size:?} blended {blended} side {side}"));
        }
        if blended && side == MIDDLE {
            // over what is there (noise): it goes where that goes
            self.blend_middle(at, size, next);
            return;
        }
        if is_map(caller) {
            let m = [at.0 - MAP_MARGIN, at.1 - MAP_MARGIN, at.0 + size.0 + MAP_MARGIN, at.1 + size.1 + MAP_MARGIN];
            self.map = Some(self.map.map_or(m, |o| [o[0].min(m[0]), o[1].min(m[1]), o[2].max(m[2]), o[3].max(m[3])]));
        }
        pixels(at, size, &mut next, |k, c| {
            self.side[k] = side;
            self.colour[k] = if blended { ANY } else { c as u16 };
        });
    }

    fn blend_middle(&mut self, at: (i32, i32), size: (i32, i32), mut next: impl FnMut() -> u8) {
        pixels(at, size, &mut next, |k, _| {
            self.colour[k] = ANY;
            if self.side[k] == 0 {
                self.side[k] = MIDDLE;
            }
        });
    }

    /// Marks in `out` the pixels of the picture that follow a side; false: none.
    fn split(&self, picture: &[u8], key: u8, out: &mut Vec<bool>) -> bool {
        out.clear();
        if !self.on || picture.len() != self.side.len() {
            return false;
        }
        // (a pixel painted over since is no longer its sprite's)
        let holds = |k: usize| self.colour[k] == ANY || self.colour[k] == picture[k] as u16;
        out.extend((0..picture.len()).map(|k| picture[k] != key && matches!(self.side[k], LEFT | RIGHT) && holds(k)));
        // the map with the dots drawn on it
        if let Some([x0, y0, x1, y1]) = self.map {
            for y in y0.max(0)..y1.min(H) {
                for x in x0.max(W / 2)..x1.min(W) {
                    let k = (y * W + x) as usize;
                    out[k] = picture[k] != key && !(self.side[k] == MIDDLE && holds(k));
                }
            }
        }
        out.iter().any(|&o| o)
    }
}

/// The pixels a packed sprite sets on the screen: index and colour.
fn pixels(at: (i32, i32), size: (i32, i32), next: &mut impl FnMut() -> u8, mut put: impl FnMut(usize, u8)) {
    for y in at.1..at.1 + size.1 {
        let mut x = at.0;
        // (a row is never longer than its bytes could be: a stray pointer ends here)
        for _ in 0..512 {
            let n = next() as i8 as i32;
            if n == 0 {
                break;
            }
            if n < 0 {
                x -= n;
                continue;
            }
            for _ in 0..n {
                let c = next();
                if (0..W).contains(&x) && (0..H).contains(&y) {
                    put((y * W + x) as usize, c);
                }
                x += 1;
            }
        }
    }
}

pub fn install(m: &mut Machine) -> Result<(), String> {
    m.install_observer("hio hud: a sprite (the side it follows)", SPRITE, sprite)?;
    m.install_observer("hio hud: a blended sprite (the side it follows)", BLENDED, blended)
}

/// A race view starts (its HUD follows).
pub fn begin(m: &Machine) {
    let two = unsafe { mem::rd8(m.img.link(TWO_VIEWS)) } & 1 != 0;
    let mut g = HUD.lock().unwrap();
    let h = g.get_or_insert_with(Hud::new);
    if std::env::var_os("SR_HIO_CPU").is_some() && h.log.is_none() {
        h.log = Some(Vec::new());
    }
    h.begin();
    h.on = !two;
}

/// A code address as in the program's listing.
fn in_listing(m: &Machine, at: u32) -> u32 {
    at.wrapping_sub(m.img.link(SPRITE)).wrapping_add(SPRITE)
}

/// The game's bytes from `at` on.
fn bytes(mut at: u32) -> impl FnMut() -> u8 {
    move || {
        let b = unsafe { mem::rd8(at) };
        at += 1;
        b
    }
}

fn sprite(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    if let Some(h) = HUD.lock().unwrap().as_mut().filter(|h| h.on) {
        // (`5ce9c`'s frame)
        let caller = in_listing(m, unsafe { mem::rd32(f.ebp + 4) });
        h.sprite(caller, (f.ebx as i32, f.ecx as i32), ((f.edx & 255) as i32, (f.edx >> 8 & 255) as i32), false, bytes(f.esi));
    }
    HookResult::Resume(tramp)
}

fn blended(m: &mut Machine, f: &mut HookFrame, tramp: u32) -> HookResult {
    if let Some(h) = HUD.lock().unwrap().as_mut().filter(|h| h.on) {
        let caller = in_listing(m, f.stack(0));
        let (x, y, s) = (f.stack(1) as i16 as i32, f.stack(2) as i16 as i32, f.stack(3));
        let (w, n) = unsafe { (mem::rd8(s + 4) as i32, mem::rd8(s + 5) as i32) };
        // (the game leaves out one that is not whole on the screen)
        if x >= 0 && y >= 0 && x + w <= W && y + n <= H {
            h.sprite(caller, (x, y), (w, n), true, bytes(unsafe { mem::rd32(s) }));
        }
    }
    HookResult::Resume(tramp)
}

/// The race picture's pixels that follow the view's sides, marked in `out` (its left half's to the left, its right
/// half's to the right); false: the picture stays whole.
pub fn split(picture: &[u8], key: u8, out: &mut Vec<bool>) -> bool {
    spread() && HUD.lock().unwrap().as_ref().is_some_and(|h| h.split(picture, key, out))
}

/// (`SR_HIO_NATIVE=skip` with `SR_HIO_CPU=DIR,FRAME,...`) the HUD alone, what follows a side in it, and its sprites.
pub fn dump(dir: &std::path::Path, shown: u64, key: u8) {
    let Some((w, h, px)) = crate::vga::picture() else { return };
    let dac = crate::vga::palette();
    let mut side = Vec::new();
    let any = split(&px, key, &mut side);
    let head = format!("P6\n{w} {h}\n255\n").into_bytes();
    let (mut pic, mut sides) = (head.clone(), head);
    for (k, &p) in px.iter().enumerate() {
        pic.extend(if p == key { [255, 0, 255] } else { dac[p as usize].map(|v| v << 2) });
        sides.extend(match (p == key, any && side[k]) {
            (true, _) => [0, 0, 0],
            (_, true) => [0, 200, 0],
            _ => [255, 0, 0],
        });
    }
    let _ = std::fs::write(dir.join(format!("pic{shown}.ppm")), pic);
    if let Some(l) = HUD.lock().unwrap().as_ref().and_then(|h| h.log.as_ref()) {
        let _ = std::fs::write(dir.join(format!("hud{shown}.txt")), l.join("\n"));
    }
    let _ = std::fs::write(dir.join(format!("hud{shown}.ppm")), sides);
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: u8 = 1;
    const POSITION: u32 = 0x189ff;
    const KILLS: u32 = 0x18be0;
    const ENERGY: u32 = 0x182be;
    const MAP: u32 = 0x3d0fd;
    const NOISE: u32 = 0x1682c;

    /// A view, its picture, and a 4x2 sprite (a gap in its first row) drawn into both.
    struct Screen(Hud, Vec<u8>);

    impl Screen {
        fn new() -> Screen {
            let mut h = Hud::new();
            h.begin();
            Screen(h, vec![KEY; (W * H) as usize])
        }
        fn draw(&mut self, caller: u32, x: i32, y: i32, c: u8, blended: bool) {
            let rows = [1, c, 0xfe, 1, c, 0, 4, c, c, c, c, 0];
            let mut i = rows.iter();
            self.0.sprite(caller, (x, y), (4, 2), blended, || *i.next().unwrap());
            let mut i = rows.iter();
            let px = &mut self.1;
            pixels((x, y), (4, 2), &mut || *i.next().unwrap(), |k, c| px[k] = c);
        }
        fn moved(&self) -> Vec<(i32, i32)> {
            let mut out = Vec::new();
            self.0.split(&self.1, KEY, &mut out);
            out.iter().enumerate().filter(|(_, o)| **o).map(|(k, _)| (k as i32 % W, k as i32 / W)).collect()
        }
    }

    #[test]
    fn pieces_follow_their_sides_pixel_by_pixel() {
        let mut s = Screen::new();
        s.draw(ENERGY, 100, 10, 7, false);
        assert!(s.moved().is_empty());
        s.draw(POSITION, 10, 50, 7, false);
        assert_eq!(s.moved(), [(10, 50), (13, 50), (10, 51), (11, 51), (12, 51), (13, 51)]);
        // the middle's bar drawn over it stays in the middle, and a frame over the bar goes
        s.draw(ENERGY, 10, 51, 9, false);
        assert_eq!(s.moved(), [(10, 50), (13, 50), (11, 51), (12, 51)]);
        s.draw(KILLS, 600, 50, 7, false);
        assert_eq!(s.moved().len(), 10);
        // off the screen's edge
        s.draw(KILLS, 638, 479, 7, false);
        assert_eq!(s.moved().len(), 11);
    }

    #[test]
    fn what_is_drawn_over_a_piece() {
        let mut s = Screen::new();
        s.draw(POSITION, 10, 50, 7, false);
        // a line of the reticle, a message's box: not a sprite, in the middle
        s.1[(51 * W + 11) as usize] = 9;
        assert_eq!(s.moved().len(), 5);
        // noise blended with it: with it
        s.draw(NOISE, 10, 50, 8, true);
        assert_eq!(s.moved().len(), 6);
        // the map's dots, on it or just beside it
        s.draw(MAP, 600, 400, 7, false);
        s.1[(400 * W + 601) as usize] = 9;
        s.1[(399 * W + 599) as usize] = 9;
        assert_eq!(s.moved().len(), 6 + 6 + 2);
    }

    /// A wide map's area reaches the message line: its hazard stripe stays in the middle, the map's dots do not.
    #[test]
    fn a_message_within_the_maps_area() {
        const STRIPE: u32 = 0x151e9;
        let mut s = Screen::new();
        s.draw(MAP, 600, 400, 7, false);
        s.draw(STRIPE, 597, 398, 9, false);
        s.1[(402 * W + 602) as usize] = 9;
        let moved = s.moved();
        assert!(!moved.iter().any(|p| p.1 < 400), "{moved:?}");
        assert_eq!(moved.len(), 6 + 1);
    }

    #[test]
    fn the_next_view_starts_afresh() {
        let mut s = Screen::new();
        s.draw(POSITION, 10, 50, 7, false);
        s.draw(MAP, 600, 400, 7, false);
        s.0.begin();
        assert!(s.moved().is_empty());
        s.0.on = false;
        s.draw(POSITION, 10, 50, 7, false);
        assert!(s.moved().is_empty(), "two views on one screen");
    }
}
