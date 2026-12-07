//! Where Orbital keeps the files that it can make again.

use std::env;
use std::path::PathBuf;

/// Orbital's directory for such files, which may not be there yet. None
/// when the environment doesn't say where the user's are kept.
pub fn dir() -> Option<PathBuf> {
    let set = |name| env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let cache = set("XDG_CACHE_HOME").or_else(|| Some(set("HOME")?.join(".cache")))?;
    Some(cache.join("orbital"))
}
