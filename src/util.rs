use std::env;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn default_db_path(root: &Path) -> PathBuf {
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local/share"));
    base.join("review-through-files")
        .join("workspaces")
        .join(format!(
            "{}.sqlite3",
            fnv_hex(root.to_string_lossy().as_bytes())
        ))
}

pub fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

pub fn hash_body(text: &str) -> String {
    let normalized = text
        .trim()
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    fnv_hex(normalized.as_bytes())
}

pub fn stable_key(
    project: &str,
    path: &str,
    scope: &str,
    name: &str,
    kind: &str,
    start_line: usize,
) -> String {
    fnv_hex(format!("{project}\0{path}\0{scope}\0{name}\0{kind}\0{start_line}").as_bytes())
}

pub fn fnv_hex(bytes: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}
