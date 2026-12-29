//! What the core tells and asks the interface.

use crate::error::{Result, err};
use crate::util::{id, lock};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum Event {
    Question(Question),
    /// A question that no longer needs an answer.
    Withdrawn(String),
    Transfer(Box<crate::transfer::View>),
    Forward(crate::forward::View),
    /// A file that is open in another program was saved and sent back.
    Edited {
        name: String,
        error: Option<crate::error::Error>,
    },
    /// A link of a panel waits in [`crate::app::App::take_links`].
    Link,
    /// Saved data changed without a request of the interface.
    Changed,
}
pub type Emit = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    HostNew,
    HostChanged,
    Password,
    Passphrase,
    /// Questions of the server, for example for a second factor.
    Interactive,
    /// Files with these names exist already.
    Conflict,
}
#[derive(Clone, Debug, Serialize)]
pub struct Field {
    pub label: String,
    pub echo: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct Question {
    pub id: String,
    pub kind: Kind,
    /// The host or key it is about.
    pub about: String,
    pub detail: serde_json::Value,
    pub fields: Vec<Field>,
    /// Whether the answer may be saved.
    pub remember: bool,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Answer {
    pub values: Vec<String>,
    pub remember: bool,
}

pub struct Asker {
    pub emit: Emit,
    waiting: Mutex<HashMap<String, oneshot::Sender<Option<Answer>>>>,
}
/// Takes the question back when nobody waits for the answer any more.
struct Waiting<'a>(&'a Asker, String);
impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if lock(&self.0.waiting).remove(&self.1).is_some() {
            (self.0.emit)(Event::Withdrawn(self.1.clone()));
        }
    }
}
impl Asker {
    pub fn new(emit: Emit) -> Self {
        Self { emit, waiting: Mutex::default() }
    }
    pub async fn ask(
        &self,
        kind: Kind,
        about: &str,
        detail: serde_json::Value,
        fields: Vec<Field>,
        remember: bool,
    ) -> Result<Answer> {
        let (tx, rx) = oneshot::channel();
        let q = Question { id: id(), kind, about: about.into(), detail, fields, remember };
        lock(&self.waiting).insert(q.id.clone(), tx);
        let _guard = Waiting(self, q.id.clone());
        (self.emit)(Event::Question(q));
        rx.await.ok().flatten().ok_or_else(|| err("cancelled"))
    }
    /// `None` stands for "cancel".
    pub fn answer(&self, id: &str, a: Option<Answer>) {
        if let Some(tx) = lock(&self.waiting).remove(id) {
            let _ = tx.send(a);
        }
    }
}
