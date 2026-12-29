//! Links from a browser. Files already arrive through the web view itself.

use crate::{Event, first};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default)]
struct State {
    link: RefCell<Option<String>>,
    at: Cell<(i32, i32)>,
}
/// Must run on the thread of the window.
pub fn listen(view: &impl IsA<gtk::Widget>, tell: impl Fn(Event) + 'static) {
    let (state, tell) = (Rc::new(State::default()), Rc::new(tell));
    let (s, t) = (state.clone(), tell.clone());
    // The web view asks for all kinds of data that it knows, one after the other.
    view.connect_drag_data_received(move |_, _, _, _, data, _, _| {
        if s.link.borrow().is_some() {
            return;
        }
        let text = data.text().map(|x| x.to_string());
        let text = text.or_else(|| String::from_utf8(data.data()).ok()).unwrap_or_default();
        let Some(link) = first(&text) else { return };
        s.link.replace(Some(link.clone()));
        let (x, y) = s.at.get();
        t(Event::Enter { paths: vec![], link: Some(link), x, y });
    });
    let (s, t) = (state.clone(), tell.clone());
    view.connect_drag_motion(move |_, _, x, y, _| {
        s.at.set((x, y));
        if s.link.borrow().is_some() {
            t(Event::Over { x, y });
        }
        false
    });
    let (s, t) = (state.clone(), tell.clone());
    view.connect_drag_drop(move |_, context, x, y, time| {
        if s.link.take().is_none() {
            return false;
        }
        context.drop_finish(true, time);
        t(Event::Drop { x, y });
        true
    });
    view.connect_drag_leave(move |_, _, _| {
        // Before a drop there is a leave as well, so this waits whether one follows.
        let (s, t) = (state.clone(), tell.clone());
        gtk::glib::idle_add_local_once(move || {
            if s.link.take().is_some() {
                t(Event::Leave);
            }
        });
    });
}
