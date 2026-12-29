use std::sync::{Mutex, MutexGuard};

/// A panic while holding a lock leaves plain data behind, so work goes on.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("the system has no random numbers");
    b
}
pub fn id() -> String {
    hex::encode(random::<12>())
}
pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}
/// Joins with slashes. They work on every system, also on Windows.
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() || dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}
pub fn parent(path: &str) -> &str {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some(("", _)) => "/",
        Some((d, _)) => d,
        None => "",
    }
}
pub fn base(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}
/// One part of a path as a server reports it. A hostile server must not be able to point elsewhere with it.
pub fn plain_name(n: &str) -> bool {
    !(n.is_empty() || n == "." || n == ".." || n.contains(['/', '\0']))
}
/// Whether this computer can store a file under this name without changing its meaning.
pub fn local_name(n: &str, windows: bool) -> bool {
    if !plain_name(n) {
        return false;
    }
    if !windows {
        return true;
    }
    let stem = n.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    !device && !n.ends_with([' ', '.']) && !n.chars().any(|c| c < ' ' || "\\:*?\"<>|".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths() {
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/a", "b"), "/a/b");
        assert_eq!(join("", "b"), "b");
        assert_eq!(parent("/a"), "/");
        assert_eq!(parent("/a/b/"), "/a");
        assert_eq!(parent("a"), "");
        assert_eq!(base("/a/b/"), "b");
    }
    #[test]
    fn hostile_names() {
        for n in ["", ".", "..", "a/b", "../x", "a\0"] {
            assert!(!plain_name(n) && !local_name(n, false), "{n:?}");
        }
        for n in ["..\\x", "C:evil", "nul", "NUL.txt", "com1.log", "a.", "a ", "a|b", "a\nb"] {
            assert!(!local_name(n, true), "{n:?}");
        }
        for n in ["server.properties", ".bashrc", "console", "common.txt", "ü 1"] {
            assert!(local_name(n, true), "{n:?}");
        }
    }
}
