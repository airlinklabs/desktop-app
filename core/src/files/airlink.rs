//! Files of servers and websites, through the API that the panel and its nodes offer.

use super::{Body, Entry, Files, Kind, Meta, Progress, changed};
use crate::error::{Result, err};
use crate::panel::{Client, child, inner};
use crate::util::{base, parent, plain_name};
use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;
use futures_util::stream::Fuse;
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct Airlink {
    pub client: Arc<Client>,
    pub server: String,
}
#[derive(Deserialize)]
struct Item {
    name: String,
    kind: String,
    size: u64,
    #[serde(default)]
    modified: f64,
    #[serde(default)]
    mode: String,
}
#[derive(Deserialize)]
struct List {
    entries: Vec<Item>,
}
fn entry(i: Item) -> Entry {
    let kind = match i.kind.as_str() {
        "file" => Kind::File,
        "dir" => Kind::Dir,
        "link" => Kind::Link,
        _ => Kind::Other,
    };
    Entry {
        name: i.name,
        kind,
        dir: kind == Kind::Dir,
        size: if kind == Kind::Dir { 0 } else { i.size },
        modified: i.modified.max(0.0) as u64,
        mode: u32::from_str_radix(&i.mode, 8).ok(),
    }
}
/// A part that is sent as a whole again if the connection breaks.
const PART: usize = 8 << 20;

impl Airlink {
    async fn post(&self, path: &str, body: serde_json::Value) -> Result<reqwest::Response> {
        self.client.node(&self.server, Method::POST, path, &[], |r| r.json(&body)).await
    }
    /// Starts a task of the panel and waits until it is done.
    async fn job(&self, kind: &str, body: serde_json::Value) -> Result<()> {
        let r = self
            .client
            .api("POST", &format!("/servers/{}/files/jobs/{kind}", self.server), Some(&body))
            .await?;
        let id = r["jobId"].as_str().ok_or_else(|| err("panel_error"))?;
        for i in 0u64.. {
            tokio::time::sleep(std::time::Duration::from_millis((300 + i * 200).min(3000))).await;
            let j = self.client.api("GET", &format!("/jobs/{id}"), None).await?;
            match j["status"].as_str() {
                Some("succeeded") => return Ok(()),
                Some("failed") => {
                    let code = j["errorCode"].as_str();
                    return Err(err(code.unwrap_or("archive_failed")));
                }
                Some("cancelled") => return Err(err("cancelled")),
                _ => {}
            }
        }
        Ok(())
    }
    async fn send(&self, up: &str, at: u64, part: &Bytes, progress: &Progress) -> Result<()> {
        // What was reported of a part that has to be sent again is not reported twice.
        let told = Arc::new(AtomicU64::new(0));
        let mut skip = 0usize;
        for again in 0.. {
            let (rest, told, progress) = (part.slice(skip..), told.clone(), progress.clone());
            let from = skip as u64;
            let make = move |r: reqwest::RequestBuilder| {
                let (told, progress) = (told.clone(), progress.clone());
                let step = 128 << 10;
                let rest = rest.clone();
                let n = rest.len();
                let body = futures_util::stream::iter((0..n).step_by(step)).map(move |i| {
                    let b = rest.slice(i..(i + step).min(rest.len()));
                    let now = from + i as u64 + b.len() as u64;
                    let before = told.fetch_max(now, Ordering::Relaxed);
                    if now > before {
                        progress(now - before);
                    }
                    Ok::<_, std::io::Error>(b)
                });
                r.header("upload-offset", at + from)
                    .header("content-type", "application/octet-stream")
                    .header("content-length", n)
                    .body(reqwest::Body::wrap_stream(body))
            };
            let path = format!("/files/uploads/{up}");
            match self.client.node(&self.server, Method::PATCH, &path, &[], make).await {
                Ok(r) => {
                    let v: serde_json::Value = r.json().await?;
                    let have = v["offset"].as_u64().unwrap_or(0);
                    if have == at + part.len() as u64 {
                        return Ok(());
                    }
                    // Only a part of it arrived. The rest follows.
                    if have < at + from || have > at + part.len() as u64 || again > 5 {
                        return Err(err("connection_lost"));
                    }
                    skip = (have - at) as usize;
                }
                Err(e) if again < 1 && e.is("panel_unreachable") => {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    }
}
/// Collects the next part, or everything that is left. It is also asked after the end, which not every stream allows.
async fn next(body: &mut Fuse<Body>, buf: &mut BytesMut) -> Result<Bytes> {
    while buf.len() < PART {
        match body.next().await {
            Some(b) => buf.extend_from_slice(&b?),
            None => break,
        }
    }
    let n = buf.len().min(PART);
    Ok(buf.split_to(n).freeze())
}

#[async_trait::async_trait]
impl Files for Airlink {
    async fn home(&self) -> Result<String> {
        Ok("/".into())
    }
    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let q = [("path", inner(dir))];
        let l: List = self.client.node(&self.server, Method::GET, "/files", &q, |r| r).await?.json().await?;
        Ok(l.entries.into_iter().filter(|e| plain_name(&e.name)).map(entry).collect())
    }
    async fn stat(&self, p: &str) -> Result<Entry> {
        let q = [("path", inner(p))];
        let i: Item =
            self.client.node(&self.server, Method::GET, "/files/stat", &q, |r| r).await?.json().await?;
        Ok(entry(Item { name: base(p).into(), ..i }))
    }
    async fn mkdir(&self, p: &str) -> Result<()> {
        match self.post("/files/mkdir", json!({ "path": inner(p) })).await {
            Err(e) if e.is("already_exists") && self.stat(p).await.is_ok_and(|e| e.dir) => Ok(()),
            r => r.map(|_| ()),
        }
    }
    async fn rename(&self, from: &str, to: &str) -> Result<()> {
        let items = json!([{ "from": inner(from), "to": inner(to) }]);
        self.post("/files/move", json!({ "items": items, "overwrite": false })).await?;
        Ok(())
    }
    /// Goes to the recycle bin of the server.
    async fn remove(&self, paths: &[String]) -> Result<Vec<String>> {
        let paths: Vec<_> = paths.iter().map(|p| inner(p)).collect();
        let r: serde_json::Value =
            self.post("/files/delete", json!({ "paths": paths })).await?.json().await?;
        Ok(serde_json::from_value(r["trash"].clone()).unwrap_or_default())
    }
    async fn restore(&self, ids: &[String]) -> Result<()> {
        self.post("/files/trash/restore", json!({ "ids": ids })).await.map(|_| ())
    }
    async fn archive(&self, dir: &str, names: &[String], target: &str) -> Result<()> {
        let body =
            json!({ "root": inner(dir), "paths": names, "target": child(dir, target), "format": "tar.gz" });
        self.job("archive", body).await
    }
    async fn extract(&self, p: &str, dir: &str) -> Result<()> {
        self.job("extract", json!({ "path": inner(p), "target": inner(dir) })).await
    }
    async fn search(&self, dir: &str, text: &str) -> Result<Vec<String>> {
        let q = [("q", text), ("root", inner(dir))];
        let v: serde_json::Value =
            self.client.node(&self.server, Method::GET, "/files/search", &q, |r| r).await?.json().await?;
        let list = v["matches"].as_array().cloned().unwrap_or_default();
        Ok(list.iter().filter_map(|x| x["path"].as_str()).map(|p| format!("/{}", inner(p))).collect())
    }
    async fn chmod(&self, p: &str, mode: u32) -> Result<()> {
        let items = json!([{ "path": inner(p), "mode": format!("{:o}", mode & 0o777) }]);
        self.post("/files/chmod", json!({ "items": items })).await?;
        Ok(())
    }
    async fn read(&self, p: &str) -> Result<(u64, Body)> {
        let open = |client: Arc<Client>, server: String, path: String, from: u64| async move {
            let q = [("path", path.as_str())];
            client
                .node(&server, Method::GET, "/files/download", &q, |r| {
                    if from > 0 { r.header("range", format!("bytes={from}-")) } else { r }
                })
                .await
        };
        let (client, server, path) = (self.client.clone(), self.server.clone(), inner(p).to_owned());
        let first = open(client.clone(), server.clone(), path.clone(), 0).await?;
        let size = first.content_length().ok_or_else(|| err("panel_error"))?;
        let etag = |r: &reqwest::Response| r.headers().get("content-range").is_some();
        let start = (Box::pin(first.bytes_stream()) as Body2, 0u64, 0);
        let body = futures_util::stream::try_unfold(start, move |(mut s, mut at, mut tries)| {
            let (client, server, path) = (client.clone(), server.clone(), path.clone());
            async move {
                loop {
                    if at >= size {
                        return Ok(None);
                    }
                    match s.next().await {
                        Some(Ok(b)) => {
                            at += b.len() as u64;
                            return if at > size { Err(changed()) } else { Ok(Some((b, (s, at, 0)))) };
                        }
                        // The connection broke in the middle: continue from here.
                        _ if tries < 4 => {
                            tries += 1;
                            tokio::time::sleep(std::time::Duration::from_millis(400 * tries)).await;
                            if let Ok(r) = open(client.clone(), server.clone(), path.clone(), at).await {
                                if at > 0 && !etag(&r) {
                                    return Err(changed());
                                }
                                s = Box::pin(r.bytes_stream());
                            }
                        }
                        _ => return Err(err("connection_lost")),
                    }
                }
            }
        });
        Ok((size, Box::pin(body)))
    }
    async fn write(&self, p: &str, size: u64, _meta: Meta, body: Body, progress: Progress) -> Result<()> {
        // The daemon makes missing folders, but only for a path that is allowed.
        let path = child(parent(p), base(p));
        let start = json!({
            "path": path, "size": size, "overwrite": true, "fingerprint": crate::util::id(),
        });
        let r: serde_json::Value = self.post("/files/uploads", start).await?.json().await?;
        let up = r["id"].as_str().filter(|i| i.bytes().all(|b| b.is_ascii_alphanumeric()));
        let up = up.ok_or_else(|| err("panel_error"))?.to_owned();
        if size == 0 {
            return Ok(());
        }
        let r: Result<()> = async {
            let mut body = body.fuse();
            let mut buf = BytesMut::new();
            let mut at = 0;
            let mut part = next(&mut body, &mut buf).await?;
            while !part.is_empty() {
                if at + part.len() as u64 > size {
                    return Err(changed());
                }
                // The next part is read while this one is on its way.
                let (sent, more) =
                    tokio::join!(self.send(&up, at, &part, &progress), next(&mut body, &mut buf));
                sent?;
                at += part.len() as u64;
                part = more?;
            }
            if at == size { Ok(()) } else { Err(changed()) }
        }
        .await;
        if r.is_err() {
            let path = format!("/files/uploads/{up}");
            let _ = self.client.node(&self.server, Method::DELETE, &path, &[], |r| r).await;
        }
        r
    }
}
type Body2 = std::pin::Pin<Box<dyn futures_util::Stream<Item = reqwest::Result<Bytes>> + Send>>;

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn parts_end_with_an_empty_one() {
        let chunks = futures_util::stream::unfold(0, |i| async move {
            (i < 10).then(|| (Ok(Bytes::from(vec![i; 1 << 20])), i + 1))
        });
        let (mut body, mut buf) = ((Box::pin(chunks) as Body).fuse(), BytesMut::new());
        let mut sizes = vec![];
        for _ in 0..4 {
            sizes.push(next(&mut body, &mut buf).await.unwrap().len());
        }
        assert_eq!(sizes, [PART, 2 << 20, 0, 0]);
    }
}
