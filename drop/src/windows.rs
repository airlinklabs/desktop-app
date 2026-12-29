//! A drop target of the system on every window of the web view.

use crate::{Event, first};
use std::cell::Cell;
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, TYMED_HGLOBAL};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE,
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{
    DragQueryFileW, HDROP, IShellItemArray, SHCreateShellItemArrayFromDataObject, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::EnumChildWindows;
use windows_core::{BOOL, Ref, Result, implement, w};

type Tell = Rc<dyn Fn(Event)>;

/// Replaces the drop targets of all windows inside of `window`. Must run on the thread of the window.
pub fn listen(window: isize, tell: impl Fn(Event) + 'static) {
    unsafe extern "system" fn collect(h: HWND, to: LPARAM) -> BOOL {
        // SAFETY: `to` is the list below, which outlives the call of `EnumChildWindows` that hands it over.
        unsafe { (*(to.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    let window = HWND(window as _);
    let tell: Tell = Rc::new(tell);
    let mut all: Vec<HWND> = vec![];
    // SAFETY: The callback runs only during this call, and the list lives until after it.
    let _ = unsafe { EnumChildWindows(Some(window), Some(collect), LPARAM(&raw mut all as isize)) };
    for h in all {
        let target: IDropTarget =
            Target { window, tell: tell.clone(), effect: Cell::new(DROPEFFECT_NONE) }.into();
        // SAFETY: The handles come from the system. If one is gone, both calls fail and nothing happens.
        // The system keeps its own reference to the target.
        unsafe {
            let _ = RevokeDragDrop(h);
            let _ = RegisterDragDrop(h, &target);
        }
    }
}

#[implement(IDropTarget)]
struct Target {
    window: HWND,
    tell: Tell,
    /// What the pointer shows. Nothing is reported while it is `DROPEFFECT_NONE`.
    effect: Cell<DROPEFFECT>,
}
impl Target {
    fn at(&self, p: &POINTL) -> (i32, i32) {
        let mut p = POINT { x: p.x, y: p.y };
        // SAFETY: The point is a local value. A window that is gone only makes the call fail.
        let _ = unsafe { ScreenToClient(self.window, &mut p) };
        (p.x, p.y)
    }
}
#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        p: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // Links first: a browser may offer a file for a link, and asking for it would start a download.
        let link = data.as_ref().and_then(link);
        let paths = if link.is_some() { vec![] } else { data.as_ref().map(paths).unwrap_or_default() };
        // SAFETY: The system passes a valid pointer here and in the calls below.
        let allowed = unsafe { *effect };
        let some = [DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE];
        let fits =
            some.into_iter().find(|e| allowed.0 & e.0 != 0).filter(|_| link.is_some() || !paths.is_empty());
        self.effect.set(fits.unwrap_or(DROPEFFECT_NONE));
        // SAFETY: See above.
        unsafe { *effect = self.effect.get() };
        if fits.is_some() {
            let (x, y) = self.at(p);
            (self.tell)(Event::Enter { paths, link, x, y });
        }
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, p: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        // SAFETY: The system passes a valid pointer.
        unsafe { *effect = self.effect.get() };
        if self.effect.get() != DROPEFFECT_NONE {
            let (x, y) = self.at(p);
            (self.tell)(Event::Over { x, y });
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        if self.effect.replace(DROPEFFECT_NONE) != DROPEFFECT_NONE {
            (self.tell)(Event::Leave);
        }
        Ok(())
    }
    fn Drop(
        &self,
        _: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        p: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let now = self.effect.replace(DROPEFFECT_NONE);
        // SAFETY: The system passes a valid pointer. After a move the source would delete its files, which is
        // never right here, because they are copied later.
        unsafe { *effect = if now == DROPEFFECT_MOVE { DROPEFFECT_NONE } else { now } };
        if now != DROPEFFECT_NONE {
            let (x, y) = self.at(p);
            (self.tell)(Event::Drop { x, y });
        }
        Ok(())
    }
}

/// Reads one format from the data and frees it afterwards.
fn read<T>(data: &IDataObject, format: u16, f: impl FnOnce(&STGMEDIUM) -> Option<T>) -> Option<T> {
    let what = FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: `what` is complete, and the medium is released exactly once after its last use.
    unsafe {
        let mut m = data.GetData(&what).ok()?;
        let r = if m.tymed == TYMED_HGLOBAL.0 as u32 { f(&m) } else { None };
        ReleaseStgMedium(&mut m);
        r
    }
}
fn link(data: &IDataObject) -> Option<String> {
    // SAFETY: Registers or finds a name. It is a constant with a zero at its end.
    let url = unsafe { RegisterClipboardFormatW(w!("UniformResourceLocatorW")) };
    let format = u16::try_from(url).ok().filter(|f| *f != 0);
    format.into_iter().chain([CF_UNICODETEXT.0]).find_map(|f| read(data, f, |m| first(&text(m)?)))
}
fn text(m: &STGMEDIUM) -> Option<String> {
    // SAFETY: The caller checked that the medium is global memory. The slice ends within its size, and is
    // copied before the memory is unlocked.
    unsafe {
        let h = m.u.hGlobal;
        let p = GlobalLock(h).cast::<u16>();
        if p.is_null() {
            return None;
        }
        let all = std::slice::from_raw_parts(p, (GlobalSize(h) / 2).min(64 << 10));
        let s = String::from_utf16_lossy(all.split(|c| *c == 0).next().unwrap_or_default());
        let _ = GlobalUnlock(h);
        Some(s)
    }
}
fn paths(data: &IDataObject) -> Vec<String> {
    let usual = read(data, CF_HDROP.0, |m| {
        // SAFETY: The format promises a list of files. The buffer has the length that the system asked for.
        unsafe {
            let d = HDROP(m.u.hGlobal.0);
            let mut all = vec![];
            for i in 0..DragQueryFileW(d, u32::MAX, None) {
                let mut b = vec![0u16; DragQueryFileW(d, i, None) as usize + 1];
                let n = DragQueryFileW(d, i, Some(&mut b)) as usize;
                all.push(String::from_utf16_lossy(&b[..n]));
            }
            Some(all)
        }
    });
    usual.unwrap_or_else(|| long(data).unwrap_or_default())
}
/// The Explorer cannot name paths of more than 260 letters in the usual way.
fn long(data: &IDataObject) -> Option<Vec<String>> {
    // SAFETY: Objects count their references, and the text of a name is freed exactly once.
    unsafe {
        let items: IShellItemArray = SHCreateShellItemArrayFromDataObject(data).ok()?;
        let one = |i| {
            let name = items.GetItemAt(i).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = name.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(name.0 as _));
            s
        };
        Some((0..items.GetCount().ok()?).filter_map(one).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use windows::Win32::Foundation::{DV_E_FORMATETC, E_NOTIMPL, GlobalFree, HGLOBAL, S_OK};
    use windows::Win32::System::Com::{
        IAdviseSink, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM_0,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc};
    use windows_core::HRESULT;

    /// Data as another program offers it: formats with their bytes.
    #[implement(IDataObject)]
    struct Data(Vec<(u16, Vec<u8>)>);
    #[allow(non_snake_case)]
    impl IDataObject_Impl for Data_Impl {
        fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
            // SAFETY: Only the code above calls this, with a complete description. The memory is new and large enough.
            unsafe {
                let (_, b) = self.0.iter().find(|(k, _)| *k == (*f).cfFormat).ok_or(DV_E_FORMATETC)?;
                let h: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, b.len())?;
                std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(h).cast(), b.len());
                let _ = GlobalUnlock(h);
                let u = STGMEDIUM_0 { hGlobal: h };
                let _ = GlobalFree as *const ();
                Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u, pUnkForRelease: Default::default() })
            }
        }
        fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn QueryGetData(&self, _: *const FORMATETC) -> HRESULT {
            S_OK
        }
        fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
            E_NOTIMPL
        }
        fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumFormatEtc(&self, _: u32) -> Result<IEnumFORMATETC> {
            Err(E_NOTIMPL.into())
        }
        fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<'_, IAdviseSink>) -> Result<u32> {
            Err(E_NOTIMPL.into())
        }
        fn DUnadvise(&self, _: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
            Err(E_NOTIMPL.into())
        }
    }
    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }
    fn drag(data: Vec<(u16, Vec<u8>)>, allowed: DROPEFFECT) -> (Vec<Event>, [DROPEFFECT; 2]) {
        let seen: Rc<RefCell<Vec<Event>>> = Rc::default();
        let to = seen.clone();
        let tell: Tell = Rc::new(move |e| to.borrow_mut().push(e));
        let t: IDropTarget =
            Target { window: HWND::default(), tell, effect: Cell::new(DROPEFFECT_NONE) }.into();
        let d: IDataObject = Data(data).into();
        let p = POINTL { x: 3, y: 4 };
        let (mut a, mut b) = (allowed, allowed);
        // SAFETY: All pointers are local values that outlive the calls.
        unsafe {
            t.DragEnter(&d, MODIFIERKEYS_FLAGS(0), p, &mut a).unwrap();
            t.Drop(&d, MODIFIERKEYS_FLAGS(0), p, &mut b).unwrap();
        }
        let seen = seen.borrow().clone();
        (seen, [a, b])
    }
    #[test]
    fn a_link_wins_over_a_file() {
        // SAFETY: A constant name.
        let url = unsafe { RegisterClipboardFormatW(w!("UniformResourceLocatorW")) } as u16;
        let l = "https://panel.example.com/servers/ab12";
        let (seen, effects) =
            drag(vec![(url, wide(l)), (CF_HDROP.0, vec![1])], DROPEFFECT_COPY | DROPEFFECT_MOVE);
        assert!(
            matches!(&seen[..], [Event::Enter { paths, link: Some(x), .. }, Event::Drop { .. }] if x == l && paths.is_empty())
        );
        assert_eq!(effects, [DROPEFFECT_COPY; 2]);
        assert_eq!(
            drag(vec![(CF_UNICODETEXT.0, wide(l))], DROPEFFECT_MOVE).1,
            [DROPEFFECT_MOVE, DROPEFFECT_NONE]
        );
        assert_eq!(drag(vec![(CF_UNICODETEXT.0, wide("only text"))], DROPEFFECT_COPY).0, []);
    }
    #[test]
    fn files() {
        // DROPFILES: offset of the names, a point, a flag, and wide letters
        let mut b: Vec<u8> = [20u32, 0, 0, 0, 1].into_iter().flat_map(u32::to_le_bytes).collect();
        b.extend(wide("C:\\a ä.txt"));
        b.extend(wide("C:\\b"));
        b.extend([0, 0]);
        let (seen, _) = drag(vec![(CF_HDROP.0, b)], DROPEFFECT_COPY);
        assert!(
            matches!(&seen[0], Event::Enter { paths, link: None, .. } if paths == &["C:\\a ä.txt", "C:\\b"])
        );
    }
}
