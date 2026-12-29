//! Reads hosts from the configuration of OpenSSH.

/// One host of `~/.ssh/config`. Patterns with wildcards only set values for others.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Found {
    pub name: String,
    pub address: String,
    pub port: u16,
    pub user: String,
    pub key: Option<String>,
    pub jump: Option<String>,
}
fn matches(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    // The usual walk with one step back to the last star
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < n.len() {
        if i < p.len() && (p[i] == '?' || p[i] == n[j]) && p[i] != '*' {
            (i, j) = (i + 1, j + 1);
        } else if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((s, m)) = star {
            (i, j) = (s + 1, m + 1);
            star = Some((s, m + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}
pub fn parse(text: &str, user: &str) -> Vec<Found> {
    let mut blocks: Vec<(Vec<String>, Vec<(String, String)>)> = vec![(vec!["*".into()], vec![])];
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let Some((k, v)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else { continue };
        let v =
            v.trim_start_matches(|c: char| c.is_whitespace() || c == '=').trim().trim_matches('"').to_owned();
        match k.to_lowercase().as_str() {
            "host" => blocks.push((v.split_whitespace().map(Into::into).collect(), vec![])),
            // Conditions cannot be judged here.
            "match" => blocks.push((vec![], vec![])),
            k => {
                if let Some(b) = blocks.last_mut() {
                    b.1.push((k.into(), v));
                }
            }
        }
    }
    let mut out: Vec<Found> = vec![];
    for name in blocks.iter().flat_map(|b| &b.0).filter(|n| !n.contains(['*', '?', '!'])) {
        if out.iter().any(|f| &f.name == name) {
            continue;
        }
        let fits = |l: &[String]| {
            !l.iter().any(|p| p.strip_prefix('!').is_some_and(|p| matches(p, name)))
                && l.iter().any(|p| matches(p, name))
        };
        // The first value counts, as in OpenSSH.
        let get = |key: &str| {
            blocks
                .iter()
                .filter(|b| fits(&b.0))
                .flat_map(|b| &b.1)
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        };
        out.push(Found {
            name: name.clone(),
            address: get("hostname").map_or_else(|| name.clone(), |h| h.replace("%h", name)),
            port: get("port").and_then(|p| p.parse().ok()).unwrap_or(22),
            user: get("user").unwrap_or_else(|| user.into()),
            key: get("identityfile"),
            jump: get("proxyjump").filter(|j| j != "none"),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config() {
        let c = "# x\nHost web db\n  User root\nHost web\n HostName 10.0.0.1\n Port=2222\n IdentityFile \"~/.ssh/web key\"\n\
                 Host *.lan !no.lan\n User lan\nHost a.lan no.lan\nHost db\n ProxyJump web\nMatch user x\n Port 9\nHost *\n User late\n Port 23";
        let l = parse(c, "me");
        let f = |n: &str| l.iter().find(|f| f.name == n).unwrap().clone();
        assert_eq!(l.len(), 4);
        assert_eq!(
            f("web"),
            Found {
                name: "web".into(),
                address: "10.0.0.1".into(),
                port: 2222,
                user: "root".into(),
                key: Some("~/.ssh/web key".into()),
                jump: None
            }
        );
        assert_eq!((f("db").jump.as_deref(), f("db").port), (Some("web"), 23));
        assert_eq!((f("a.lan").user.as_str(), f("no.lan").user.as_str()), ("lan", "late"));
        assert!(parse("HostName x", "me").is_empty());
    }
}
