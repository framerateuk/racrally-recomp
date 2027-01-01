//! The bottom megabyte's DOS areas, owned by the program's own image.
//!
//! The original program writes its picture to VGA video memory at linear A0000h and keeps DOS memory at
//! C0000h-FFFFFh, so both have to exist at those true addresses in this process. The launcher used to reserve them
//! in the suspended game process, but Windows fills the bottom megabyte before that: the process parameters, a mapped
//! file and WoW64's 64-bit thread stack (70000h-B0000h) sat there on a test PC, so the reservation failed, DOS memory
//! fell back to virtual and the first picture crashed (21 Dec 2026). Windows maps the program's image first of all,
//! so the program is linked at 90000h (build.rs) and the first thing in its code section is a 444 KB block of
//! padding, 91000h-FFFFFh (the linker's /ORDER puts it first). `open` makes A0000h-FFFFFh of it read-write and
//! zero: the areas are then part of the image in every process, on Windows and under Wine alike.

use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};

/// VGA memory and DOS memory: A0000h-FFFFFh.
const AREAS: (usize, usize) = (0x000a_0000, 0x0010_0000);

std::arch::global_asm!(
    ".section .text,\"xr\",discard,_sr_dos_areas",
    ".globl _sr_dos_areas",
    ".p2align 12",
    "_sr_dos_areas:",
    ".fill 0x6f000, 1, 0xcc",
);

unsafe extern "C" {
    static sr_dos_areas: u8;
}

/// Is the padding over the areas (this build's layout)? The launcher then reserves nothing.
pub fn in_image() -> bool {
    let start = &raw const sr_dos_areas as usize;
    start <= AREAS.0 && start + 0x6f000 >= AREAS.1
}

/// Make the areas read-write and zero, and tell the runtime they are there. False (and nothing changed) if the
/// padding is not where it has to be.
pub fn open() -> bool {
    if !in_image() {
        let start = &raw const sr_dos_areas as usize;
        sr_runtime::warn!("DOS areas: the padding is at {start:#x}, not over {:#x}-{:#x}", AREAS.0, AREAS.1);
        return false;
    }
    let mut old = 0;
    if unsafe { VirtualProtect(AREAS.0 as *const _, AREAS.1 - AREAS.0, PAGE_READWRITE, &mut old) } == 0 {
        sr_runtime::warn!("DOS areas: cannot make {:#x}-{:#x} writable: {}", AREAS.0, AREAS.1, std::io::Error::last_os_error());
        return false;
    }
    unsafe { std::ptr::write_bytes(AREAS.0 as *mut u8, 0, AREAS.1 - AREAS.0) };
    sr_runtime::mem::set_dos_areas_in_image();
    true
}

/// Tests under Wine (`SR_LOWMEM_TRAP=1`): the bottom memory below the program's image (10000h-90000h) made
/// inaccessible where Wine has it committed, as on Windows where nothing is there for the game: a stray write by the
/// game into DOS's conventional memory then crashes with its address in the log, as on a test PC.
pub fn trap_low() {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_FREE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_NOACCESS, VirtualAlloc, VirtualQuery,
    };
    if std::env::var("SR_LOWMEM_TRAP").as_deref() != Ok("1") {
        return;
    }
    // (Wine keeps the DOS area reserved and commits a page when it is first touched: committed here with no access)
    let mut a = 0x1_0000usize;
    while a < 0x9_0000 {
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { VirtualQuery(a as *const _, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let end = (mbi.BaseAddress as usize + mbi.RegionSize).min(0x9_0000);
        let ok = match mbi.State {
            MEM_COMMIT => {
                let mut old = 0;
                unsafe { VirtualProtect(a as *const _, end - a, PAGE_NOACCESS, &mut old) != 0 }
            }
            MEM_RESERVE => !unsafe { VirtualAlloc(a as *const _, end - a, MEM_COMMIT, PAGE_NOACCESS) }.is_null(),
            MEM_FREE => !unsafe { VirtualAlloc(a as *const _, end - a, MEM_RESERVE | MEM_COMMIT, PAGE_NOACCESS) }.is_null(),
            _ => false,
        };
        sr_runtime::info!("low memory trap: {a:#x}-{end:#x} state {:#x} type {:#x} protect {:#x} -> no access: {ok}", mbi.State, mbi.Type, mbi.Protect);
        a = end.max(a + 0x1000);
    }
}

/// With `SR_LOWMEM_TRAP=1`: every 10 s, the pages of 10000h-90000h that something has touched since `trap_low`
/// (Wine opened them again: no longer no-access), with their non-zero bytes: the game's stray writes.
pub fn report_low() {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, PAGE_NOACCESS, VirtualQuery};
    if std::env::var("SR_LOWMEM_TRAP").as_deref() != Ok("1") {
        return;
    }
    std::thread::spawn(|| {
        let mut seen = std::collections::BTreeSet::new();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(10));
            let mut a = 0x1_0000usize;
            while a < 0x9_0000 {
                let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
                if unsafe { VirtualQuery(a as *const _, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
                    break;
                }
                let end = (mbi.BaseAddress as usize + mbi.RegionSize).min(0x9_0000);
                if mbi.Protect != PAGE_NOACCESS && mbi.Protect != 0 {
                    for page in (a..end).step_by(0x1000) {
                        let bytes = unsafe { std::slice::from_raw_parts(page as *const u8, 0x1000) };
                        let nz: Vec<String> = bytes
                            .iter()
                            .enumerate()
                            .filter(|(_, b)| **b != 0)
                            .take(16)
                            .map(|(i, b)| format!("{:#x}={b:02x}", page + i))
                            .collect();
                        if seen.insert((page, nz.clone())) {
                            sr_runtime::info!("low memory touched: page {page:#x} protect {:#x}: {}", mbi.Protect, nz.join(" "));
                        }
                    }
                }
                a = end.max(a + 0x1000);
            }
        }
    });
}

