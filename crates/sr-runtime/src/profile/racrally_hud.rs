//! RAC Rally's instruments spread out in a widescreen view: which side each pixel of them follows.
//!
//! The game draws them over the main view at fixed places of the 640x480 picture (`40e22` the panels at the top, by the
//! kind of race `[8be08]`; `367cb` the rev counter; `40406` the mirror). Under the native view everything else there is
//! the key, so a place is enough to tell the pieces apart: the speed, gear and rev counter follow the left edge, the
//! mirror and the panels in the right corner the right one; the progress bar, messages and directions stay in the
//! middle. In the car the dashboard fills the picture and its instruments stay with it.

use std::sync::atomic::{AtomicU32, Ordering};

const W: usize = 640;
const H: usize = 480;

/// x0, y0, x1, y1 (the ends not in it).
type Area = [usize; 4];

const SPEED_AND_GEAR: Area = [16, 8, 164, 35];
const REVS: Area = [16, 345, 145, 474];
const MIRROR: Area = [468, 64, 624, 116];
/// The stage's time and the countdown; the countdown or time alone; the place (a race against others: its three times
/// before it stay in the middle).
const TIMES: Area = [332, 8, 624, 35];
const TIME: Area = [483, 8, 624, 35];
const PLACE: Area = [555, 8, 624, 35];

/// The areas of the current picture: 0 none, else 1 + the kind of race.
static LAYOUT: AtomicU32 = AtomicU32::new(0);

fn areas(layout: u32) -> &'static [Area] {
    match layout {
        0 => &[],
        2 => &[SPEED_AND_GEAR, REVS, MIRROR, TIMES],
        4 => &[SPEED_AND_GEAR, REVS, MIRROR, TIME],
        _ => &[SPEED_AND_GEAR, REVS, MIRROR, PLACE],
    }
}

/// A main view is drawn: the kind of race `[8be08]`, or None for a view whose instruments stay where they are.
pub fn view(race: Option<u32>) {
    LAYOUT.store(race.map_or(0, |r| r.min(3) + 1), Ordering::Relaxed);
}

/// `vga::Sides`.
pub fn split(picture: &[u8], key: u8, out: &mut Vec<bool>) -> bool {
    super::hioctane_hud::spread() && mark(areas(LAYOUT.load(Ordering::Relaxed)), picture, key, out)
}

fn mark(areas: &[Area], picture: &[u8], key: u8, out: &mut Vec<bool>) -> bool {
    out.clear();
    if areas.is_empty() || picture.len() != W * H {
        return false;
    }
    out.resize(W * H, false);
    let mut any = false;
    for &[x0, y0, x1, y1] in areas {
        for k in (y0..y1).flat_map(|y| y * W + x0..y * W + x1) {
            out[k] = picture[k] != key;
            any |= out[k];
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: u8 = 151;

    fn moved(layout: u32, drawn: &[(usize, usize)]) -> Vec<(usize, usize)> {
        let mut px = vec![KEY; W * H];
        drawn.iter().for_each(|&(x, y)| px[y * W + x] = 7);
        let mut out = Vec::new();
        let any = mark(areas(layout), &px, KEY, &mut out);
        let v: Vec<_> = out.iter().enumerate().filter(|o| *o.1).map(|(k, _)| (k % W, k / W)).collect();
        assert_eq!(any, !v.is_empty());
        v
    }

    #[test]
    fn the_instruments_follow_their_sides() {
        let corners = [(16, 8), (163, 34), (144, 473), (468, 64), (623, 115), (623, 34)];
        // the progress bar, a message, a direction, the road
        let middle = [(16, 38), (623, 50), (320, 80), (450, 80), (320, 300), (145, 400)];
        for layout in 1..=4 {
            let mut v = moved(layout, &[&corners[..], &middle[..]].concat());
            v.sort();
            let mut c = corners;
            c.sort();
            assert_eq!(v, c, "{layout}");
        }
        assert!(moved(0, &corners).is_empty(), "in the car");
        assert!(moved(2, &[]).is_empty());
    }

    #[test]
    fn the_times_of_each_kind_of_race() {
        let times = [(209, 20), (332, 20), (400, 20), (483, 20), (555, 20)];
        assert_eq!(moved(1, &times), times[4..]);
        assert_eq!(moved(2, &times), times[1..]);
        assert_eq!(moved(4, &times), times[3..]);
    }

    /// `vga` sends the left half left and the right half right.
    #[test]
    fn no_area_crosses_the_middle() {
        assert!((0..5).flat_map(areas).all(|a| (a[2] <= W / 2 || a[0] >= W / 2) && a[2] <= W && a[3] <= H));
    }
}
