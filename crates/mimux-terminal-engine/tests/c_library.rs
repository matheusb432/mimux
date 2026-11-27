//! Which library the C memory functions resolve to in a binary that links libghostty-vt.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "test fixtures and assertions")]

use std::{
    ffi::{CStr, c_int, c_void},
    num::{NonZeroU16, NonZeroU32},
    path::Path,
};

use mimux_terminal_engine::{
    CellPixelSize, EngineOptions, GridSize, Padding, SurfaceLayout, TerminalEngine,
};

unsafe extern "C" {
    // The libc crate does not declare it; Rust's slice equality compiles to it.
    fn bcmp(left: *const c_void, right: *const c_void, length: usize) -> c_int;
}

#[test]
fn memory_functions_resolve_to_the_c_library_beside_libghostty_vt() {
    // An engine keeps libghostty-vt's archive members, its bundled Zig runtime among them, in
    // this binary.
    let _engine = TerminalEngine::new(EngineOptions {
        layout: SurfaceLayout {
            grid: GridSize::new(NonZeroU16::new(8).unwrap(), NonZeroU16::new(2).unwrap()),
            cell: CellPixelSize::new(NonZeroU32::new(10).unwrap(), NonZeroU32::new(20).unwrap()),
            padding: Padding::default(),
        },
        scrollback_bytes_max: 1_000,
    })
    .unwrap();
    let functions: [(&str, *const c_void); 6] = [
        ("memcmp", libc::memcmp as *const c_void),
        ("bcmp", bcmp as *const c_void),
        ("memcpy", libc::memcpy as *const c_void),
        ("memmove", libc::memmove as *const c_void),
        ("memset", libc::memset as *const c_void),
        ("strlen", libc::strlen as *const c_void),
    ];

    let defining_libraries: Vec<(&str, String)> = functions
        .into_iter()
        .map(|(name, address)| (name, defining_library_name(address)))
        .collect();

    let expected: Vec<(&str, String)> = functions
        .into_iter()
        .map(|(name, _)| (name, "libc.so.6".to_owned()))
        .collect();
    assert_eq!(defining_libraries, expected);
}

fn defining_library_name(address: *const c_void) -> String {
    let mut info = std::mem::MaybeUninit::<libc::Dl_info>::uninit();
    // SAFETY: dladdr only reads the address and fills `info` when it returns non-zero.
    let found = unsafe { libc::dladdr(address, info.as_mut_ptr()) };
    assert_ne!(found, 0, "dladdr found no object containing {address:?}");
    // SAFETY: dladdr returned non-zero, so it filled `info`.
    let info = unsafe { info.assume_init() };
    // SAFETY: a filled Dl_info names its object with a NUL-terminated path.
    let path = unsafe { CStr::from_ptr(info.dli_fname) };
    Path::new(path.to_str().unwrap())
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}
