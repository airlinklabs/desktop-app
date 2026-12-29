//! Open terminals: shells over SSH, shells of this computer, and consoles of a panel.

use crate::error::{Error, Result, err, fail};
use crate::util::{id, lock};
use bytes::Bytes;
use russh::ChannelMsg;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

/// What a terminal sends to the interface.
pub enum Out {
    Data(Bytes),
    Note(Note),
}
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum Note {
    /// Old output is through. From here on input makes sense.
    Live,
    /// A message of a server console, in the words of the node.
    Console {
        message: serde_json::Value,
    },
    /// How a console is connected: connecting, direct, relay or offline.
    Link {
        link: &'static str,
    },
    /// The one who shares a terminal cannot be reached yet.
    Far,
    /// Waiting for the one who shares it to agree
    Asked,
    /// Somebody else decides about the size of this terminal.
    Size {
        cols: u16,
        rows: u16,
    },
    /// Whether typing does anything
    Write {
        on: bool,
    },
    /// A new picture follows, the old one is out of date.
    Fresh,
    Closed {
        error: Option<Error>,
        code: Option<u32>,
    },
}
pub type Sink = Arc<dyn Fn(Out) + Send + Sync>;
pub enum In {
    Data(Bytes),
    Size(u16, u16),
}

/// Stops reading while the interface still has this much to draw, so `cat` of a huge file neither fills the
/// memory nor delays Ctrl+C.
const WINDOW: usize = 2 << 20;
#[derive(Default)]
pub struct Flow {
    waiting: AtomicUsize,
    moved: Notify,
}
impl Flow {
    fn sent(&self, n: usize) {
        self.waiting.fetch_add(n, Ordering::AcqRel);
    }
    fn full(&self) -> bool {
        self.waiting.load(Ordering::Acquire) > WINDOW
    }
    fn drawn(&self, n: usize) {
        let _ = self.waiting.try_update(Ordering::AcqRel, Ordering::Acquire, |v| Some(v.saturating_sub(n)));
        self.moved.notify_waiters();
    }
    pub async fn room(&self) {
        loop {
            let moved = self.moved.notified();
            if !self.full() {
                return;
            }
            moved.await;
        }
    }
}

struct Session {
    tx: mpsc::Sender<In>,
    flow: Arc<Flow>,
    stop: CancellationToken,
}
#[derive(Default)]
pub struct Sessions {
    open: Mutex<HashMap<String, Session>>,
}
/// The side of a session that does the work.
pub struct Work {
    pub id: String,
    pub rx: mpsc::Receiver<In>,
    pub out: Output,
    pub stop: CancellationToken,
}
#[derive(Clone)]
pub struct Output {
    sink: Sink,
    pub flow: Arc<Flow>,
}
impl Output {
    pub fn data(&self, b: Bytes) {
        self.flow.sent(b.len());
        (self.sink)(Out::Data(b));
    }
    pub fn note(&self, n: Note) {
        (self.sink)(Out::Note(n));
    }
}
impl Sessions {
    pub fn add(self: &Arc<Self>, sink: Sink) -> Work {
        let (tx, rx) = mpsc::channel(256);
        let (flow, stop, id) = (Arc::new(Flow::default()), CancellationToken::new(), id());
        lock(&self.open).insert(id.clone(), Session { tx, flow: flow.clone(), stop: stop.clone() });
        Work { id, rx, out: Output { sink, flow }, stop }
    }
    pub fn count(&self) -> usize {
        lock(&self.open).len()
    }
    pub async fn send(&self, id: &str, m: In) -> Result<()> {
        let tx = lock(&self.open).get(id).map(|s| s.tx.clone()).ok_or_else(|| err("session_closed"))?;
        tx.send(m).await.map_err(|_| err("session_closed"))
    }
    pub fn drawn(&self, id: &str, n: usize) {
        if let Some(s) = lock(&self.open).get(id) {
            s.flow.drawn(n);
        }
    }
    pub fn close(&self, id: &str) {
        if let Some(s) = lock(&self.open).remove(id) {
            s.stop.cancel();
        }
    }
    pub fn close_all(&self) {
        for (_, s) in lock(&self.open).drain() {
            s.stop.cancel();
        }
    }
    /// Runs the work until it ends by itself or the interface closes the session.
    pub fn run<F>(self: &Arc<Self>, w: Work, f: impl FnOnce(mpsc::Receiver<In>, Output) -> F) -> String
    where
        F: Future<Output = Result<Option<u32>>> + Send + 'static,
    {
        let (all, id, out, stop) = (self.clone(), w.id.clone(), w.out.clone(), w.stop);
        let job = f(w.rx, w.out);
        tokio::spawn(async move {
            tokio::select! {
                () = stop.cancelled() => {}
                r = job => {
                    lock(&all.open).remove(&id);
                    let (error, code) = match r { Ok(c) => (None, c), Err(e) => (Some(e), None) };
                    out.note(Note::Closed { error, code });
                }
            }
        });
        w.id
    }
}

/// A shell on another machine.
pub async fn shell(
    conn: Arc<crate::ssh::Conn>,
    size: (u16, u16),
    startup: String,
    mut rx: mpsc::Receiver<In>,
    out: Output,
) -> Result<Option<u32>> {
    let ch = conn.handle.channel_open_session().await?;
    ch.request_pty(false, "xterm-256color", size.0.into(), size.1.into(), 0, 0, &[]).await?;
    let _ = ch.set_env(false, "COLORTERM", "truecolor").await;
    ch.request_shell(true).await?;
    let (mut read, write) = ch.split();
    out.note(Note::Live);
    if !startup.trim().is_empty() {
        write.data_bytes(format!("{}\n", startup.trim_end())).await?;
    }
    let input = async {
        while let Some(m) = rx.recv().await {
            match m {
                In::Data(b) => write.data_bytes(b).await?,
                In::Size(c, r) => write.window_change(c.into(), r.into(), 0, 0).await?,
            }
        }
        std::future::pending::<Result<Option<u32>>>().await
    };
    let output = async {
        let mut code = None;
        let mut proper = false;
        loop {
            out.flow.room().await;
            match read.wait().await {
                Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => out.data(data),
                Some(ChannelMsg::ExitStatus { exit_status }) => {
                    code = Some(exit_status);
                    proper = true;
                }
                Some(ChannelMsg::ExitSignal { .. } | ChannelMsg::Eof | ChannelMsg::Close) => proper = true,
                Some(ChannelMsg::Failure) => return Err(err("shell_refused")),
                Some(_) => {}
                None => return if proper { Ok(code) } else { Err(err("connection_lost")) },
            }
        }
    };
    // `conn` stays borrowed until the end, which keeps the connection open.
    tokio::select! { r = input => r, r = output => r }
}

/// Android gives apps no shell worth the name.
#[cfg(target_os = "android")]
pub fn local(_: &Arc<Sessions>, _: (u16, u16), _: Sink) -> Result<String> {
    Err(err("unsupported"))
}
/// A shell on this computer.
#[cfg(not(target_os = "android"))]
pub fn local(sessions: &Arc<Sessions>, size: (u16, u16), sink: Sink) -> Result<String> {
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};
    use std::io::{Read, Write};
    let bad = |e: &dyn std::fmt::Display| fail("local_shell", e);
    let dim = |(cols, rows): (u16, u16)| PtySize { rows, cols, pixel_width: 0, pixel_height: 0 };
    let pty = native_pty_system().openpty(dim(size)).map_err(|e| bad(&e))?;
    let mut cmd = if cfg!(windows) {
        let mut c = CommandBuilder::new("powershell.exe");
        c.arg("-NoLogo");
        c
    } else {
        CommandBuilder::new_default_prog()
    };
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    if let Some(h) = dirs::home_dir() {
        cmd.cwd(h);
    }
    let mut child = pty.slave.spawn_command(cmd).map_err(|e| bad(&e))?;
    drop(pty.slave);
    let mut read = pty.master.try_clone_reader().map_err(|e| bad(&e))?;
    let mut write = pty.master.take_writer().map_err(|e| bad(&e))?;
    let mut killer = child.clone_killer();
    let w = sessions.add(sink);
    let (stop, out) = (w.stop.clone(), w.out.clone());
    out.note(Note::Live);
    let (tx, mut chunks) = mpsc::channel::<Bytes>(16);
    std::thread::spawn(move || {
        let mut buf = vec![0; 64 << 10];
        while let Ok(n @ 1..) = read.read(&mut buf) {
            if tx.blocking_send(Bytes::copy_from_slice(&buf[..n])).is_err() {
                break;
            }
        }
    });
    let (done, ended) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = done.send(child.wait().map(|s| s.exit_code()));
    });
    tokio::spawn(async move {
        stop.cancelled().await;
        let _ = killer.kill();
    });
    Ok(sessions.run(w, |mut rx, out| async move {
        let master = Mutex::new(pty.master);
        let input = async {
            while let Some(m) = rx.recv().await {
                match m {
                    // Terminals of this computer take input at once, there is nothing to wait for.
                    In::Data(b) => write.write_all(&b).and_then(|()| write.flush())?,
                    In::Size(c, r) => {
                        lock(&master).resize(dim((c, r))).map_err(|e| fail("local_shell", e))?
                    }
                }
            }
            std::future::pending::<Result<Option<u32>>>().await
        };
        let output = async {
            // On Windows the reader never ends by itself, so the end of the program counts.
            let mut ended = ended;
            loop {
                out.flow.room().await;
                tokio::select! {
                    biased;
                    b = chunks.recv() => match b {
                        Some(b) => out.data(b),
                        None => return Ok((&mut ended).await.ok().and_then(|r| r.ok())),
                    },
                    c = &mut ended => {
                        while let Ok(Some(b)) =
                            tokio::time::timeout(std::time::Duration::from_millis(100), chunks.recv()).await
                        {
                            out.data(b);
                        }
                        return Ok(c.ok().and_then(|r| r.ok()));
                    }
                }
            }
        };
        tokio::select! { r = input => r, r = output => r }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn slow_interface_stops_the_reader() {
        let f = Arc::new(Flow::default());
        f.room().await;
        f.sent(WINDOW + 1);
        let g = f.clone();
        let t = tokio::spawn(async move { g.room().await });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(!t.is_finished());
        f.drawn(10);
        t.await.unwrap();
        f.drawn(usize::MAX);
        assert_eq!(f.waiting.load(Ordering::Relaxed), 0);
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn shell_of_this_computer() {
        let s = Arc::new(Sessions::default());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sink: Sink = Arc::new(move |o| {
            let _ = tx.send(match o {
                Out::Data(b) => String::from_utf8_lossy(&b).into_owned(),
                Out::Note(n) => serde_json::to_string(&n).unwrap(),
            });
        });
        let id = local(&s, (80, 24), sink).unwrap();
        s.send(&id, In::Size(100, 30)).await.unwrap();
        s.send(&id, In::Data("echo a$((20+22))b; exit 3\n".into())).await.unwrap();
        let mut all = String::new();
        while let Some(t) = rx.recv().await {
            all += &t;
            if t.contains("closed") {
                break;
            }
        }
        assert!(all.contains("a42b") && all.contains("\"code\":3"), "{all}");
        assert_eq!(s.count(), 0);
    }
}
