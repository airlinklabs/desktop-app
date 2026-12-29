use super::{Body, Entry, Files, Kind, Meta, Packed, Progress, changed, packed, part};
use crate::error::{Result, err};
use crate::util::{base, join, local_name};
use bytes::Bytes;
use futures_util::StreamExt;
use std::fs::Metadata;
use std::time::{Duration, UNIX_EPOCH};
use tokio::fs;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub struct Local;
const CHUNK: usize = 256 << 10;

fn mode(_m: &Metadata) -> Option<u32> {
    #[cfg(unix)]
    return Some(std::os::unix::fs::MetadataExt::mode(_m) & 0o7777);
    #[cfg(not(unix))]
    None
}
fn entry(name: String, m: &Metadata) -> Entry {
    let t = m.file_type();
    Entry {
        name,
        kind: if t.is_symlink() {
            Kind::Link
        } else if t.is_dir() {
            Kind::Dir
        } else if t.is_file() {
            Kind::File
        } else {
            Kind::Other
        },
        dir: t.is_dir(),
        size: if t.is_dir() { 0 } else { m.len() },
        modified: m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64),
        mode: mode(m),
    }
}
/// `C:` alone means the current folder of that drive on Windows, not its root.
fn path(p: &str) -> String {
    if cfg!(windows) && p.len() == 2 && p.ends_with(':') { format!("{p}/") } else { p.into() }
}

async fn run(program: &str, dir: &str, args: &[String]) -> Result<()> {
    let mut c = tokio::process::Command::new(program);
    c.args(args).current_dir(path(dir)).stdin(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let o = c.output().await?;
    if o.status.success() {
        return Ok(());
    }
    Err(crate::error::fail(
        "archive_failed",
        String::from_utf8_lossy(&o.stderr).chars().take(300).collect::<String>(),
    ))
}
async fn tar(dir: &str, args: &[String]) -> Result<()> {
    run("tar", dir, args).await
}

#[async_trait::async_trait]
impl Files for Local {
    fn local(&self) -> bool {
        true
    }
    async fn home(&self) -> Result<String> {
        if cfg!(target_os = "android") {
            return Ok("/storage/emulated/0".into());
        }
        let h = dirs::home_dir().ok_or_else(|| err("file_not_found"))?;
        let h = h.to_string_lossy();
        Ok(if cfg!(windows) { h.replace('\\', "/") } else { h.into_owned() })
    }
    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        if cfg!(windows) && (dir.is_empty() || dir == "/") {
            // The drives
            let mut out = vec![];
            for l in 'A'..='Z' {
                if let Ok(m) = fs::metadata(format!("{l}:/")).await {
                    out.push(Entry { size: 0, ..entry(format!("{l}:"), &m) });
                }
            }
            return Ok(out);
        }
        let mut out = vec![];
        let mut d = fs::read_dir(path(dir)).await?;
        while let Some(e) = d.next_entry().await? {
            let Ok(name) = e.file_name().into_string() else { continue };
            let Ok(m) = e.metadata().await else { continue };
            let mut x = entry(name, &m);
            if x.kind == Kind::Link
                && let Ok(t) = fs::metadata(e.path()).await
            {
                (x.dir, x.size) = (t.is_dir(), if t.is_dir() { 0 } else { t.len() });
            }
            out.push(x);
        }
        Ok(out)
    }
    async fn stat(&self, p: &str) -> Result<Entry> {
        Ok(entry(base(p).into(), &fs::metadata(path(p)).await?))
    }
    async fn mkdir(&self, p: &str) -> Result<()> {
        if !local_name(base(p), cfg!(windows)) {
            return Err(err("name_not_possible"));
        }
        Ok(fs::create_dir_all(p).await?)
    }
    async fn rename(&self, from: &str, to: &str) -> Result<()> {
        if !local_name(base(to), cfg!(windows)) {
            return Err(err("name_not_possible"));
        }
        // Only a different spelling of the same name may exist already.
        if fs::symlink_metadata(to).await.is_ok() && from.to_lowercase() != to.to_lowercase() {
            return Err(err("file_exists"));
        }
        Ok(fs::rename(from, to).await?)
    }
    async fn remove(&self, paths: &[String]) -> Result<Vec<String>> {
        for p in paths {
            if fs::symlink_metadata(p).await?.is_dir() {
                fs::remove_dir_all(p).await?;
            } else {
                fs::remove_file(p).await?;
            }
        }
        Ok(vec![])
    }
    async fn archive(&self, dir: &str, names: &[String], target: &str) -> Result<()> {
        if fs::symlink_metadata(join(dir, target)).await.is_ok() {
            return Err(err("file_exists"));
        }
        let mut a = vec!["-czf".into(), target.to_owned(), "--".into()];
        a.extend(names.iter().cloned());
        tar(dir, &a).await
    }
    async fn extract(&self, p: &str, dir: &str) -> Result<()> {
        // The tar of Windows and macOS also reads zip.
        if packed(p)? == Packed::Zip && cfg!(target_os = "linux") {
            return run("unzip", dir, &["-n".into(), "-q".into(), "--".into(), p.into()]).await;
        }
        tar(dir, &["-xkf".into(), p.into()]).await
    }
    async fn search(&self, dir: &str, text: &str) -> Result<Vec<String>> {
        let (root, text) = (dir.to_owned(), text.to_lowercase());
        let work = move || {
            let (mut out, mut todo, mut seen) = (vec![], std::collections::VecDeque::from([root]), 0);
            while let Some(d) = todo.pop_front() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let Ok(n) = e.file_name().into_string() else { continue };
                    seen += 1;
                    if n.to_lowercase().contains(&text) {
                        out.push(join(&d, &n));
                    }
                    if e.file_type().is_ok_and(|t| t.is_dir()) {
                        todo.push_back(join(&d, &n));
                    }
                }
                if out.len() >= 300 || seen > 500_000 {
                    break;
                }
            }
            out
        };
        tokio::task::spawn_blocking(work).await.map_err(|e| crate::error::fail("io", e))
    }
    async fn chmod(&self, _p: &str, _mode: u32) -> Result<()> {
        #[cfg(unix)]
        return Ok(
            fs::set_permissions(_p, std::os::unix::fs::PermissionsExt::from_mode(_mode & 0o7777)).await?
        );
        #[cfg(not(unix))]
        Err(err("unsupported"))
    }
    async fn read(&self, p: &str) -> Result<(u64, Body)> {
        let f = fs::File::open(path(p)).await?;
        let m = f.metadata().await?;
        if !m.is_file() {
            return Err(err("not_a_file"));
        }
        let size = m.len();
        let body = futures_util::stream::try_unfold((f, size), |(mut f, left)| async move {
            if left == 0 {
                return Ok(None);
            }
            let mut b = vec![0; CHUNK.min(left as usize)];
            let n = f.read(&mut b).await?;
            if n == 0 {
                return Err(changed());
            }
            b.truncate(n);
            Ok(Some((Bytes::from(b), (f, left - n as u64))))
        });
        Ok((size, Box::pin(body)))
    }
    async fn write(&self, p: &str, size: u64, meta: Meta, mut body: Body, progress: Progress) -> Result<()> {
        if !local_name(base(p), cfg!(windows)) {
            return Err(err("name_not_possible"));
        }
        // A link keeps leading to its file, which gets the new content.
        let target = match fs::canonicalize(p).await {
            Ok(t) if fs::symlink_metadata(p).await?.is_symlink() => {
                t.to_str().map(Into::into).ok_or_else(|| err("name_not_possible"))?
            }
            _ => p.to_owned(),
        };
        let old = fs::metadata(&target).await.ok();
        if old.as_ref().is_some_and(Metadata::is_dir) {
            return Err(err("is_a_folder"));
        }
        let tmp = join(crate::util::parent(&target), base(&part(&target)));
        let r: Result<()> = async {
            let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp).await?;
            let mut n = 0;
            while let Some(b) = body.next().await {
                let b = b?;
                f.write_all(&b).await?;
                n += b.len() as u64;
                progress(b.len() as u64);
            }
            f.flush().await?;
            if n != size {
                return Err(changed());
            }
            let f = f.into_std().await;
            if let Some(t) = meta.modified {
                let _ = f.set_modified(UNIX_EPOCH + Duration::from_millis(t));
            }
            drop(f);
            // Set-user bits of another machine mean nothing good here.
            let keep = old.as_ref().and_then(mode).or(meta.mode.map(|m| m & 0o777));
            if let Some(m) = keep {
                let _ = self.chmod(&tmp, m).await;
            }
            Ok(fs::rename(&tmp, &target).await?)
        }
        .await;
        if r.is_err() {
            let _ = fs::remove_file(&tmp).await;
        }
        r
    }
}
