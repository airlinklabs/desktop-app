//! Shortcuts for the desktop. They hold only the id of something that is saved in this app and nothing secret, so on
//! another computer they do nothing.

use crate::links::is_key;

/// Name and text of the file, in the form of the system. The name comes from a panel, so nothing in it may lead out
/// of the folder or add a line.
pub fn make(name: &str, key: &str, exe: &str, os: &str) -> Option<(String, String)> {
    if !is_key(key) || exe.chars().any(char::is_control) {
        return None;
    }
    let link = format!("airlink://open/{key}");
    let title = title(name);
    Some(match os {
        "windows" => {
            // Such files are read in the old character set. Without this line it is the icon of the links.
            let icon =
                if exe.is_ascii() { format!("IconFile={exe}\r\nIconIndex=0\r\n") } else { String::new() };
            (format!("{title}.url"), format!("[InternetShortcut]\r\nURL={link}\r\n{icon}"))
        }
        "macos" => (
            format!("{title}.inetloc"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
                 \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>URL</key>\
                 <string>{link}</string></dict></plist>\n"
            ),
        ),
        _ => {
            // Quoted once for the command and once more for the file
            let mut run = String::new();
            for c in exe.chars() {
                match c {
                    '\\' => run.push_str("\\\\\\\\"),
                    '"' | '`' | '$' => run.extend(["\\\\", c.encode_utf8(&mut [0; 4])]),
                    '%' => run.push_str("%%"),
                    _ => run.push(c),
                }
            }
            (
                format!("{title}.desktop"),
                format!(
                    "[Desktop Entry]\nType=Application\nName={title}\nExec=\"{run}\" {link}\nIcon=airlink-desktop\n\
                     Terminal=false\n"
                ),
            )
        }
    })
}
fn title(name: &str) -> String {
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let plain: String = name
        .chars()
        .filter(|c| !odd(*c))
        .map(|c| if "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .take(80)
        .collect();
    let plain = plain.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let stem = plain.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    match plain {
        "" => "Airlink".into(),
        _ if device => format!("_{plain}"),
        _ => plain.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_file_for_each_system() {
        let (n, t) = make("Web 1", "ab-1", r"C:\Airlink\airlink-desktop.exe", "windows").unwrap();
        assert_eq!(n, "Web 1.url");
        assert!(t.contains("\r\nURL=airlink://open/ab-1\r\nIconFile=C:\\Airlink\\airlink-desktop.exe\r\n"));
        assert!(!make("a", "b", "C:\\Jürgen\\a.exe", "windows").unwrap().1.contains("Icon"));
        let (n, t) = make("Web 1", "ab-1", "/opt/a $b%/airlink", "linux").unwrap();
        assert_eq!(n, "Web 1.desktop");
        assert!(t.contains("\nExec=\"/opt/a \\\\$b%%/airlink\" airlink://open/ab-1\n"), "{t}");
        assert!(make("a", "b", "/a", "macos").unwrap().1.contains("<string>airlink://open/b</string>"));
    }
    #[test]
    fn names_stay_names() {
        for (name, want) in [
            ("../../etc/passwd", "_.._etc_passwd"),
            ("a\nExec=rm", "aExec=rm"),
            (" .. ", "Airlink"),
            ("con", "_con"),
            ("Com1.x", "_Com1.x"),
            ("a\u{202e}b", "ab"),
        ] {
            assert_eq!(title(name), want);
        }
        assert_eq!(make("a", "b\nExec=x", "/a", "linux"), None);
    }
}
