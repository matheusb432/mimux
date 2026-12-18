//! Cargo resolves procedural macros separately from ordinary test dependencies. This
//! crate joins their host graph so focused tests can reuse the macro builds selected by
//! Leptos and GTK in the full suite. The `nightly` feature of proc-macro2 works on stable.

#[cfg(all(target_arch = "x86_64", target_os = "linux", target_env = "gnu"))]
use {proc_macro2 as _, syn as _};
