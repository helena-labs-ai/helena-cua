//! Outlook: file one mail in a folder of its own account, through Outlook's own "Move" dialog.
//! Every step is read back; on any doubt the dialog is cancelled and the mail stays where it was.

use crate::act::activate;
use crate::desk::{short, Desk};
use crate::same_folder;
use hc_hands::{win::*, Outcome};
use std::time::Duration;
use windows::core::{Interface, Result};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::*;

const MS: fn(u64) -> Duration = Duration::from_millis;
/// Automation id of the "Move" button of the ribbon, the same in every language.
const MOVE_BUTTON: &str = "540";

fn name(e: &IUIAutomationElement) -> String {
    unsafe { e.CurrentName() }.map(|s| s.to_string()).unwrap_or_default()
}

fn selected(e: &IUIAutomationElement) -> bool {
    unsafe {
        e.GetCurrentPattern(UIA_SelectionItemPatternId)
            .and_then(|p| p.cast::<IUIAutomationSelectionItemPattern>())
            .and_then(|p| p.CurrentIsSelected())
            .is_ok_and(|b| b.as_bool())
    }
}

pub(crate) fn unread(line: &str) -> bool {
    ["Non lu", "Unread"].iter().any(|w| line.contains(w))
}

fn expanded(e: &IUIAutomationElement) -> bool {
    unsafe {
        e.GetCurrentPattern(UIA_ExpandCollapsePatternId)
            .and_then(|p| p.cast::<IUIAutomationExpandCollapsePattern>())
            .and_then(|p| p.CurrentExpandCollapseState())
            .is_ok_and(|s| s == ExpandCollapseState_Expanded)
    }
}

impl Desk {
    /// Descendants of one control type.
    fn all(&self, root: &IUIAutomationElement, kind: UIA_CONTROLTYPE_ID) -> Vec<IUIAutomationElement> {
        let read = || -> Result<Vec<IUIAutomationElement>> {
            unsafe {
                let cond = self.uia.auto.CreatePropertyCondition(UIA_ControlTypePropertyId, &windows::core::VARIANT::from(kind.0))?;
                let found = root.FindAll(TreeScope_Descendants, &cond)?;
                (0..found.Length()?).map(|i| found.GetElement(i)).collect()
            }
        };
        read().unwrap_or_default()
    }

    /// The "Move" dialog: a window inside the Outlook window, the only one with a folder tree.
    fn move_dialog(&self, root: &IUIAutomationElement) -> Option<IUIAutomationElement> {
        self.all(root, UIA_WindowControlTypeId).into_iter().find(|w| !self.all(w, UIA_TreeControlTypeId).is_empty())
    }

    pub(crate) fn move_mail(&mut self, h: HWND, n: usize, to: &str) -> Outcome {
        if self.moves_left == 0 {
            return Outcome::Refused("no move left in this run: say done".into());
        }
        let Some(key) = n.checked_sub(1).and_then(|i| self.keys.get(i)).cloned() else {
            return Outcome::Refused(format!("no mail #{n}"));
        };
        let Ok(root) = (unsafe { self.uia.auto.ElementFromHandle(h) }) else {
            return Outcome::Refused("Outlook cannot be read".into());
        };
        if self.move_dialog(&root).is_some() {
            return Outcome::Refused("a dialog is already open in Outlook".into());
        }
        let nodes = self.nodes(h);
        let Some(mail) = nodes.iter().find(|x| x.key == key) else {
            return Outcome::Refused(format!("mail #{n} is not in the list any more"));
        };
        let line = short(&mail.line, 90);
        // Exactly this mail: a second selected one would be moved along.
        let alone = || nodes.iter().all(|x| selected(&x.el) == (x.key == key));
        let picked = unsafe {
            mail.el.GetCurrentPattern(UIA_SelectionItemPatternId)
                .and_then(|p| p.cast::<IUIAutomationSelectionItemPattern>())
                .and_then(|p| p.Select())
        };
        if picked.is_err() || !wait_until(MS(1500), alone) {
            return Outcome::Refused(format!("{line}: could not be selected alone"));
        }
        // Selecting a mail opens it, and Outlook then counts it as read: undo that.
        if self.seen_unread.contains(&key) && !self.keep_unread(&mail.el) {
            return Outcome::Refused(format!("{line}: could not be kept unread; not moved"));
        }
        let button = || {
            self.all(&root, UIA_ButtonControlTypeId).into_iter().find(|b| unsafe {
                b.CurrentAutomationId().is_ok_and(|s| s.to_string() == MOVE_BUTTON) && b.CurrentIsEnabled().is_ok_and(|e| e.as_bool())
            })
        };
        let mut found = None;
        wait_until(MS(1500), || {
            found = button();
            found.is_some()
        });
        if !found.is_some_and(|b| activate(&b)) {
            return Outcome::Refused("the Move button is not available".into());
        }
        let mut dialog = None;
        let mut asked = false;
        wait_until(MS(3000), || {
            // Inside a single account the button unfolds a short menu; its last line opens the dialog.
            if !asked {
                asked = self.all(&root, UIA_MenuItemControlTypeId).into_iter()
                    .find(|m| ["Sélectionnez un autre dossier", "Choose a different folder"].contains(&name(m).trim_end_matches(['.', '…'])))
                    .is_some_and(|m| activate(&m));
            }
            dialog = self.move_dialog(&root);
            dialog.is_some()
        });
        let Some(dialog) = dialog else {
            return Outcome::SuspectedNoop("the Move dialog did not open".into());
        };
        if let Err(why) = self.confirm_move(&dialog, to) {
            let cancel = self.all(&dialog, UIA_ButtonControlTypeId).into_iter().find(|b| ["Annuler", "Cancel"].contains(&name(b).as_str()));
            let closed = cancel.is_some_and(|b| activate(&b)) && wait_until(MS(2000), || self.move_dialog(&root).is_none());
            let state = if closed { "nothing moved" } else { "the dialog is still open" };
            return Outcome::Refused(format!("{line}: {why}; {state}"));
        }
        self.moves_left -= 1;
        let gone = wait_until(MS(4000), || self.move_dialog(&root).is_none())
            && wait_until(MS(4000), || !self.nodes(h).iter().any(|x| x.key == key));
        if gone {
            Outcome::Confirmed(format!("{line} -> {to}"))
        } else {
            Outcome::Partial(format!("{line}: sent to {to} but still in the list"))
        }
    }

    /// Wait for the mail to be counted as read, then mark it unread again.
    fn keep_unread(&self, mail: &IUIAutomationElement) -> bool {
        if !wait_until(MS(700), || !unread(&name(mail))) {
            return true;
        }
        let back = self.all(mail, UIA_ButtonControlTypeId).into_iter()
            .find(|b| ["Marquer comme non lu", "Mark as unread"].contains(&name(b).as_str()));
        back.is_some_and(|b| activate(&b)) && wait_until(MS(1500), || unread(&name(mail)))
    }

    /// After a move Outlook opens the next mail by itself: leave no mail read that was not.
    pub fn restore_unread(&mut self) {
        let Some(raw) = self.mine.iter().find(|m| m.1 == crate::App::Outlook).map(|m| m.0) else { return };
        for m in self.nodes(HWND(raw as *mut _)) {
            if self.seen_unread.contains(&m.key) && (selected(&m.el) || !unread(&m.line)) {
                self.keep_unread(&m.el);
            }
        }
    }

    /// Outlook unfolds only the account of the mail: the folder is looked for there and nowhere else.
    fn confirm_move(&self, dialog: &IUIAutomationElement, to: &str) -> std::result::Result<(), String> {
        let items = |root: &IUIAutomationElement| self.all(root, UIA_TreeItemControlTypeId);
        let mut account = None;
        wait_until(MS(2000), || {
            // Accounts are named by their address; an archive may be unfolded too.
            let open: Vec<_> = items(dialog).into_iter().filter(|e| expanded(e) && name(e).contains('@')).collect();
            account = if open.len() == 1 { open.into_iter().next() } else { None };
            account.as_ref().is_some_and(|a| !items(a).is_empty())
        });
        let Some(account) = account else {
            return Err("the account of this mail is not the only one unfolded".into());
        };
        let find = || items(&account).into_iter().filter(|f| same_folder(&name(f), to)).collect::<Vec<_>>();
        let mut hits = find();
        if hits.is_empty() {
            // Many mailboxes keep these folders inside their archive.
            if let Some(a) = items(&account).into_iter().find(|f| name(f) == "Archive") {
                unsafe {
                    let _ = a.GetCurrentPattern(UIA_ExpandCollapsePatternId)
                        .and_then(|p| p.cast::<IUIAutomationExpandCollapsePattern>())
                        .and_then(|p| p.Expand());
                }
                wait_until(MS(1500), || {
                    hits = find();
                    !hits.is_empty()
                });
            }
        }
        if hits.len() != 1 {
            return Err(format!("{} folder(s) {to:?} in {}", hits.len(), name(&account)));
        }
        let folder = &hits[0];
        if !activate(folder) || !wait_until(MS(1500), || selected(folder)) {
            return Err(format!("folder {to:?} could not be selected"));
        }
        let ok = || {
            self.all(dialog, UIA_ButtonControlTypeId).into_iter().find(|b| {
                ["Déplacer le courrier", "Move mail", "Move"].contains(&name(b).as_str())
                    && unsafe { b.CurrentIsEnabled() }.is_ok_and(|e| e.as_bool())
            })
        };
        let mut button = None;
        wait_until(MS(1500), || {
            button = ok();
            button.is_some()
        });
        match button {
            Some(b) if activate(&b) => Ok(()),
            _ => Err("the confirm button is not available".into()),
        }
    }
}
