//! Files over SSH. Many requests are on their way at once, so a long line does not slow a transfer down.

use super::{Body, Entry, Files, Kind, Meta, Packed, Progress, changed, packed, part};
use crate::error::{Result, err, fail};
use crate::ssh::Conn;
use crate::util::{base, join, parent, plain_name};
use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;
use futures_util::stream::{self, FuturesUnordered};
use russh::ChannelMsg;
use russh_sftp::client::RawSftpSession;
use russh_sftp::client::rawsession::Limits;
use russh_sftp::protocol::{FileAttributes, OpenFlags, SftpHandle, Status, StatusCode};
use std::collections::HashMap;
use std::sync::Arc;

pub struct Sftp {
    raw: RawSftpSession,
    read_len: u32,
    write_len: usize,
    posix_rename: bool,
    _conn: Arc<Conn>,
}
/// Bytes that are on their way at once.
const FLIGHT: usize = 8 << 20;

fn is(e: &russh_sftp::client::error::Error, c: StatusCode) -> bool {
    matches!(e, russh_sftp::client::error::Error::Status(s) if s.status_code == c)
}
fn entry(name: String, a: &FileAttributes) -> Entry {
    let kind = match a.permissions.map(|p| p & 0o170_000) {
        Some(0o040_000) => Kind::Dir,
        Some(0o120_000) => Kind::Link,
        Some(0o100_000 | 0) | None => Kind::File,
        Some(_) => Kind::Other,
    };
    Entry {
        name,
        kind,
        dir: kind == Kind::Dir,
        size: if kind == Kind::Dir { 0 } else { a.size.unwrap_or(0) },
        modified: u64::from(a.mtime.unwrap_or(0)) * 1000,
        mode: a.permissions.map(|p| p & 0o7777),
    }
}
fn mode(m: u32) -> FileAttributes {
    FileAttributes { permissions: Some(m & 0o7777), ..FileAttributes::empty() }
}

/// One word for the shell of the other side, whatever is in it.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
impl Sftp {
    pub async fn open(conn: Arc<Conn>) -> Result<Self> {
        let ch = conn.handle.channel_open_session().await?;
        ch.request_subsystem(true, "sftp").await?;
        let mut raw = RawSftpSession::new(ch.into_stream());
        raw.set_timeout(30);
        let v = raw.init().await.map_err(|e| crate::error::fail("no_sftp", e))?;
        let has = |ext: &HashMap<String, String>, n: &str| ext.contains_key(n);
        let mut limits = Limits::default();
        if has(&v.extensions, "limits@openssh.com")
            && let Ok(l) = raw.limits().await
        {
            limits = Limits::from(l);
            raw.set_limits(limits);
        }
        // Every server has to accept 32 KiB. More only if it says so.
        let size = |l: Option<u64>| l.unwrap_or(32 << 10).clamp(1 << 10, 255 << 10);
        Ok(Self {
            read_len: size(limits.read_len) as u32,
            write_len: size(limits.write_len) as usize,
            posix_rename: has(&v.extensions, "posix-rename@openssh.com"),
            raw,
            _conn: conn,
        })
    }
    pub fn alive(&self) -> bool {
        self._conn.alive()
    }
    /// Runs one command and returns its output. Only for what SFTP itself cannot do.
    async fn exec(&self, cmd: &str) -> Result<String> {
        let mut ch = self._conn.handle.channel_open_session().await?;
        ch.exec(true, cmd).await?;
        let (mut out, mut bad, mut code) = (vec![], vec![], None);
        while let Some(m) = ch.wait().await {
            match m {
                ChannelMsg::Data { data } if out.len() < 1 << 20 => out.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } if bad.len() < 1000 => bad.extend_from_slice(&data),
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                ChannelMsg::Failure => return Err(err("shell_refused")),
                _ => {}
            }
        }
        match code {
            Some(0) => Ok(String::from_utf8_lossy(&out).into_owned()),
            Some(127) => Err(fail("program_missing", String::from_utf8_lossy(&bad))),
            Some(_) => Err(fail("archive_failed", String::from_utf8_lossy(&bad))),
            None => Err(err("connection_lost")),
        }
    }
    async fn exists(&self, p: &str) -> Result<bool> {
        match self.raw.lstat(p).await {
            Ok(_) => Ok(true),
            Err(e) if is(&e, StatusCode::NoSuchFile) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    async fn replace(&self, from: &str, to: &str) -> Result<()> {
        if self.posix_rename {
            self.raw.posix_rename(from, to).await?;
            return Ok(());
        }
        // The old protocol cannot replace, so for a moment there is no file.
        if self.exists(to).await? {
            self.raw.remove(to).await?;
        }
        self.raw.rename(from, to).await?;
        Ok(())
    }
    async fn fill(&self, h: &SftpHandle, size: u64, mut body: Body, progress: &Progress) -> Result<()> {
        let flight = (FLIGHT / self.write_len).clamp(8, 128);
        let mut pending = FuturesUnordered::new();
        let (mut at, mut buf, mut end) = (0u64, BytesMut::new(), false);
        while !end || !buf.is_empty() {
            while !end && buf.len() < self.write_len {
                match body.next().await {
                    Some(b) => buf.extend_from_slice(&b?),
                    None => end = true,
                }
            }
            if buf.is_empty() {
                break;
            }
            let b = buf.split_to(self.write_len.min(buf.len()));
            let n = b.len() as u64;
            if at + n > size {
                return Err(changed());
            }
            let w = self.raw.write_nowait(h, at, &b)?;
            pending.push(async move { w.await.map(|_| n) });
            at += n;
            while pending.len() >= flight {
                if let Some(n) = pending.next().await {
                    progress(n?);
                }
            }
        }
        while let Some(n) = pending.next().await {
            progress(n?);
        }
        if at == size { Ok(()) } else { Err(changed()) }
    }
    fn remove_one<'a>(&'a self, p: String) -> futures_util::future::BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let a = self.raw.lstat(p.as_str()).await?.attrs;
            if entry(String::new(), &a).kind != Kind::Dir {
                self.raw.remove(p).await?;
                return Ok(());
            }
            let list = self.names(&p).await?;
            let mut all = stream::iter(list.into_iter().map(|(n, _)| self.remove_one(join(&p, &n))))
                .buffer_unordered(16);
            while let Some(r) = all.next().await {
                r?;
            }
            drop(all);
            self.raw.rmdir(p).await?;
            Ok(())
        })
    }
    async fn names(&self, dir: &str) -> Result<Vec<(String, FileAttributes)>> {
        let h = self.raw.opendir(if dir.is_empty() { "." } else { dir }).await?.handle;
        let mut out = vec![];
        let r = loop {
            match self.raw.readdir(h.clone()).await {
                Ok(n) => {
                    // Names that are not UTF-8 cannot be shown or sent back correctly.
                    out.extend(n.files.into_iter().filter_map(|f| {
                        let name = f.filename.into_string().ok()?;
                        plain_name(&name).then_some((name, f.attrs))
                    }));
                }
                Err(e) if is(&e, StatusCode::Eof) => break Ok(()),
                Err(e) => break Err(e.into()),
            }
        };
        let _ = self.raw.close(h).await;
        r.map(|()| out)
    }
}

/// Closes the file when a download ends early.
struct Reading {
    fs: Arc<Sftp>,
    handle: SftpHandle,
}
impl Drop for Reading {
    fn drop(&mut self) {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let (fs, h) = (self.fs.clone(), self.handle.clone());
            rt.spawn(async move { fs.raw.close(h).await });
        }
    }
}

/// `Arc`, because a download outlives the call that started it.
pub struct SftpFiles(pub Arc<Sftp>);
#[async_trait::async_trait]
impl Files for SftpFiles {
    async fn home(&self) -> Result<String> {
        let n = self.0.raw.realpath(".").await?;
        n.files
            .into_iter()
            .next()
            .and_then(|f| f.filename.into_string().ok())
            .ok_or_else(|| err("file_not_found"))
    }
    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let names = self.0.names(dir).await?;
        // Where links lead is asked for separately, all at once.
        Ok(stream::iter(names)
            .map(|(name, a)| async move {
                let mut e = entry(name, &a);
                if e.kind == Kind::Link
                    && let Ok(t) = self.0.raw.stat(join(dir, &e.name)).await
                {
                    let t = entry(String::new(), &t.attrs);
                    (e.dir, e.size) = (t.dir, t.size);
                }
                e
            })
            .buffered(32)
            .collect()
            .await)
    }
    async fn stat(&self, p: &str) -> Result<Entry> {
        Ok(entry(base(p).into(), &self.0.raw.stat(p).await?.attrs))
    }
    async fn mkdir(&self, p: &str) -> Result<()> {
        let mut missing = vec![];
        let mut at = p;
        loop {
            match self.0.raw.stat(at).await {
                Ok(a) if entry(String::new(), &a.attrs).dir => break,
                Ok(_) => return Err(err("file_exists")),
                Err(e) if is(&e, StatusCode::NoSuchFile) => missing.push(at),
                Err(e) => return Err(e.into()),
            }
            let up = parent(at);
            if up == at || up.is_empty() {
                break;
            }
            at = up;
        }
        for d in missing.into_iter().rev() {
            if let Err(e) = self.0.raw.mkdir(d, FileAttributes::empty()).await {
                // Another transfer may have been faster.
                if !self.0.raw.stat(d).await.is_ok_and(|a| entry(String::new(), &a.attrs).dir) {
                    return Err(e.into());
                }
            }
        }
        Ok(())
    }
    async fn rename(&self, from: &str, to: &str) -> Result<()> {
        if self.0.exists(to).await? {
            return Err(err("file_exists"));
        }
        self.0.raw.rename(from, to).await?;
        Ok(())
    }
    async fn remove(&self, paths: &[String]) -> Result<Vec<String>> {
        for p in paths {
            self.0.remove_one(p.clone()).await?;
        }
        Ok(vec![])
    }
    async fn archive(&self, dir: &str, names: &[String], target: &str) -> Result<()> {
        let path = join(dir, target);
        if self.0.exists(&path).await? {
            return Err(err("file_exists"));
        }
        let names: Vec<_> = names.iter().map(|n| quote(&format!("./{n}"))).collect();
        let cmd = format!("cd {} && tar -czf {} {}", quote(dir), quote(&path), names.join(" "));
        self.0.exec(&cmd).await.map(|_| ())
    }
    async fn extract(&self, p: &str, dir: &str) -> Result<()> {
        // Existing files stay as they are.
        let cmd = match packed(p)? {
            Packed::Tar => format!("tar -xkf {} -C {}", quote(p), quote(dir)),
            Packed::Zip => format!("unzip -n -q {} -d {}", quote(p), quote(dir)),
        };
        self.0.exec(&cmd).await.map(|_| ())
    }
    async fn search(&self, dir: &str, text: &str) -> Result<Vec<String>> {
        // Signs that mean something to `find` are taken literally.
        let text: String =
            text.chars().flat_map(|c| "*?[]\\".contains(c).then_some('\\').into_iter().chain([c])).collect();
        let cmd = format!(
            "find {} -xdev -iname {} -print 2>/dev/null | head -n 300",
            quote(&join(dir, "")),
            quote(&format!("*{text}*"))
        );
        let out = self.0.exec(&cmd).await?;
        Ok(out.lines().map(|l| l.replace("//", "/")).filter(|l| l.starts_with('/')).collect())
    }
    async fn chmod(&self, p: &str, m: u32) -> Result<()> {
        self.0.raw.setstat(p, mode(m)).await?;
        Ok(())
    }
    async fn read(&self, p: &str) -> Result<(u64, Body)> {
        let fs = self.0.clone();
        let handle = fs.raw.open(p, OpenFlags::READ, FileAttributes::empty()).await?.handle;
        let r = Arc::new(Reading { fs, handle });
        let a = entry(String::new(), &r.fs.raw.fstat(r.handle.clone()).await?.attrs);
        if a.kind != Kind::File {
            return Err(err("not_a_file"));
        }
        let step = u64::from(r.fs.read_len);
        let flight = (FLIGHT / step as usize).clamp(8, 128);
        let offsets = (0..a.size.div_ceil(step)).map(move |i| i * step);
        let body = stream::iter(offsets)
            .map(move |at| {
                let r = r.clone();
                async move {
                    let want = step.min(a.size - at) as usize;
                    let mut out: Vec<u8> = vec![];
                    // Servers may send less than was asked for.
                    while out.len() < want {
                        let left = (want - out.len()) as u32;
                        let d = match r.fs.raw.read(r.handle.clone(), at + out.len() as u64, left).await {
                            Ok(d) => d.data,
                            Err(e) if is(&e, StatusCode::Eof) => return Err(changed()),
                            Err(e) => return Err(e.into()),
                        };
                        if d.is_empty() || d.len() > left as usize {
                            return Err(changed());
                        }
                        if out.is_empty() { out = d } else { out.extend_from_slice(&d) }
                    }
                    Ok(Bytes::from(out))
                }
            })
            .buffered(flight);
        Ok((a.size, Box::pin(body)))
    }
    async fn write(&self, p: &str, size: u64, meta: Meta, body: Body, progress: Progress) -> Result<()> {
        let raw = &self.0.raw;
        // A link keeps leading to its file, which gets the new content.
        let link = raw.lstat(p).await.is_ok_and(|a| entry(String::new(), &a.attrs).kind == Kind::Link);
        let target = match raw.realpath(p).await {
            Ok(n) if link => n.files.into_iter().next().and_then(|f| f.filename.into_string().ok()),
            _ => None,
        }
        .unwrap_or_else(|| p.into());
        let before = raw.stat(target.as_str()).await.ok().map(|a| a.attrs);
        let old = before.as_ref().map(|a| entry(String::new(), a));
        if old.as_ref().is_some_and(|o| o.dir) {
            return Err(err("is_a_folder"));
        }
        let mut to = part(&target);
        let new = OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::EXCLUDE;
        let mut opened = raw.open(to.as_str(), new, FileAttributes::empty()).await;
        // A file of somebody else stays theirs. Where that cannot be set, it is written directly.
        if let (Ok(h), Some(b)) = (&opened, &before) {
            let mine = raw.fstat(h.handle.clone()).await?.attrs;
            if (mine.uid, mine.gid) != (b.uid, b.gid) {
                let owner = FileAttributes { uid: b.uid, gid: b.gid, ..FileAttributes::empty() };
                if raw.fsetstat(h.handle.clone(), owner).await.is_err() {
                    let _ = raw.close(h.handle.clone()).await;
                    let _ = raw.remove(to.as_str()).await;
                    let no = Status {
                        id: 0,
                        status_code: StatusCode::PermissionDenied,
                        error_message: String::new(),
                        language_tag: String::new(),
                    };
                    opened = Err(no.into());
                }
            }
        }
        let handle = match opened {
            Ok(h) => h.handle,
            // The file may be writable in a folder that is not. Then it is written directly.
            Err(e) if old.is_some() && is(&e, StatusCode::PermissionDenied) => {
                to = target.clone();
                raw.open(to.as_str(), OpenFlags::WRITE | OpenFlags::TRUNCATE, FileAttributes::empty())
                    .await?
                    .handle
            }
            Err(e) => return Err(e.into()),
        };
        let r = self.0.fill(&handle, size, body, &progress).await;
        let closed = raw.close(handle).await;
        let r = async {
            r?;
            closed?;
            if to == target {
                return Ok(());
            }
            let keep = old.and_then(|o| o.mode).or(meta.mode.map(|m| m & 0o777));
            if let Some(m) = keep {
                let _ = raw.setstat(to.as_str(), mode(m)).await;
            }
            if let Some(t) = meta.modified.and_then(|t| u32::try_from(t / 1000).ok()) {
                let times = FileAttributes { atime: Some(t), mtime: Some(t), ..FileAttributes::empty() };
                let _ = raw.setstat(to.as_str(), times).await;
            }
            self.0.replace(&to, &target).await
        }
        .await;
        if r.is_err() && to != target {
            let _ = raw.remove(to).await;
        }
        r
    }
}
