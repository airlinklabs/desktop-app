//! Against the OpenSSH server of this computer. Skipped where there is none.
#![cfg(unix)]
mod key;

use airlink_desktop_core::app::{App, HostInput};
use airlink_desktop_core::ask::{Answer, Event, Kind};
use airlink_desktop_core::error::{Result, err};
use airlink_desktop_core::files::{Meta, Place};
use airlink_desktop_core::keys;
use airlink_desktop_core::term::{In, Note, Out, Sink};
use airlink_desktop_core::transfer::State;
use airlink_desktop_core::vault::{Forward, ForwardKind, KeyStore};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

#[derive(Default)]
struct Memory(Mutex<Option<String>>);
impl KeyStore for Memory {
    fn get(&self) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn set(&self, v: &str) -> Result<()> {
        *self.0.lock().unwrap() = Some(v.into());
        Ok(())
    }
    fn remove(&self) -> Result<()> {
        Err(err("no"))
    }
}
struct Sshd(Child, u16);
impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}
const SSHD: &str = "/usr/sbin/sshd";
fn sshd(dir: &Path, name: &str, port: u16, allowed: &str) -> Sshd {
    let host = keys::generate(name).unwrap();
    let p = |x: &str| dir.join(format!("{name}-{x}")).to_str().unwrap().to_owned();
    std::fs::write(p("host"), &host.private).unwrap();
    std::fs::set_permissions(p("host"), std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    std::fs::write(p("allowed"), allowed).unwrap();
    let _ = std::fs::create_dir_all("/run/sshd");
    let config = format!(
        "ListenAddress 127.0.0.1:{port}\nHostKey {}\nAuthorizedKeysFile {}\nStrictModes no\nPidFile none\nUsePAM no\n\
         PasswordAuthentication no\nKbdInteractiveAuthentication no\nPermitRootLogin yes\nAllowTcpForwarding yes\n\
         Subsystem sftp internal-sftp\nMaxSessions 100\n",
        p("host"),
        p("allowed")
    );
    std::fs::write(p("config"), config).unwrap();
    let c = Command::new(SSHD).args(["-D", "-e", "-f", &p("config")]).stderr(Stdio::null()).spawn().unwrap();
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    Sshd(c, port)
}
struct Setup {
    app: Arc<App>,
    asked: Arc<Mutex<Vec<Kind>>>,
    /// What to do with files that exist already
    choice: Arc<Mutex<String>>,
    dir: tempfile::TempDir,
    server: Sshd,
    host: String,
    public: String,
}
/// An app that trusts new hosts, with a saved host and a key for it.
async fn setup() -> Option<Setup> {
    if !Path::new(SSHD).exists() {
        eprintln!("skipped: no sshd");
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let asked: Arc<Mutex<Vec<Kind>>> = Arc::default();
    let app: Arc<Mutex<Option<Arc<App>>>> = Arc::default();
    let choice = Arc::new(Mutex::new("replace".to_owned()));
    let (a2, k2, c2) = (app.clone(), asked.clone(), choice.clone());
    let emit = Arc::new(move |e: Event| {
        if let Event::Question(q) = e {
            k2.lock().unwrap().push(q.kind);
            if q.kind == Kind::Token {
                return;
            }
            let yes = Some(Answer { values: vec![c2.lock().unwrap().clone()], remember: false });
            let answer =
                if matches!(q.kind, Kind::HostNew | Kind::Conflict | Kind::TokenPin) { yes } else { None };
            a2.lock().unwrap().as_ref().unwrap().asker.answer(&q.id, answer);
        }
    });
    let x = App::new(dir.path().join("data"), dir.path().join("cache"), Box::new(Memory::default()), emit);
    *app.lock().unwrap() = Some(x.clone());
    x.vault.start().unwrap();
    x.generate_key("test").unwrap();
    let (key, public) = x.vault.read(|d| (d.keys[0].id.clone(), d.keys[0].public.clone())).unwrap();
    let server = sshd(dir.path(), "one", free_port(), &public);
    let host = x.save_host(input("one", server.1, Some(key), None)).await.unwrap();
    Some(Setup { app: x, asked, choice, dir, server, host, public })
}
fn input(name: &str, port: u16, key: Option<String>, jump: Option<String>) -> HostInput {
    let user = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap();
    HostInput {
        id: None,
        name: name.into(),
        group: String::new(),
        address: "127.0.0.1".into(),
        port,
        user,
        password: None,
        key,
        jump,
        startup: String::new(),
        favorite: false,
    }
}
fn sink() -> (Sink, mpsc::UnboundedReceiver<String>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let s: Sink = Arc::new(move |o| {
        let _ = tx.send(match o {
            Out::Data(b) => String::from_utf8_lossy(&b).into_owned(),
            Out::Note(Note::Closed { error, code }) => format!("<closed {error:?} {code:?}>"),
            Out::Note(_) => String::new(),
        });
    });
    (s, rx)
}
async fn until(rx: &mut mpsc::UnboundedReceiver<String>, text: &str) -> String {
    let mut all = String::new();
    while !all.contains(text) {
        let more = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await;
        all += &more.unwrap_or_else(|_| panic!("no {text:?} in {all:?}")).unwrap();
    }
    all
}

#[tokio::test]
async fn shells_share_a_connection_and_know_the_host() {
    let Some(s) = setup().await else { return };
    let ((a, mut ra), (b, mut rb)) = (sink(), sink());
    let (x, y) = tokio::join!(s.app.open_shell(&s.host, (91, 33), a), s.app.open_shell(&s.host, (80, 24), b));
    let (x, y) = (x.unwrap(), y.unwrap());
    s.app.sessions.send(&x, In::Data("stty size; echo p$PPID.$((1+1))\n".into())).await.unwrap();
    s.app.sessions.send(&y, In::Data("echo p$PPID.$((1+1))\n".into())).await.unwrap();
    let pid = |t: &str| t.split('p').filter_map(|p| p.split('.').next()?.parse::<u32>().ok()).next();
    let (ta, tb) = (until(&mut ra, ".2\r\n").await, until(&mut rb, ".2\r\n").await);
    assert!(ta.contains("33 91"), "{ta}");
    assert!(pid(&ta).is_some() && pid(&ta) == pid(&tb), "{ta} {tb}");
    s.app.sessions.send(&x, In::Size(100, 40)).await.unwrap();
    s.app.sessions.send(&x, In::Data("stty size; exit 4\n".into())).await.unwrap();
    let t = until(&mut ra, "<closed").await;
    assert!(t.contains("40 100") && t.contains("<closed None Some(4)>"), "{t}");
    // One question for one new host
    assert_eq!(*s.asked.lock().unwrap(), [Kind::HostNew]);
    // Ctrl+C reaches a flood of output that the interface does not keep up with.
    s.app.sessions.send(&y, In::Data("yes | head -c 200000000; echo\n".into())).await.unwrap();
    until(&mut rb, "y\r\ny").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut queued = 0;
    while let Ok(t) = rb.try_recv() {
        queued += t.len();
    }
    assert!(queued < 4 << 20, "{queued} bytes piled up");
}

#[tokio::test]
async fn changed_host_key_is_refused() {
    let Some(mut s) = setup().await else { return };
    s.app.conn(&s.host).await.unwrap();
    s.app.close_host(&s.host).await;
    s.app.conn(&s.host).await.unwrap();
    assert_eq!(s.asked.lock().unwrap().len(), 1);
    s.app.close_host(&s.host).await;
    let port = s.server.1;
    let _ = s.server.0.kill();
    let _ = s.server.0.wait();
    s.server = sshd(s.dir.path(), "other", port, &s.public);
    let e = s.app.conn(&s.host).await.err().unwrap();
    assert!(e.is("host_key_rejected"), "{e}");
    assert_eq!(*s.asked.lock().unwrap(), [Kind::HostNew, Kind::HostChanged]);
}

#[tokio::test]
async fn files_and_transfers() {
    let Some(s) = setup().await else { return };
    let there = Place::Host { id: s.host.clone() };
    let fs = s.app.fs(&there).await.unwrap();
    let root = s.dir.path().join("work");
    std::fs::create_dir_all(root.join("src/sub")).unwrap();
    let p = |x: &str| root.join(x).to_str().unwrap().to_owned();
    // Not a multiple of any block size
    let big: Vec<u8> = (0..30_000_123u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    std::fs::write(p("src/big"), &big).unwrap();
    std::fs::write(p("src/empty"), "").unwrap();
    std::fs::write(p("src/sub/it's $(x).sh"), "#!/bin/sh").unwrap();
    std::fs::set_permissions(p("src/sub/it's $(x).sh"), std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .unwrap();
    std::os::unix::fs::symlink(".", p("src/loop")).unwrap();
    // Up, across from the server to itself, and down again
    for (from, src, to, dir) in [
        (Place::Local, "src", there.clone(), "up"),
        (there.clone(), "up/src", there.clone(), "side"),
        (there.clone(), "side/src", Place::Local, "down"),
    ] {
        let (a, b) = (s.app.fs(&from).await.unwrap(), s.app.fs(&to).await.unwrap());
        b.mkdir(&p(dir)).await.unwrap();
        let r = airlink_desktop_core::transfer::Request {
            from: (from, a),
            paths: vec![p(src)],
            to: (to, b),
            dir: p(dir),
            cut: false,
            quiet: false,
        };
        let v = s.app.transfers.start(r).1.await.unwrap();
        assert_eq!(
            (v.state, v.files_done, v.bytes_done),
            (State::Done, 3, big.len() as u64 + 9),
            "{:?}",
            v.problems
        );
        assert!(std::fs::read(p(&format!("{dir}/src/big"))).unwrap() == big, "{dir}");
        let m = std::fs::metadata(p(&format!("{dir}/src/sub/it's $(x).sh"))).unwrap();
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o777, 0o755);
        assert_eq!(std::fs::metadata(p(&format!("{dir}/src/big"))).unwrap().len(), big.len() as u64);
        let rest: Vec<_> =
            std::fs::read_dir(p(&format!("{dir}/src"))).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(rest.len(), 3, "{rest:?}");
    }
    // Moving onto the same names asks, joins folders, and keeps what is left out.
    std::fs::create_dir_all(p("m/to/d")).unwrap();
    std::fs::create_dir_all(p("m/d")).unwrap();
    for (f, x) in
        [("m/a", "new"), ("m/to/a", "old"), ("m/d/x", "x"), ("m/d/y", "y"), ("m/to/d/x", "old"), ("m/b", "b")]
    {
        std::fs::write(p(f), x).unwrap();
    }
    let shift = async |choice: &str| {
        *s.choice.lock().unwrap() = choice.into();
        let r = airlink_desktop_core::transfer::Request {
            from: (there.clone(), fs.clone()),
            paths: vec![p("m/a"), p("m/d"), p("m/b")],
            to: (there.clone(), fs.clone()),
            dir: p("m/to"),
            cut: true,
            quiet: false,
        };
        s.app.transfers.start(r).1.await.unwrap()
    };
    let v = shift("skip").await;
    assert_eq!((v.state, v.skipped), (State::Done, 2), "{v:?}");
    let text = |f: &str| std::fs::read_to_string(p(f)).unwrap_or_default();
    assert_eq!(
        [text("m/a"), text("m/to/a"), text("m/to/b"), text("m/to/d/y"), text("m/d/x")],
        ["new", "old", "b", "y", "x"]
    );
    std::fs::write(p("m/b"), "b2").unwrap();
    let v = shift("replace").await;
    assert_eq!((v.state, v.skipped, v.files_done), (State::Done, 0, 3), "{v:?}");
    assert_eq!([text("m/to/a"), text("m/to/b"), text("m/to/d/x")], ["new", "b2", "x"]);
    let names = |d: &str| std::fs::read_dir(p(d)).unwrap().count();
    assert_eq!((names("m"), names("m/to"), names("m/to/d")), (1, 3, 2));
    // Links
    let l = fs.list(&p("src")).await.unwrap();
    assert!(l.iter().any(|e| e.name == "loop" && e.dir));
    // Editing keeps the mode, and a change by somebody else is noticed.
    let f = p("up/src/sub/it's $(x).sh");
    let t = s.app.read_text(&there, &f).await.unwrap();
    let e2 = s.app.write_text(&there, &f, "echo changed".into(), Some(&t.etag)).await.unwrap();
    assert_ne!(e2, t.etag);
    assert!(
        s.app.write_text(&there, &f, "x".into(), Some(&t.etag)).await.unwrap_err().is("file_changed_there")
    );
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&f).unwrap().permissions()) & 0o777,
        0o755
    );
    assert!(s.app.read_text(&there, &p("src/big")).await.is_err());
    // A link stays a link.
    std::fs::write(p("real"), "1").unwrap();
    std::os::unix::fs::symlink("real", p("link")).unwrap();
    s.app.write_text(&there, &p("link"), "2".into(), None).await.unwrap();
    assert!(std::fs::symlink_metadata(p("link")).unwrap().is_symlink());
    assert_eq!(std::fs::read_to_string(p("real")).unwrap(), "2");
    // Pack, unpack, search, rename, delete
    fs.archive(&p("up/src"), &["sub".into(), "empty".into()], "it's.tar.gz").await.unwrap();
    assert!(fs.archive(&p("up/src"), &["sub".into()], "it's.tar.gz").await.unwrap_err().is("file_exists"));
    fs.mkdir(&p("out/a/b")).await.unwrap();
    fs.extract(&p("up/src/it's.tar.gz"), &p("out/a/b")).await.unwrap();
    assert!(Path::new(&p("out/a/b/sub/it's $(x).sh")).exists());
    assert_eq!(fs.search(&p("out"), "IT'S $(").await.unwrap(), [p("out/a/b/sub/it's $(x).sh")]);
    assert!(fs.search(&p("out"), "*").await.unwrap().is_empty());
    assert!(fs.rename(&p("out"), &p("up")).await.unwrap_err().is("file_exists"));
    std::os::unix::fs::symlink(p("src"), p("out/outside")).unwrap();
    fs.remove(&[p("out")]).await.unwrap();
    assert!(!Path::new(&p("out")).exists() && Path::new(&p("src/big")).exists());
    // A stream that ends early leaves the old file and no rest.
    std::fs::write(p("keep"), "old").unwrap();
    let before = std::fs::read_dir(&root).unwrap().count();
    let short = Box::pin(futures_util::stream::iter([Ok("abc".into()), Err(err("cancelled"))]));
    assert!(fs.write(&p("keep"), 100, Meta::default(), short, Arc::new(|_| {})).await.is_err());
    assert_eq!(
        (std::fs::read_to_string(p("keep")).unwrap().as_str(), std::fs::read_dir(&root).unwrap().count()),
        ("old", before)
    );
    // A program of this computer saves, and the change arrives.
    std::fs::write(p("note.txt"), "a").unwrap();
    let copy = s.app.edit(there.clone(), p("note.txt"), false).await.unwrap();
    let script = p("up/src/sub/it's $(x).sh");
    assert!(s.app.edit(there.clone(), script.clone(), true).await.is_ok());
    assert!(s.app.edit(there, script, false).await.unwrap_err().is("not_opened"));
    std::fs::write(copy, "saved here").unwrap();
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if std::fs::read_to_string(p("note.txt")).unwrap() == "saved here" {
            return;
        }
    }
    panic!("the change did not arrive");
}

/// Answers every line with the same line in capitals.
async fn echo() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut b = [0; 5];
                while s.read_exact(&mut b).await.is_ok() {
                    b.make_ascii_uppercase();
                    s.write_all(&b).await.unwrap();
                }
            });
        }
    });
    port
}
async fn talks(s: &mut TcpStream) -> bool {
    let mut b = [0; 5];
    let work = async { s.write_all(b"hello").await.is_ok() && s.read_exact(&mut b).await.is_ok() };
    tokio::time::timeout(Duration::from_secs(5), work).await.unwrap_or(false) && &b == b"HELLO"
}
#[tokio::test]
async fn ports_and_jumps() {
    let Some(s) = setup().await else { return };
    let key = s.app.vault.read(|d| d.keys[0].id.clone()).unwrap();
    // The second server is reached through the first.
    let second = sshd(s.dir.path(), "two", free_port(), &s.public);
    let two = s.app.save_host(input("two", second.1, Some(key), Some(s.host.clone()))).await.unwrap();
    let echo = echo().await;
    let ports = [free_port(), free_port(), free_port()];
    for (i, kind) in [ForwardKind::Local, ForwardKind::Remote, ForwardKind::Dynamic].into_iter().enumerate() {
        let f = Forward {
            id: String::new(),
            name: format!("f{i}"),
            kind,
            host: two.clone(),
            bind_address: String::new(),
            bind_port: ports[i],
            address: "127.0.0.1".into(),
            port: echo,
        };
        s.app.save_forward(f).unwrap();
    }
    let ids: Vec<_> = s.app.vault.read(|d| d.forwards.iter().map(|f| f.id.clone()).collect()).unwrap();
    ids.iter().for_each(|i| s.app.start_forward(i).unwrap());
    let on = || s.app.forwards.list().iter().filter(|v| format!("{:?}", v.state) == "On").count();
    for _ in 0..100 {
        if on() == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(on(), 3, "{:?}", s.app.forwards.list());
    for p in &ports[..2] {
        assert!(talks(&mut TcpStream::connect(("127.0.0.1", *p)).await.unwrap()).await);
    }
    let mut c = TcpStream::connect(("127.0.0.1", ports[2])).await.unwrap();
    c.write_all(&[5, 1, 0]).await.unwrap();
    let mut r = [0; 2];
    c.read_exact(&mut r).await.unwrap();
    let mut ask = vec![5, 1, 0, 3, 9];
    ask.extend(b"localhost");
    ask.extend(echo.to_be_bytes());
    c.write_all(&ask).await.unwrap();
    let mut r = [0; 10];
    c.read_exact(&mut r).await.unwrap();
    assert!(r[1] == 0 && talks(&mut c).await);
    // Off means closed, also for open connections.
    ids.iter().for_each(|i| s.app.forwards.stop(i));
    assert!(!talks(&mut c).await);
    tokio::time::sleep(Duration::from_millis(300)).await;
    for p in ports {
        assert!(TcpStream::connect(("127.0.0.1", p)).await.is_err(), "{p} is still open");
    }
    // A loop of jumps ends with an error instead of waiting forever.
    let mut i = input("one", s.server.1, None, Some(two));
    i.id = Some(s.host.clone());
    s.app.save_host(i).await.unwrap();
    s.app.close_host(&s.host).await;
    let r = tokio::time::timeout(Duration::from_secs(5), s.app.conn(&s.host)).await.unwrap();
    assert!(r.is_err_and(|e| e.is("jump_loop")));
}

/// The server checks the signatures, so they are right in the eyes of OpenSSH.
#[tokio::test]
async fn signs_in_with_a_security_key() {
    let Some(s) = setup().await else { return };
    for (n, (algorithm, verify)) in [(-8, false), (-7, false), (-8, true)].into_iter().enumerate() {
        let k = key::Key::new(key::Model { pin: None, algorithm, ..key::YUBIKEY });
        let k = if verify { key::Key::new(key::YUBIKEY) } else { k };
        s.app.ssh.fido.set_reader(key::Ports::with(&[&k]).reader());
        let name = format!("token{n}");
        *s.choice.lock().unwrap() = "123456".into();
        s.app.token_key(&name, verify).await.unwrap();
        let (id, public, private) = s
            .app
            .vault
            .read(|d| d.keys.last().map(|k| (k.id.clone(), k.public.clone(), k.private.clone())))
            .unwrap()
            .unwrap();
        assert!(public.starts_with(if algorithm == -8 { "sk-ssh-ed25519@" } else { "sk-ecdsa-sha2-" }));
        // The file is one of OpenSSH.
        let file = s.dir.path().join(&name);
        std::fs::write(&file, &private).unwrap();
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        let out = Command::new("ssh-keygen").arg("-y").arg("-f").arg(&file).output().unwrap();
        let theirs = String::from_utf8(out.stdout).unwrap();
        assert_eq!(theirs.split(' ').nth(1).map(str::trim), public.split(' ').nth(1));
        // After the PIN this one takes the touch for granted.
        assert!(verify || k.touches() == 1);

        let allowed = format!("{}{public}", if verify { "verify-required " } else { "" });
        let server = sshd(s.dir.path(), &name, free_port(), &allowed);
        let host = s.app.save_host(input(&name, server.1, Some(id.clone()), None)).await.unwrap();
        let (out, mut rx) = sink();
        let shell = s.app.open_shell(&host, (80, 24), out).await.unwrap();
        s.app.sessions.send(&shell, In::Data("echo in$((1+1))\n".into())).await.unwrap();
        until(&mut rx, "in2").await;
        let touches = k.touches();
        assert!(verify || touches == 2);

        // A server that does not know the key costs no touch.
        let stranger = s.app.save_host(input("stranger", s.server.1, Some(id), None)).await.unwrap();
        let (out, _rx) = sink();
        assert!(s.app.open_shell(&stranger, (80, 24), out).await.is_err());
        assert_eq!(k.touches(), touches);
        // Another security key does not help.
        s.app.ssh.close(&host).await;
        s.app.ssh.fido.set_reader(key::Ports::with(&[&key::Key::new(key::YUBIKEY)]).reader());
        let (out, _rx) = sink();
        let e = s.app.open_shell(&host, (80, 24), out).await.unwrap_err();
        assert!(e.is("token_other"), "{e}");
    }
}
