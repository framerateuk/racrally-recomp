//! Network Q RAC Rally Championship put in place from the player's CD image, as its INSTALL.EXE's full installation
//! does: the CD's files copied into `RALLYC\` beside the program. The two files that program writes itself are made
//! by `prepare_racrally` (main.rs, `VAR\RALLYC.ZOG`) and by the game's own defaults (`racrally::settings_file`).

use sr_runtime::log::{self, Level};
use std::path::{Path, PathBuf};

/// On the CD, but not part of the installed game (INSTALL.EXE leaves them out).
fn left_out(path: &str) -> bool {
    let p = path.to_ascii_uppercase();
    ["AUTORUN", "FILES\\EDIT"].iter().any(|d| p == *d || p.starts_with(&format!("{d}\\")))
        || ["AUTORUN.INF", "INSTALL.EXE", "68060", "FILES\\GFX\\INSTBKDP.GFX", "FILES\\GFX\\INSTBKDP.PAL"].contains(&p.as_str())
}

/// Whether `disc` is the game's CD; Err: it is, but of a version the runtime does not know.
fn is_cd(disc: &sr_disc::Disc) -> Result<bool, String> {
    let Ok(fs) = disc.filesystem() else { return Ok(false) };
    let (Ok(Some(exe)), Ok(Some(_))) = (fs.lookup("RAL.EXE"), fs.lookup("FILES\\COURSES")) else { return Ok(false) };
    let hash = sr_disc::sha256::hex(&sr_disc::sha256::sha256(&fs.read_file(&exe).map_err(|e| format!("RAL.EXE: {e}"))?));
    match sr_runtime::profile::find(&hash) {
        Some(_) => Ok(true),
        None => Err(format!("its RAL.EXE is a version of the game this program does not know (sha256 {hash})")),
    }
}

/// The game's CD image (`.cue` with its `.bin`, `.iso`, `.mds`) in one of `dirs`, a cue sheet first (it has the
/// music). Other games' images are passed over. Err: only images that cannot be used, and why.
pub fn find_cd(dirs: &[PathBuf]) -> Result<Option<PathBuf>, String> {
    let mut problem = None;
    let mut images: Vec<PathBuf> = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().and_then(|x| x.to_str()).is_some_and(|x| ["cue", "iso", "mds"].contains(&x.to_ascii_lowercase().as_str())))
        .collect();
    images.sort_by_key(|p| (p.extension().is_some_and(|x| x.eq_ignore_ascii_case("iso")), p.clone()));
    for image in images {
        match sr_disc::Disc::open(&image).map_err(|e| e.to_string()).and_then(|d| is_cd(&d)) {
            Ok(true) => return Ok(Some(image)),
            Ok(false) => log::write(Level::Info, format_args!("RAC Rally: {} is not the game's CD", image.display())),
            Err(e) => {
                log::write(Level::Warn, format_args!("RAC Rally: {}: {e}", image.display()));
                problem.get_or_insert(format!("{}: {e}", image.display()));
            }
        }
    }
    problem.map_or(Ok(None), Err)
}

/// Copy the game from its CD `image` into `game`. Files already there with the CD's size stay as they are. The
/// program, RAL.EXE, comes last: a copy that was interrupted is not taken for the game, and goes on the next time.
pub fn install(image: &Path, game: &Path) -> Result<(), String> {
    log::write(Level::Info, format_args!("RAC Rally: installing from the CD image {} into {}", image.display(), game.display()));
    let start = std::time::Instant::now();
    let failed = |p: &Path, e: &dyn std::fmt::Display| format!("{}: {e}", p.display());
    let disc = sr_disc::Disc::open(image).map_err(|e| failed(image, &e))?;
    let fs = disc.filesystem().map_err(|e| failed(image, &e))?;
    let mut files = Vec::new();
    fs.walk(|path, e| {
        if !e.is_dir && !left_out(path) {
            files.push((path.to_string(), e.clone()));
        }
    })
    .map_err(|e| failed(image, &e))?;
    files.sort_by_key(|f| f.0.eq_ignore_ascii_case("RAL.EXE"));
    let mut count = 0;
    for (path, e) in &files {
        let to = game.join(path.replace('\\', "/"));
        if std::fs::metadata(&to).is_ok_and(|m| m.is_file() && m.len() == e.size as u64) {
            continue;
        }
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir).map_err(|e| failed(dir, &e))?;
        }
        let data = fs.read_file(e).map_err(|e| format!("{}: {path}: {e}", image.display()))?;
        // under another name until it is all there
        let part = to.with_file_name("COPYING.TMP");
        std::fs::write(&part, data).and_then(|()| std::fs::rename(&part, &to)).map_err(|e| failed(&to, &e))?;
        count += 1;
    }
    log::write(Level::Info, format_args!("RAC Rally: {count} of {} files copied in {:.1} s", files.len(), start.elapsed().as_secs_f32()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_left_out() {
        for p in ["AUTORUN\\AUTORAL.EXE", "autorun.inf", "INSTALL.EXE", "FILES\\EDIT\\EDITORC", "FILES\\GFX\\INSTBKDP.PAL"] {
            assert!(left_out(p), "{p}");
        }
        for p in ["RAL.EXE", "FILES\\COURSES\\CRS00DAT", "FILES\\GFX\\RETIRE.PAL", "FILES\\EDITS", "MSS\\SB16.DIG"] {
            assert!(!left_out(p), "{p}");
        }
    }

    #[test]
    fn no_image_no_cd() {
        let d = std::env::temp_dir().join(format!("rac_install_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(find_cd(&[d.clone(), d.join("missing")]), Ok(None));
        // something that is no disc image: said, not used
        std::fs::write(d.join("a.iso"), b"not a disc").unwrap();
        assert!(!matches!(find_cd(&[d.clone()]), Ok(Some(_))));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
