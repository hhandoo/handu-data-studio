//! Values `build.rs` recorded when the engine was built: the Rust compiler's
//! `--version` and the locked versions of a few crates (Settings > About >
//! Components). An empty value means it could not be read at build time.

include!(concat!(env!("OUT_DIR"), "/build_info.rs"));

/// The locked version of `name`, if `build.rs` recorded one.
pub fn locked(name: &str) -> Option<&'static str> {
    LOCKED_CRATES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| *v)
        .filter(|v| !v.is_empty())
}
