//! One way to work with files, whether they are here, on a machine with SSH, or on a server of a panel.

pub mod airlink;
pub mod local;
pub mod sftp;

use crate::error::{Result, err};
use bytes::Bytes;
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use std::pin::Pin;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Place {
    Local,
    /// A saved host, also the one of a virtual machine.
    Host {
        id: String,
    },
    /// A server or website of a panel.
    Server {
        panel: String,
        id: String,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    File,
    Dir,
    Link,
    Other,
}
#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    /// Of a link: whether it leads to a folder.
    pub dir: bool,
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: u64,
    pub mode: Option<u32>,
}
/// What a copy takes over from its source.
#[derive(Clone, Copy, Debug, Default)]
pub struct Meta {
    pub mode: Option<u32>,
    pub modified: Option<u64>,
}
pub type Body = Pin<Box<dyn Stream<Item = Result<Bytes>> + Send>>;
pub type Progress = Arc<dyn Fn(u64) + Send + Sync>;

/// Paths use slashes everywhere. Nothing here follows a link when it deletes.
#[async_trait::async_trait]
pub trait Files: Send + Sync {
    /// The folder to begin in.
    async fn home(&self) -> Result<String>;
    async fn list(&self, dir: &str) -> Result<Vec<Entry>>;
    /// Follows links.
    async fn stat(&self, path: &str) -> Result<Entry>;
    /// Also creates missing folders above. An existing one is fine.
    async fn mkdir(&self, path: &str) -> Result<()>;
    /// Never replaces anything.
    async fn rename(&self, from: &str, to: &str) -> Result<()>;
    /// Returns what `restore` needs to bring it back, where a recycle bin exists.
    async fn remove(&self, paths: &[String]) -> Result<Vec<String>>;
    async fn restore(&self, _ids: &[String]) -> Result<()> {
        Err(err("unsupported"))
    }
    async fn chmod(&self, path: &str, mode: u32) -> Result<()>;
    async fn read(&self, path: &str) -> Result<(u64, Body)>;
    /// Writes exactly `size` bytes next to the target and replaces it in one step at the end.
    async fn write(&self, path: &str, size: u64, meta: Meta, body: Body, progress: Progress) -> Result<()>;
    /// Packs names of one folder into a new archive there.
    async fn archive(&self, dir: &str, names: &[String], target: &str) -> Result<()>;
    async fn extract(&self, path: &str, dir: &str) -> Result<()>;
    /// Paths below a folder whose name contains the text, at most a few hundred.
    async fn search(&self, dir: &str, text: &str) -> Result<Vec<String>>;
    fn local(&self) -> bool {
        false
    }
}
pub type Fs = Arc<dyn Files>;

/// Name of an unfinished file.
pub(crate) fn part(path: &str) -> String {
    let (dir, name) = (crate::util::parent(path), crate::util::base(path));
    let short: String = name.chars().take(60).collect();
    crate::util::join(dir, &format!(".{short}.{}.part", hex::encode(crate::util::random::<4>())))
}
/// The file was longer or shorter than announced, so it changed while it was read.
pub(crate) fn changed() -> crate::error::Error {
    err("file_changed")
}

/// How an archive is unpacked, by its name.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Packed {
    Tar,
    Zip,
}
pub(crate) fn packed(name: &str) -> Result<Packed> {
    let n = name.to_lowercase();
    let tar = [".tar", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tbz2", ".tar.zst", ".tzst"];
    if tar.iter().any(|e| n.ends_with(e)) {
        Ok(Packed::Tar)
    } else if n.ends_with(".zip") || n.ends_with(".jar") {
        Ok(Packed::Zip)
    } else {
        Err(err("unsupported_format"))
    }
}
