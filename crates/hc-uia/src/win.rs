//! Windows half: fill [`Element`] from UI Automation. Read-only: no input is ever sent.

use crate::{Element, Role};
use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible};

pub struct Uia {
    pub auto: IUIAutomation,
}

fn s(b: windows::core::Result<BSTR>) -> String {
    b.map(|x| x.to_string()).unwrap_or_default()
}

impl Uia {
    pub fn new() -> windows::core::Result<Uia> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            Ok(Uia { auto })
        }
    }

    /// The element that has the keyboard focus, or `None`.
    pub fn focused(&self) -> Option<Element> {
        unsafe { self.auto.GetFocusedElement().ok().map(|e| describe(&e)) }
    }

    /// Focused element plus the title of its nearest Window ancestor (the dialog it sits in).
    /// Walks up the tree only: nothing else in the window is read, so it stays fast and does
    /// not pick up file lists or other content of the dialog.
    pub fn focus_context(&self) -> Option<(Element, Option<String>)> {
        unsafe {
            let f = self.auto.GetFocusedElement().ok()?;
            let walker = self.auto.ControlViewWalker().ok()?;
            let mut cur = f.clone();
            let mut dialog = None;
            for _ in 0..40 {
                match walker.GetParentElement(&cur) {
                    Ok(p) => {
                        if p.CurrentControlType().map(|c| c.0).unwrap_or(0) == 50032 {
                            dialog = Some(s(p.CurrentName()));
                            break;
                        }
                        cur = p;
                    }
                    Err(_) => break,
                }
            }
            Some((describe(&f), dialog))
        }
    }

    /// Text fields (Edit, Document) of the first visible top-level window whose title contains
    /// `title_part`. Works on a background window: nothing is focused or clicked.
    pub fn fields_of_window(&self, title_part: &str) -> Option<(String, Vec<Element>)> {
        let (hwnd, title) = find_window(title_part)?;
        unsafe {
            let root = self.auto.ElementFromHandle(hwnd).ok()?;
            let cond = self.auto.CreateTrueCondition().ok()?;
            let all = root.FindAll(TreeScope_Descendants, &cond).ok()?;
            let n = all.Length().unwrap_or(0);
            let mut out = Vec::new();
            for i in 0..n {
                if let Ok(el) = all.GetElement(i) {
                    let ct = el.CurrentControlType().map(|c| c.0).unwrap_or(0);
                    if matches!(Role::from_uia(ct), Role::Edit | Role::Document) {
                        out.push(describe(&el));
                    }
                }
            }
            Some((title, out))
        }
    }
}

/// Read name, role, ids and value of one element.
pub fn describe(el: &IUIAutomationElement) -> Element {
    unsafe {
        let role = Role::from_uia(el.CurrentControlType().map(|c| c.0).unwrap_or(0));
        let mut e = Element::new(&s(el.CurrentName()), role);
        e.automation_id = s(el.CurrentAutomationId());
        e.class_name = s(el.CurrentClassName());
        e.is_password = el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false);
        e.pid = el.CurrentProcessId().unwrap_or(0) as u32;
        if !e.is_password {
            let (v, ro) = value_of(el);
            e.value = v;
            e.read_only = ro;
        }
        e
    }
}

/// ValuePattern first, then TextPattern. Never read for password fields.
unsafe fn value_of(el: &IUIAutomationElement) -> (Option<String>, bool) {
    if let Ok(p) = el.GetCurrentPattern(UIA_ValuePatternId) {
        if let Ok(vp) = p.cast::<IUIAutomationValuePattern>() {
            let ro = vp.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(false);
            if let Ok(v) = vp.CurrentValue() {
                return (Some(v.to_string()), ro);
            }
        }
    }
    if let Ok(p) = el.GetCurrentPattern(UIA_TextPatternId) {
        if let Ok(tp) = p.cast::<IUIAutomationTextPattern>() {
            if let Ok(r) = tp.DocumentRange() {
                if let Ok(t) = r.GetText(100_000) {
                    return (Some(t.to_string()), false);
                }
            }
        }
    }
    (None, false)
}

struct Search {
    part: Vec<u16>,
    found: Option<(HWND, String)>,
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lp: LPARAM) -> BOOL {
    let st = &mut *(lp.0 as *mut Search);
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let mut buf = [0u16; 512];
    let n = GetWindowTextW(hwnd, &mut buf) as usize;
    let title = String::from_utf16_lossy(&buf[..n]);
    let part = String::from_utf16_lossy(&st.part).to_lowercase();
    if !part.is_empty() && title.to_lowercase().contains(&part) {
        st.found = Some((hwnd, title));
        return BOOL(0);
    }
    BOOL(1)
}

pub fn find_window(title_part: &str) -> Option<(HWND, String)> {
    let mut st = Search { part: title_part.encode_utf16().collect(), found: None };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut st as *mut Search as isize));
    }
    st.found
}
