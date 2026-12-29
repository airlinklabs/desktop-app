//! Keeps the vaults of several devices the same without a server between them.
//!
//! Every saved thing carries the time of its last change. Where two devices differ, the later change counts, for
//! each thing on its own. What was deleted stays known as deleted, so it does not come back from a device that was
//! away. The result does not depend on the order in which devices meet.

use crate::util::now;
use crate::vault::{Data, Device, Forward, Host, Key, Known, Panel, Snippet};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct Stamp {
    pub at: u64,
    /// The start of the key of the device, only to decide between equal times
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub gone: bool,
}
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Item {
    pub at: u64,
    pub by: String,
    /// Nothing for something that was deleted
    pub value: Option<Value>,
}
/// By kind and id, for example `host:4f…`
pub type Items = BTreeMap<String, Item>;

const KINDS: [&str; 7] = ["host", "key", "snippet", "forward", "known", "panel", "device"];
fn values(d: &Data) -> BTreeMap<String, Value> {
    fn add<T: Serialize>(out: &mut BTreeMap<String, Value>, kind: &str, l: &[T], id: impl Fn(&T) -> &str) {
        for x in l {
            if let Ok(v) = serde_json::to_value(x) {
                out.insert(format!("{kind}:{}", id(x)), v);
            }
        }
    }
    let mut out = BTreeMap::new();
    add(&mut out, "host", &d.hosts, |x| &x.id);
    add(&mut out, "key", &d.keys, |x| &x.id);
    add(&mut out, "snippet", &d.snippets, |x| &x.id);
    add(&mut out, "forward", &d.forwards, |x| &x.id);
    add(&mut out, "known", &d.known, |x| &x.host);
    add(&mut out, "panel", &d.panels, |x| &x.id);
    add(&mut out, "device", &d.devices, |x| &x.id);
    // When something was used last is not a change of it, and would hide a real one from another device.
    for (k, v) in &mut out {
        if k.starts_with("host:")
            && let Some(o) = v.as_object_mut()
        {
            o.remove("used");
        }
    }
    out
}
/// Notes the time of everything that a change touched. Tells whether there was anything.
pub fn stamp(old: &Data, new: &mut Data) -> bool {
    let (a, b) = (values(old), values(new));
    let by: String = crate::peers::own_id(&new.me).map(|i| i[..16].into()).unwrap_or_default();
    let mut any = false;
    for k in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))) {
        if a.get(k) == b.get(k) {
            continue;
        }
        any = true;
        let before = new.stamps.get(k).map_or(0, |s| s.at);
        let s = Stamp { at: now().max(before + 1), by: by.clone(), gone: !b.contains_key(k) };
        new.stamps.insert(k.clone(), s);
    }
    any
}
pub fn items(d: &Data) -> Items {
    let mut out: Items = values(d)
        .into_iter()
        .map(|(k, v)| {
            let s = d.stamps.get(&k).cloned().unwrap_or_default();
            (k, Item { at: s.at, by: s.by, value: Some(v) })
        })
        .collect();
    for (k, s) in d.stamps.iter().filter(|(_, s)| s.gone) {
        out.entry(k.clone()).or_insert_with(|| Item { at: s.at, by: s.by.clone(), value: None });
    }
    out
}
/// Whether `a` replaces `b`. Both sides come to the same answer.
pub fn beats(key: &str, a: &Item, b: Option<&Item>) -> bool {
    let Some(b) = b else { return true };
    // A device that was removed must not be able to put itself back with a later time.
    if key.starts_with("device:") && a.value.is_none() != b.value.is_none() {
        return a.value.is_none();
    }
    let text = |i: &Item| i.value.as_ref().map(Value::to_string);
    (a.at, &a.by, text(a)) > (b.at, &b.by, text(b))
}
fn put<T: DeserializeOwned>(l: &mut Vec<T>, id: &str, of: impl Fn(&T) -> &str, v: Option<&Value>) -> bool {
    let at = l.iter().position(|x| of(x) == id);
    let Some(v) = v else {
        l.retain(|x| of(x) != id);
        return true;
    };
    // Something a newer version made that this one cannot read stays out, instead of being taken over half.
    let Ok(x) = T::deserialize(v) else { return false };
    if of(&x) != id {
        return false;
    }
    match at {
        Some(n) => l[n] = x,
        None => l.push(x),
    }
    true
}
/// Takes over what is newer. Returns the keys that changed.
pub fn merge(d: &mut Data, theirs: Items) -> Vec<String> {
    let mine = items(d);
    let used: HashMap<String, u64> = d.hosts.iter().map(|h| (h.id.clone(), h.used)).collect();
    let mut changed = vec![];
    for (k, i) in theirs {
        let Some((kind, id)) = k.split_once(':').filter(|(k, _)| KINDS.contains(k)) else { continue };
        if !beats(&k, &i, mine.get(&k)) {
            continue;
        }
        let v = i.value.as_ref();
        let ok = match kind {
            "host" => put::<Host>(&mut d.hosts, id, |x| &x.id, v),
            "key" => put::<Key>(&mut d.keys, id, |x| &x.id, v),
            "snippet" => put::<Snippet>(&mut d.snippets, id, |x| &x.id, v),
            "forward" => put::<Forward>(&mut d.forwards, id, |x| &x.id, v),
            "known" => put::<Known>(&mut d.known, id, |x| &x.host, v),
            "panel" => put::<Panel>(&mut d.panels, id, |x| &x.id, v),
            _ => put::<Device>(&mut d.devices, id, |x| &x.id, v),
        };
        if ok {
            d.stamps.insert(k.clone(), Stamp { at: i.at, by: i.by, gone: i.value.is_none() });
            changed.push(k);
        }
    }
    for h in &mut d.hosts {
        h.used = used.get(&h.id).copied().unwrap_or(0);
    }
    changed
}
/// After two vaults came together for the first time, the same thing may be there twice: keeps one of each.
pub fn tidy(d: &mut Data) {
    /// Pairs of what goes and what stays. The smaller id stays, so all devices choose the same.
    fn twins<T, K: Eq + std::hash::Hash>(
        l: &[T],
        id: impl Fn(&T) -> &String,
        same: impl Fn(&T) -> Option<K>,
    ) -> HashMap<String, String> {
        let mut best: HashMap<K, String> = HashMap::new();
        for x in l {
            if let Some(k) = same(x) {
                best.entry(k).and_modify(|b| *b = id(x).min(b).clone()).or_insert_with(|| id(x).clone());
            }
        }
        l.iter()
            .filter_map(|x| Some((id(x).clone(), best.get(&same(x)?)?.clone())))
            .filter(|(a, b)| a != b)
            .collect()
    }
    let keys = twins(&d.keys, |k| &k.id, |k| Some(k.fingerprint.clone()));
    let panels = twins(&d.panels, |p| &p.id, |p| Some((p.url.clone(), p.user.clone())));
    for h in &mut d.hosts {
        if let Some(to) = h.key.as_ref().and_then(|k| keys.get(k)) {
            h.key = Some(to.clone());
        }
        if let Some(l) = &mut h.link
            && let Some(to) = panels.get(&l.panel)
        {
            l.panel = to.clone();
        }
    }
    d.keys.retain(|k| !keys.contains_key(&k.id));
    d.panels.retain(|p| !panels.contains_key(&p.id));
    let hosts = twins(
        &d.hosts,
        |h| &h.id,
        |h| match &h.link {
            Some(l) => Some(format!("{} {}", l.panel, l.vm)),
            // Two entries that were made on purpose, for example with another key, both stay.
            None => serde_json::to_string(&(&h.address, h.port, &h.user, &h.password, &h.key)).ok(),
        },
    );
    for to in d.hosts.iter_mut().filter_map(|h| h.jump.as_mut()) {
        if let Some(n) = hosts.get(to) {
            *to = n.clone();
        }
    }
    for f in &mut d.forwards {
        if let Some(n) = hosts.get(&f.host) {
            f.host = n.clone();
        }
    }
    d.hosts.retain(|h| !hosts.contains_key(&h.id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::Link;
    fn change(d: &mut Data, f: impl FnOnce(&mut Data)) {
        let old = d.clone();
        f(d);
        stamp(&old, d);
    }
    fn host(id: &str, name: &str) -> Host {
        Host { id: id.into(), name: name.into(), ..Default::default() }
    }
    fn meet(a: &mut Data, b: &mut Data) {
        merge(a, items(b));
        merge(b, items(a));
        assert_eq!(items(a), items(b));
    }
    #[test]
    fn devices_agree() {
        let (mut a, mut b, mut c) = (Data::default(), Data::default(), Data::default());
        change(&mut a, |d| d.hosts.extend([host("1", "one"), host("2", "two")]));
        meet(&mut a, &mut b);
        meet(&mut b, &mut c);
        assert_eq!(c.hosts.len(), 2);
        // Each changes something else. Both changes stay.
        a.hosts[0].used = 5;
        change(&mut a, |d| d.hosts[0].name = "uno".into());
        change(&mut b, |d| d.hosts.retain(|h| h.id != "2"));
        meet(&mut a, &mut b);
        assert_eq!((a.hosts.len(), a.hosts[0].name.as_str(), a.hosts[0].used), (1, "uno", 5));
        assert_eq!((b.hosts[0].name.as_str(), b.hosts[0].used), ("uno", 0));
        // One that was away does not bring the deleted host back.
        meet(&mut c, &mut a);
        assert_eq!(c.hosts.len(), 1);
        // The later change of the same thing counts.
        change(&mut a, |d| d.hosts[0].name = "first".into());
        change(&mut b, |d| d.hosts[0].name = "x".into());
        change(&mut b, |d| d.hosts[0].name = "second".into());
        b.stamps.get_mut("host:1").unwrap().at += 1;
        meet(&mut a, &mut b);
        assert_eq!(a.hosts[0].name, "second");
        assert!(merge(&mut a, items(&b)).is_empty());
    }
    #[test]
    fn using_is_no_change() {
        let mut a = Data::default();
        change(&mut a, |d| d.hosts.push(host("1", "one")));
        let old = a.clone();
        a.hosts[0].used = 99;
        assert!(!stamp(&old, &mut a));
    }
    #[test]
    fn removed_device_stays_out() {
        let dev = Device { id: "d".repeat(64), ..Default::default() };
        let mut a = Data::default();
        change(&mut a, |d| d.devices.push(dev.clone()));
        let mut lost = a.clone();
        change(&mut a, |d| d.devices.clear());
        change(&mut lost, |d| d.devices[0].name = "back again".into());
        lost.stamps.values_mut().for_each(|s| s.at += 1_000_000);
        merge(&mut a, items(&lost));
        assert!(a.devices.is_empty());
        merge(&mut lost, items(&a));
        assert!(lost.devices.is_empty());
    }
    #[test]
    fn nonsense_stays_out() {
        let mut a = Data::default();
        let i = |v: Value| Item { at: 1, by: String::new(), value: Some(v) };
        let theirs = Items::from([
            ("host:1".into(), i(serde_json::json!({ "id": "2" }))),
            ("host:3".into(), i(serde_json::json!({ "id": "3", "port": "x" }))),
            ("me:1".into(), i(serde_json::json!({ "seed": "x" }))),
            ("host".into(), i(Value::Null)),
        ]);
        assert!(merge(&mut a, theirs).is_empty() && a.stamps.is_empty());
    }
    #[test]
    fn one_of_each() {
        let mut d = Data::default();
        let panel = |id: &str| Panel {
            id: id.into(),
            url: "https://p".into(),
            user: "u".into(),
            ..Default::default()
        };
        d.panels = vec![panel("b"), panel("a")];
        let vm =
            |id: &str, p: &str| Host { link: Some(Link { panel: p.into(), vm: "v".into() }), ..host(id, "") };
        d.hosts = vec![vm("2", "a"), vm("1", "b"), Host { jump: Some("2".into()), port: 5, ..host("3", "") }];
        d.forwards = vec![Forward { id: "f".into(), host: "2".into(), ..Default::default() }];
        tidy(&mut d);
        assert_eq!((d.panels.len(), d.panels[0].id.as_str()), (1, "a"));
        assert_eq!(d.hosts.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["1", "3"]);
        assert_eq!((d.hosts[1].jump.as_deref(), d.forwards[0].host.as_str()), (Some("1"), "1"));
    }
}
