//! Copies files and folders between any two places, several at once, without storing them here in between.

use crate::ask::{Asker, Event, Kind as Ask};
use crate::error::{Error, Result, err};
use crate::files::{Body, Entry, Fs, Kind, Meta, Place, Progress, part};
use crate::util::{base, id, join, local_name, lock, now, parent};
use futures_util::{FutureExt, StreamExt};
use serde::Serialize;
use serde_json::json;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

/// Files at once within one transfer, and in all of them together.
const EACH: usize = 6;
const ALL: usize = 12;
const DEPTH: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Scanning,
    Asking,
    Running,
    Done,
    Failed,
    Cancelled,
}
#[derive(Clone, Debug, Serialize)]
pub struct Problem {
    pub path: String,
    pub error: Error,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub id: String,
    pub label: String,
    /// Whether more than this one was picked.
    pub more: bool,
    pub from: Place,
    pub to: Place,
    pub target: String,
    pub state: State,
    pub files: u64,
    pub files_done: u64,
    pub bytes: u64,
    pub bytes_done: u64,
    /// Bytes per second over the last seconds.
    pub speed: u64,
    pub skipped: u64,
    pub problems: Vec<Problem>,
    pub error: Option<Error>,
    /// Where the files ended up, for whoever wants to open them.
    pub results: Vec<String>,
    pub started: u64,
    /// Work for the app itself, such as opening a file. Not shown in the list.
    pub quiet: bool,
}
pub struct Request {
    pub from: (Place, Fs),
    pub paths: Vec<String>,
    pub to: (Place, Fs),
    pub dir: String,
    /// Delete the sources of what arrived.
    pub cut: bool,
    pub quiet: bool,
}
struct Job {
    stop: CancellationToken,
    view: Arc<Mutex<View>>,
}
pub struct Transfers {
    asker: Arc<Asker>,
    slots: Arc<Semaphore>,
    jobs: Mutex<HashMap<String, Job>>,
}
struct Item {
    from: String,
    to: String,
    entry: Entry,
}
#[derive(Default)]
struct Plan {
    dirs: Vec<String>,
    files: Vec<Item>,
}

/// `name.txt` becomes `name (2).txt`.
pub fn other_name(name: &str, taken: &HashSet<String>) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    (2u32..).map(|n| format!("{stem} ({n}){ext}")).find(|n| !taken.contains(n)).unwrap_or_default()
}

impl Transfers {
    pub fn new(asker: Arc<Asker>) -> Self {
        Self { asker, slots: Arc::new(Semaphore::new(ALL)), jobs: Mutex::default() }
    }
    pub fn list(&self) -> Vec<View> {
        let mut l: Vec<_> = lock(&self.jobs).values().map(|j| lock(&j.view).clone()).collect();
        l.retain(|v| !v.quiet);
        l.sort_by_key(|v| v.started);
        l
    }
    pub fn active(&self) -> usize {
        let on = |s| matches!(s, State::Scanning | State::Asking | State::Running);
        lock(&self.jobs).values().filter(|j| on(lock(&j.view).state)).count()
    }
    pub fn cancel(&self, id: &str) {
        if let Some(j) = lock(&self.jobs).get(id) {
            j.stop.cancel();
        }
    }
    /// Forgets everything that ended.
    pub fn clear(&self) {
        lock(&self.jobs)
            .retain(|_, j| matches!(lock(&j.view).state, State::Scanning | State::Asking | State::Running));
    }
    /// Starts at once and returns the state so far. `Event::Transfer` tells how it goes on.
    pub fn start(self: &Arc<Self>, r: Request) -> (View, tokio::task::JoinHandle<View>) {
        let label = r.paths.first().map(|p| base(p).to_owned()).unwrap_or_default();
        let view = View {
            id: id(),
            label,
            more: r.paths.len() > 1,
            from: r.from.0.clone(),
            to: r.to.0.clone(),
            target: r.dir.clone(),
            state: State::Scanning,
            files: 0,
            files_done: 0,
            bytes: 0,
            bytes_done: 0,
            speed: 0,
            skipped: 0,
            problems: vec![],
            error: None,
            results: vec![],
            started: now(),
            quiet: r.quiet,
        };
        let (stop, shared) = (CancellationToken::new(), Arc::new(Mutex::new(view.clone())));
        lock(&self.jobs).insert(view.id.clone(), Job { stop: stop.clone(), view: shared.clone() });
        let all = self.clone();
        let task = tokio::spawn(async move {
            let done = Arc::new(AtomicU64::new(0));
            // A mistake in here must not leave a transfer that never ends.
            let work = std::panic::AssertUnwindSafe(all.work(&r, &shared, &stop, &done))
                .catch_unwind()
                .map(|x| x.unwrap_or_else(|_| Err(err("internal"))));
            tokio::pin!(work);
            let mut tick = tokio::time::interval(Duration::from_millis(200));
            let mut past: VecDeque<u64> = VecDeque::new();
            let result = loop {
                tokio::select! {
                    r = &mut work => break r,
                    _ = tick.tick() => {
                        let n = done.load(Ordering::Relaxed);
                        past.push_back(n);
                        if past.len() > 16 {
                            past.pop_front();
                        }
                        let span = (past.len() as u64 - 1).max(1) * 200;
                        let mut v = lock(&shared);
                        v.bytes_done = n;
                        v.speed = (n - past[0]) * 1000 / span;
                        all.tell(&v);
                    }
                }
            };
            let mut v = lock(&shared);
            v.bytes_done = done.load(Ordering::Relaxed);
            v.speed = 0;
            v.state = match &result {
                _ if stop.is_cancelled() => State::Cancelled,
                Err(e) if e.is("cancelled") => State::Cancelled,
                Err(_) => State::Failed,
                Ok(()) if v.problems.is_empty() => State::Done,
                Ok(()) => State::Failed,
            };
            v.error = result.err().filter(|_| v.state == State::Failed);
            all.tell(&v);
            if v.quiet {
                lock(&all.jobs).remove(&v.id);
            }
            v.clone()
        });
        (view, task)
    }
    fn tell(&self, v: &View) {
        if !v.quiet {
            (self.asker.emit)(Event::Transfer(Box::new(v.clone())));
        }
    }

    async fn work(
        &self,
        r: &Request,
        view: &Arc<Mutex<View>>,
        stop: &CancellationToken,
        done: &Arc<AtomicU64>,
    ) -> Result<()> {
        let (from, to) = (&r.from.1, &r.to.1);
        let same = r.from.0 == r.to.0;
        let inside = |p: &String| same && (r.dir == *p || r.dir.starts_with(&join(p, "")));
        if r.paths.iter().any(inside) {
            return Err(err("into_itself"));
        }
        // Within one place a move is only a new name. What meets the same name there goes the long way below.
        let shift = same && r.cut;
        let rest: Vec<String>;
        let paths = if shift {
            let there: HashSet<String> = to.list(&r.dir).await?.into_iter().map(|e| e.name).collect();
            let (meet, free): (Vec<_>, Vec<_>) = r
                .paths
                .iter()
                .filter(|p| parent(p) != r.dir.trim_end_matches('/'))
                .cloned()
                .partition(|p| there.contains(base(p)));
            for p in free {
                if stop.is_cancelled() {
                    return Err(err("cancelled"));
                }
                let target = join(&r.dir, base(&p));
                match from.rename(&p, &target).await {
                    Ok(()) => {
                        let mut v = lock(view);
                        v.files += 1;
                        v.files_done += 1;
                        v.results.push(target);
                    }
                    Err(error) => lock(view).problems.push(Problem { path: p, error }),
                }
            }
            if meet.is_empty() {
                return Ok(());
            }
            rest = meet;
            &rest
        } else {
            &r.paths
        };
        let moved = lock(view).files_done;
        let mut plan = Plan::default();
        tokio::select! {
            () = stop.cancelled() => return Err(err("cancelled")),
            x = self.scan(r, paths, view, &mut plan) => x?,
        }
        let answer = tokio::select! {
            () = stop.cancelled() => return Err(err("cancelled")),
            x = self.conflicts(r, view, &mut plan) => x?,
        };
        {
            let mut v = lock(view);
            v.state = State::Running;
            v.files = moved + plan.files.len() as u64;
            v.bytes = plan.files.iter().map(|f| f.entry.size).sum();
            v.skipped += answer;
        }
        for d in &plan.dirs {
            if stop.is_cancelled() {
                return Err(err("cancelled"));
            }
            to.mkdir(d).await?;
        }
        futures_util::stream::iter(plan.files)
            .for_each_concurrent(EACH, |f| async move {
                if stop.is_cancelled() {
                    return;
                }
                let Ok(_slot) = self.slots.acquire().await else { return };
                let mine = Arc::new(AtomicU64::new(0));
                let work = async {
                    if shift {
                        replace(from, &f).await?;
                        done.fetch_add(f.entry.size, Ordering::Relaxed);
                        Ok(())
                    } else {
                        copy(from, to, &f, stop, done, &mine).await
                    }
                };
                match work.await {
                    Ok(()) => {
                        let mut v = lock(view);
                        v.files_done += 1;
                        // The list is for opening what arrived, so a few are enough.
                        if v.results.len() < 100 {
                            v.results.push(f.to.clone());
                        }
                    }
                    Err(_) if stop.is_cancelled() => {}
                    Err(error) => {
                        done.fetch_sub(mine.load(Ordering::Relaxed), Ordering::Relaxed);
                        let mut v = lock(view);
                        if v.problems.len() < 200 {
                            v.problems.push(Problem { path: f.from.clone(), error });
                        }
                    }
                }
            })
            .await;
        if stop.is_cancelled() {
            return Err(err("cancelled"));
        }
        // Sources only go when everything arrived.
        let clean = {
            let v = lock(view);
            v.problems.is_empty() && v.skipped == 0
        };
        if r.cut && clean {
            // Files that only got a new name are gone already.
            let mut left = vec![];
            for p in paths {
                match from.stat(p).await {
                    Err(e) if shift && e.is("file_not_found") => {}
                    _ => left.push(p.clone()),
                }
            }
            if !left.is_empty() {
                from.remove(&left).await?;
            }
        }
        Ok(())
    }
    async fn scan(
        &self,
        r: &Request,
        paths: &[String],
        view: &Arc<Mutex<View>>,
        plan: &mut Plan,
    ) -> Result<()> {
        let from = &r.from.1;
        let here = r.to.1.local();
        let mut todo = VecDeque::new();
        for p in paths {
            let e = from.stat(p).await?;
            todo.push_back((p.clone(), join(&r.dir, base(p)), e, 0));
        }
        while let Some((path, to, e, depth)) = todo.pop_front() {
            // Names of other machines can mean something else here.
            if here && !local_name(base(&path), cfg!(windows)) {
                lock(view).problems.push(Problem { path, error: err("name_not_possible") });
                continue;
            }
            match e.kind {
                // Links to folders can lead in circles.
                Kind::Link if e.dir => lock(view).skipped += 1,
                Kind::File | Kind::Link => {
                    plan.files.push(Item { from: path, to, entry: e });
                    lock(view).files = plan.files.len() as u64;
                }
                Kind::Dir if depth >= DEPTH => {
                    lock(view).problems.push(Problem { path, error: err("too_deep") });
                }
                Kind::Dir => {
                    match from.list(&path).await {
                        Ok(l) => {
                            for x in l {
                                todo.push_back((join(&path, &x.name), join(&to, &x.name), x, depth + 1));
                            }
                        }
                        Err(error) => lock(view).problems.push(Problem { path, error }),
                    }
                    plan.dirs.push(to);
                }
                Kind::Other => lock(view).skipped += 1,
            }
        }
        Ok(())
    }
    /// Looks for files that would be replaced, and asks once for all of them. Returns how many are left out.
    async fn conflicts(&self, r: &Request, view: &Arc<Mutex<View>>, plan: &mut Plan) -> Result<u64> {
        let to = &r.to.1;
        let mut there: HashMap<String, HashMap<String, Entry>> = HashMap::new();
        let mut missing: HashSet<String> = HashSet::new();
        // Folders come in the order in which they are found, so one that is missing spares all below it.
        for d in std::iter::once(r.dir.clone()).chain(plan.dirs.iter().cloned()) {
            if missing.contains(parent(&d)) && d != r.dir {
                missing.insert(d);
                continue;
            }
            match to.list(&d).await {
                Ok(l) => {
                    there.insert(d, l.into_iter().map(|e| (e.name.clone(), e)).collect());
                }
                Err(e) if e.is("file_not_found") => {
                    missing.insert(d);
                }
                Err(e) => return Err(e),
            }
        }
        let old = |to: &str| there.get(folder(to, &r.dir)).and_then(|l| l.get(base(to)));
        let double: Vec<String> =
            plan.files.iter().filter(|f| old(&f.to).is_some()).map(|f| f.to.clone()).collect();
        if double.is_empty() || r.quiet {
            return Ok(0);
        }
        // A copy into the same folder can only mean a second one.
        let twin = r.from.0 == r.to.0 && plan.files.iter().any(|f| f.from == f.to);
        let choice = if twin {
            "both".into()
        } else {
            lock(view).state = State::Asking;
            self.tell(&lock(view).clone());
            let detail = json!({
                "names": double.iter().take(5).map(|d| base(d)).collect::<Vec<_>>(),
                "count": double.len(),
                "folder": r.dir,
            });
            let label = lock(view).label.clone();
            let a = self.asker.ask(Ask::Conflict, &label, detail, vec![], false).await?;
            a.values.into_iter().next().unwrap_or_default()
        };
        match choice.as_str() {
            "replace" => Ok(0),
            "skip" => {
                plan.files.retain(|f| old(&f.to).is_none());
                Ok(double.len() as u64)
            }
            "both" => {
                let mut taken: HashMap<String, HashSet<String>> =
                    there.iter().map(|(d, l)| (d.clone(), l.keys().cloned().collect())).collect();
                for f in &plan.files {
                    taken.entry(folder(&f.to, &r.dir).into()).or_default().insert(base(&f.to).into());
                }
                for f in plan.files.iter_mut().filter(|f| old(&f.to).is_some()) {
                    let dir = folder(&f.to, &r.dir).to_owned();
                    let names = taken.entry(dir.clone()).or_default();
                    let n = other_name(base(&f.to), names);
                    f.to = join(&dir, &n);
                    names.insert(n);
                }
                Ok(0)
            }
            _ => Err(err("cancelled")),
        }
    }
}
/// Moves a file within one place. An older one steps aside first and comes back when that fails.
async fn replace(fs: &Fs, f: &Item) -> Result<()> {
    match fs.stat(&f.to).await {
        Err(e) if e.is("file_not_found") => return fs.rename(&f.from, &f.to).await,
        Err(e) => return Err(e),
        Ok(e) if e.dir => return Err(err("file_exists")),
        Ok(_) => {}
    }
    let aside = part(&f.to);
    fs.rename(&f.to, &aside).await?;
    if let Err(e) = fs.rename(&f.from, &f.to).await {
        let _ = fs.rename(&aside, &f.to).await;
        return Err(e);
    }
    fs.remove(&[aside]).await.map(|_| ())
}
/// The folder of a target, spelled as in the request.
fn folder<'a>(path: &'a str, root: &'a str) -> &'a str {
    let p = parent(path);
    if p == root.trim_end_matches('/') || (p == "/" && root == "/") { root } else { p }
}
async fn copy(
    from: &Fs,
    to: &Fs,
    f: &Item,
    stop: &CancellationToken,
    done: &Arc<AtomicU64>,
    mine: &Arc<AtomicU64>,
) -> Result<()> {
    let (size, body) = from.read(&f.from).await?;
    let halt = stop.clone();
    // An error in the stream ends the writer properly, so it cleans up after itself.
    let body: Body = Box::pin(futures_util::stream::unfold((body, halt), |(mut b, halt)| async move {
        let x = tokio::select! {
            () = halt.cancelled() => Some(Err(err("cancelled"))),
            x = b.next() => x,
        };
        x.map(|x| (x, (b, halt)))
    }));
    let (done, mine) = (done.clone(), mine.clone());
    let progress: Progress = Arc::new(move |n| {
        mine.fetch_add(n, Ordering::Relaxed);
        done.fetch_add(n, Ordering::Relaxed);
    });
    let meta = Meta { mode: f.entry.mode, modified: Some(f.entry.modified).filter(|m| *m > 0) };
    to.write(&f.to, size, meta, body, progress).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::Answer;
    use crate::files::local::Local;
    fn setup(choice: &'static str) -> (tempfile::TempDir, Arc<Transfers>) {
        let slot: Arc<Mutex<Option<Arc<Asker>>>> = Arc::default();
        let s2 = slot.clone();
        let asker = Arc::new(Asker::new(Arc::new(move |e| {
            if let Event::Question(q) = e {
                let a = lock(&s2).clone().unwrap();
                a.answer(&q.id, Some(Answer { values: vec![choice.into()], remember: false }));
            }
        })));
        *lock(&slot) = Some(asker.clone());
        let d = tempfile::tempdir().unwrap();
        for (p, t) in [("a/x.txt", "new"), ("a/sub/deep/y", "yy"), ("a/empty", ""), ("b/a/x.txt", "old")] {
            let p = d.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        (d, Arc::new(Transfers::new(asker)))
    }
    async fn run(d: &tempfile::TempDir, t: &Arc<Transfers>, from: &str, to: &str, cut: bool) -> View {
        let p = |x: &str| d.path().join(x).to_str().unwrap().replace('\\', "/");
        let fs: Fs = Arc::new(Local);
        // Two names for one place, so files are really copied.
        let other = Place::Host { id: "x".into() };
        let r = Request {
            from: (Place::Local, fs.clone()),
            paths: vec![p(from)],
            to: (if cut { other } else { Place::Local }, fs),
            dir: p(to),
            cut,
            quiet: false,
        };
        t.start(r).1.await.unwrap()
    }
    fn text(d: &tempfile::TempDir, p: &str) -> String {
        std::fs::read_to_string(d.path().join(p)).unwrap_or_else(|_| "-".into())
    }
    #[tokio::test]
    async fn replace_and_move() {
        let (d, t) = setup("replace");
        let v = run(&d, &t, "a", "b", true).await;
        assert_eq!((v.state, v.files_done, v.bytes_done), (State::Done, 3, 5), "{v:?}");
        assert_eq!(text(&d, "b/a/x.txt"), "new");
        assert_eq!(text(&d, "b/a/sub/deep/y"), "yy");
        assert!(!d.path().join("a").exists());
    }
    #[tokio::test]
    async fn skip_keeps_the_source() {
        let (d, t) = setup("skip");
        let v = run(&d, &t, "a", "b", true).await;
        assert_eq!((v.state, v.files_done, v.skipped), (State::Done, 2, 1));
        assert_eq!(text(&d, "b/a/x.txt"), "old");
        assert_eq!(text(&d, "a/x.txt"), "new");
    }
    #[tokio::test]
    async fn keep_both_and_cancel() {
        let (d, t) = setup("both");
        run(&d, &t, "a", "b", false).await;
        assert_eq!((text(&d, "b/a/x.txt"), text(&d, "b/a/x (2).txt")), ("old".into(), "new".into()));
        // A second copy in the same folder
        run(&d, &t, "a/x.txt", "a", false).await;
        assert_eq!(text(&d, "a/x (2).txt"), "new");
        let (d, t) = setup("cancel");
        assert_eq!(run(&d, &t, "a", "b", false).await.state, State::Cancelled);
        assert_eq!(text(&d, "b/a/x.txt"), "old");
        assert!(run(&d, &t, "a", "a/sub", false).await.error.unwrap().is("into_itself"));
    }
    #[test]
    fn names() {
        let t = ["a (2).txt".to_owned()].into();
        assert_eq!(other_name("a.txt", &t), "a (3).txt");
        assert_eq!(other_name(".env", &t), ".env (2)");
    }
}
