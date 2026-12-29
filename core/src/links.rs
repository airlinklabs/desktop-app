//! `airlink://` links, with which a panel in the browser reaches this app.
//!
//! Any page can open such a link, so it only ever says what a person wants to look at. Nothing connects to an
//! unknown panel without asking, and the ticket in a link goes to no one but the panel that is named in it.

use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppLink {
    /// Host and port of the panel
    pub host: String,
    /// Works once and only for a short time.
    pub ticket: String,
    /// Connect this app with the panel, instead of opening something of it.
    pub connect: bool,
    /// Instead of all of this: a code of another device, in the words of [`crate::peers::Ticket`] and
    /// [`crate::pass`]. The interface shows what it is for and asks.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub code: String,
}
pub fn parse(link: &str) -> Option<AppLink> {
    let kinds = ["airlink://pair/", "airlink://watch/", "airlink://add/", "airlink://reply/"];
    if kinds.iter().any(|k| link.starts_with(k)) {
        let empty = AppLink { host: String::new(), ticket: String::new(), connect: false, code: link.into() };
        return (link.len() <= 64 << 10).then_some(empty);
    }
    let (host, rest) = link.strip_prefix("airlink://")?.split_once('/')?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let (connect, ticket) = rest.strip_prefix("connect/").map_or((false, rest), |t| (true, t));
    let name = host.rsplit_once(':').map_or(Some(host), |(n, p)| p.parse::<u16>().ok().map(|_| n))?;
    let plain = |s: &str, more: &[u8]| s.bytes().all(|b| b.is_ascii_alphanumeric() || more.contains(&b));
    let ok = !name.is_empty()
        && name.len() <= 253
        && plain(name, b".-")
        && (20..=100).contains(&ticket.len())
        && plain(ticket, b"_-");
    ok.then(|| AppLink {
        host: host.to_ascii_lowercase(),
        ticket: ticket.into(),
        connect,
        code: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_what_a_panel_makes() {
        let t = "abcdefghij_KLMNOPQRS-0123";
        let l = parse(&format!("airlink://Panel.example.com:8443/{t}")).unwrap();
        assert_eq!(
            l,
            AppLink {
                host: "panel.example.com:8443".into(),
                ticket: t.into(),
                connect: false,
                code: String::new()
            }
        );
        assert!(parse(&format!("airlink://10.0.0.1/connect/{t}/")).unwrap().connect);
        assert!(parse("airlink://pair/AQ").unwrap().code.ends_with("AQ"));
        for bad in [
            format!("https://p/{t}"),
            format!("airlink://a@b/{t}"),
            format!("airlink://p:99999/{t}"),
            format!("airlink://p/x/{t}"),
            format!("airlink:///{t}"),
            format!("airlink://p/{t}?x"),
            "airlink://p/short".into(),
        ] {
            assert_eq!(parse(&bad), None, "{bad}");
        }
    }
}
