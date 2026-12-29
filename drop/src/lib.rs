//! What the web view does not tell by itself: links that are dragged over from a browser.
//!
//! The web views only know files. On macOS [`dragged`] reads a link from the pasteboard of the drag. On Linux
//! `listen` looks out for links besides the web view, and on Windows it takes its place and reports both.

/// Links that the app can do something with. Any other text is refused, so the pointer shows that at once.
pub fn is_link(text: &str) -> bool {
    text.len() <= 32 << 10
        && ["https://", "http://", "airlink://", "ssh://"].iter().any(|p| text.starts_with(p))
        && !text.chars().any(|c| c.is_control() || c.is_whitespace())
}
/// The first line that is not a comment, as in `text/uri-list`.
fn first(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#'))?;
    is_link(line).then(|| line.to_owned())
}

#[cfg(target_os = "macos")]
pub fn dragged() -> Option<String> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardNameDrag, NSPasteboardTypeString, NSPasteboardTypeURL};
    // SAFETY: Both are constants of AppKit that exist for as long as the program runs.
    let (name, kinds) = unsafe { (NSPasteboardNameDrag, [NSPasteboardTypeURL, NSPasteboardTypeString]) };
    let board = NSPasteboard::pasteboardWithName(name);
    kinds.into_iter().find_map(|k| first(&board.stringForType(k)?.to_string()))
}
#[cfg(not(target_os = "macos"))]
pub fn dragged() -> Option<String> {
    None
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use self::linux::listen;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::listen;

/// Positions are in pixels of the screen, counted from the corner of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Enter { paths: Vec<String>, link: Option<String>, x: i32, y: i32 },
    Over { x: i32, y: i32 },
    Drop { x: i32, y: i32 },
    Leave,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links() {
        assert_eq!(first("# a\r\nhttps://p/x\r\nhttps://p/y"), Some("https://p/x".into()));
        for no in ["", "Survival", "javascript:alert(1)", "file:///etc/passwd", "https://a b"] {
            assert_eq!(first(no), None, "{no}");
        }
    }
}
