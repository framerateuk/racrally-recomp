//! Stage 3 survey diagnostic (Hi-Octane): `SR_HIO_DUMP=DIR,FRAME[,FRAME...]` writes the game's memory at those shown
//! frames (counted from the start) into `DIR/fFRAME/`: each LE object as `obj<n>_<link base>.bin`, each DPMI block
//! as `dpmi_<address>.bin`, and `map.txt` (kind, loaded address, link base, size), for the offline search of the
//! level grid, camera and objects (`tools/hioctane/`).

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::Machine;
use crate::mem;

static FRAME: AtomicU64 = AtomicU64::new(0);

pub fn frame(m: &Machine) {
    frame_with(m, &[]);
}

/// The same with more memory (address, size), as `mem_<address>.bin`.
pub fn frame_with(m: &Machine, extra: &[(u32, u32)]) {
    let n = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
    static SPEC: std::sync::OnceLock<Option<(String, Vec<u64>)>> = std::sync::OnceLock::new();
    let Some((dir, frames)) = SPEC.get_or_init(|| {
        let v = std::env::var("SR_HIO_DUMP").ok()?;
        let mut it = v.split(',');
        let dir = it.next()?.to_string();
        Some((dir, it.filter_map(|f| f.trim().parse().ok()).collect()))
    }) else {
        return;
    };
    if !frames.contains(&n) {
        return;
    }
    let out = std::path::Path::new(dir).join(format!("f{n}"));
    let _ = std::fs::create_dir_all(&out);
    let mut map = String::new();
    for o in &m.img.objects {
        let bytes = unsafe { mem::slice(o.addr, o.size) };
        let _ = std::fs::write(out.join(format!("obj{}_{:x}.bin", o.number, o.link_base)), bytes);
        let _ = writeln!(map, "obj{} {:#x} {:#x} {:#x}", o.number, o.addr, o.link_base, o.size);
    }
    for &(base, size) in extra {
        let _ = std::fs::write(out.join(format!("mem_{base:08x}.bin")), unsafe { mem::slice(base, size) });
        let _ = writeln!(map, "mem {base:#x} 0 {size:#x}");
    }
    for (base, size) in m.dpmi.regions() {
        if !mem::readable(base, size.min(4096)) {
            continue;
        }
        let bytes = unsafe { mem::slice(base, size) };
        let _ = std::fs::write(out.join(format!("dpmi_{base:08x}.bin")), bytes);
        let _ = writeln!(map, "dpmi {base:#x} 0 {size:#x}");
    }
    let _ = std::fs::write(out.join("map.txt"), map);
    crate::info!("survey: memory of frame {n} written to {}", out.display());
}
