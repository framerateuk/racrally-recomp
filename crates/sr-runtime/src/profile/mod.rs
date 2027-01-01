//! Knowledge about specific original executables.
//!
//! A profile is selected by the SHA-256 of the executable and installs the hooks that
//! replace hardware-facing library code. Every hook re-checks the original bytes at its
//! address before patching, so a wrong profile can never patch the wrong code.

pub mod hioctane;
mod hioctane_intro;
pub mod hioctane_hud;
pub mod hioctane_scene;
mod hioctane_sprites;
mod hioctane_survey;
pub mod racrally;
mod racrally_rumble;
pub mod racrally_hud;
pub mod racrally_scene;
mod racrally_sound;
mod s2_3dfx;
mod s2_soft;
mod screamer;
mod strt3fx;

use crate::Machine;

pub struct Profile {
    pub name: &'static str,
    pub sha256: &'static str,
    pub install: fn(&mut Machine) -> Result<(), String>,
}

pub static PROFILES: &[Profile] = &[
    Profile {
        // the same file on the Italian and the English CD (docs/re/english.md)
        name: "Screamer Rally, Italian / English CD, 3dfx Glide build (START0\\STRT3FX.EXE)",
        sha256: "9eac6e12ab309389bdda019cfa695bfbbc791fbda1a4634464a444fce35165d1",
        install: strt3fx::install,
    },
    Profile {
        // the DOS release installed without its CD: the CD's file with 7 bytes changed (the
        // CD check at 39c98 returns 0; the code check at 3a290 copies the expected bytes
        // instead of comparing them), neither touched by a hook (docs/re/strt3fx.md)
        name: "Screamer Rally, DOS release without the CD, 3dfx Glide build (STRT3FX.EXE)",
        sha256: "f7ae60e0325995826c60c7e4df2a181a748378ec49ed45ddb5a3749a2256eccb",
        install: strt3fx::install,
    },
    Profile {
        // Screamer 2's 3dfx patch that loads GLIDE2X.OVL (1,055,262 bytes), installed in the game's folder
        name: "Screamer 2, 3dfx Glide patch (S2_3DFX.EXE)",
        sha256: "e6c24c84650938f2baee5f4b571baa45bb09a93ba12dd24e3e1d2cefd9b6f3ec",
        install: s2_3dfx::install,
    },
    Profile {
        // Screamer 2's software programs (the game draws its own pixels; `crate::vga`), from the CD
        name: "Screamer 2 CD, software, low resolution (STARTL.EXE)",
        sha256: "2aea9cddc9f4e0acf25e18fb18929c2f43392a38b40ea2fa3592c9a1126674eb",
        install: s2_soft::install_cd_startl,
    },
    Profile {
        name: "Screamer 2 CD, software, high resolution (STARTH.EXE)",
        sha256: "3e61526a54e5a507c010e5ab5c59e77599cc60d8959fa49cdf9892b09daf8e38",
        install: s2_soft::install_cd_starth,
    },
    Profile {
        // GOG's release has a later build of both
        name: "Screamer 2 GOG, software, low resolution (STARTL.EXE)",
        sha256: "78a78edbc92196647d6bb3980bf842d42e68a25405fb78098072958d60e66f0a",
        install: s2_soft::install_gog_startl,
    },
    Profile {
        name: "Screamer 2 GOG, software, high resolution (STARTH.EXE)",
        sha256: "91a49f26c7b5a26bc84552126ed337dfa733b81c61ec4ad4195d205809a2f400",
        install: s2_soft::install_gog_starth,
    },
    Profile {
        // Screamer (1995), installed from its CD (games/windows/Screamer Recomp); software only, no 3dfx version
        name: "Screamer, software, low resolution (STARTL.EXE)",
        sha256: "ad20fa3919ecf86da5931e2e0e495d4043f6be8c44e57299114528d87ee27ec7",
        install: screamer::install_startl,
    },
    Profile {
        name: "Screamer, software, high resolution (STARTH.EXE)",
        sha256: "1246afc95463f96598d5fee764fc99c847b6d3e0bf8ca2268bd362c664bb28a3",
        install: screamer::install_starth,
    },
    Profile {
        // Hi-Octane (Bullfrog, 1995), the Revised Edition's program (EXEC\HIOCTANE.EXE, 23 Oct 1995), unpatched;
        // software-drawn, Miles AIL 3 sound (games/windows/Hi Octane Recomp)
        name: "Hi-Octane, Revised Edition (HIOCTANE.EXE)",
        sha256: "caf73b8023b677b1f89103a907e8386c459ee4d83899ef8d1bec040066a1ce5c",
        install: hioctane::install,
    },
    Profile {
        // Network Q RAC Rally Championship (Magnetic Fields / Europress, 1996), "Rally 3.0.33 (16.9.96)", as installed
        // from its CD; software-drawn, Miles sound, CD music (games/windows/RAC Rally Championship Recomp)
        name: "Network Q RAC Rally Championship 3.0.33 (RAL.EXE)",
        sha256: "2766e5b37335266bea8e3ea1779049f65443cb19b1cd229936662a85d5253d5a",
        install: racrally::install,
    },
];

pub fn find(sha256: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.sha256 == sha256)
}
