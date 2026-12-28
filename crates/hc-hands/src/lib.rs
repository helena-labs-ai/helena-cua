//! hc-hands — keyboard gestures that come back with a proof.
//!
//! A gesture is never "done" because `SendInput` returned: its effect is re-read with
//! UI Automation (`hc-uia`) and graded on five levels, the way cua-driver grades its actions.
//! This half is pure logic (tested anywhere); the Windows half lives in [`win`].

pub use hc_uia::TypeCheck;

pub mod dpi;
pub mod eyes;

#[cfg(windows)]
pub mod mouse;
#[cfg(windows)]
pub mod see;
#[cfg(windows)]
pub mod shell;
pub mod sun;
#[cfg(windows)]
pub mod win;

/// How sure we are that a gesture did what it was meant to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The effect was read back and matches.
    Confirmed(String),
    /// Something happened, but not exactly what was meant (dropped or repeated keys).
    Partial(String),
    /// Nothing could be read back: the gesture may or may not have worked.
    Unverifiable(String),
    /// The target was read back unchanged: the input probably went elsewhere.
    SuspectedNoop(String),
    /// Not sent at all (guard, policy, wrong window).
    Refused(String),
}

impl Outcome {
    pub fn kind(&self) -> &'static str {
        match self {
            Outcome::Confirmed(_) => "confirmed",
            Outcome::Partial(_) => "partial",
            Outcome::Unverifiable(_) => "unverifiable",
            Outcome::SuspectedNoop(_) => "suspected_noop",
            Outcome::Refused(_) => "refused",
        }
    }
    pub fn detail(&self) -> &str {
        match self {
            Outcome::Confirmed(s)
            | Outcome::Partial(s)
            | Outcome::Unverifiable(s)
            | Outcome::SuspectedNoop(s)
            | Outcome::Refused(s) => s,
        }
    }
    /// Only a read-back effect counts as success.
    pub fn is_success(&self) -> bool {
        matches!(self, Outcome::Confirmed(_))
    }
}

/// Grade typing from the re-read field.
pub fn from_typecheck(tc: &TypeCheck) -> Outcome {
    match tc {
        TypeCheck::Landed => Outcome::Confirmed("text read back in the field".into()),
        TypeCheck::Garbled { got } => Outcome::Partial(format!("field received {got:?}")),
        TypeCheck::NoEffect => Outcome::SuspectedNoop("field unchanged".into()),
        TypeCheck::Unverifiable => Outcome::Unverifiable("field not readable".into()),
    }
}

/// `file:///` URL the Windows shell reports for a local folder (`C:\Windows\Web`).
/// Letters and digits of any alphabet are kept, as the shell does; a few ASCII signs are escaped.
pub fn file_url(path: &str) -> String {
    let mut out = String::from("file:///");
    for c in path.trim_end_matches('\\').chars() {
        match c {
            '\\' => out.push('/'),
            ' ' | '%' | '#' | '{' | '}' | '^' | '`' | '[' | ']' => out.push_str(&format!("%{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// UTF-16 units to send for `text`, one character at a time.
/// Control characters (newline, tab…) are refused: they are keys with effects
/// (Enter submits, Tab moves focus) and must go through the Enter/Space policy instead.
pub fn plan_text(text: &str) -> Result<Vec<Vec<u16>>, char> {
    let mut out = Vec::new();
    for c in text.chars() {
        if c.is_control() {
            return Err(c);
        }
        let mut buf = [0u16; 2];
        out.push(c.encode_utf16(&mut buf).to_vec());
    }
    Ok(out)
}

/// Virtual-key codes for a chord like `"ctrl+s"` or `"enter"`, modifiers first.
pub fn parse_chord(s: &str) -> Option<Vec<u16>> {
    let mut out = Vec::new();
    for part in s.split('+').map(|p| p.trim().to_ascii_lowercase()) {
        let vk: u16 = match part.as_str() {
            "ctrl" | "control" => 0x11,
            "shift" => 0x10,
            "alt" => 0x12,
            "win" => 0x5B,
            "enter" | "return" => 0x0D,
            "esc" | "escape" => 0x1B,
            "tab" => 0x09,
            "left" => 0x25,
            "up" => 0x26,
            "right" => 0x27,
            "down" => 0x28,
            "space" => 0x20,
            "backspace" => 0x08,
            "delete" | "del" => 0x2E,
            p if p.len() == 1 && p.as_bytes()[0].is_ascii_alphanumeric() => {
                p.as_bytes()[0].to_ascii_uppercase() as u16
            }
            p if p.starts_with('f') && p.len() <= 3 => {
                let n: u16 = p[1..].parse().ok()?;
                if !(1..=12).contains(&n) {
                    return None;
                }
                0x70 + n - 1
            }
            _ => return None,
        };
        out.push(vk);
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_urls() {
        assert_eq!(file_url(r"C:\Windows\Web"), "file:///C:/Windows/Web");
        assert_eq!(file_url(r"E:\Projets IA\"), "file:///E:/Projets%20IA");
        assert_ne!(file_url(r"C:\Windows\Web"), file_url(r"C:\Windows\Media"));
    }

    #[test]
    fn typing_grades() {
        assert!(from_typecheck(&TypeCheck::Landed).is_success());
        let k = from_typecheck(&TypeCheck::Garbled { got: "kkkkkkkk".into() });
        assert_eq!(k.kind(), "partial");
        assert!(!k.is_success());
        assert_eq!(from_typecheck(&TypeCheck::NoEffect).kind(), "suspected_noop");
        assert_eq!(from_typecheck(&TypeCheck::Unverifiable).kind(), "unverifiable");
    }

    #[test]
    fn baseline_notepad_kkk_is_not_success() {
        // Freefall's T2 left "helena-cua kkkkkkkk" and called it done.
        let tc = hc_uia::check_typed("helena-cua bench ok", Some(""), Some("helena-cua kkkkkkkk"));
        assert!(!from_typecheck(&tc).is_success());
    }

    #[test]
    fn plan_text_one_char_at_a_time() {
        let p = plan_text("a é😀").unwrap();
        assert_eq!(p.len(), 4);
        assert_eq!(p[3].len(), 2); // surrogate pair
    }

    #[test]
    fn plan_text_refuses_keys_with_effects() {
        assert_eq!(plan_text("ok\n"), Err('\n'));
        assert_eq!(plan_text("a\tb"), Err('\t'));
    }

    #[test]
    fn chords() {
        assert_eq!(parse_chord("ctrl+s"), Some(vec![0x11, 0x53]));
        assert_eq!(parse_chord("Enter"), Some(vec![0x0D]));
        assert_eq!(parse_chord("ctrl+shift+f5"), Some(vec![0x11, 0x10, 0x74]));
        assert_eq!(parse_chord("ctrl+nope"), None);
        assert_eq!(parse_chord("f13"), None);
    }
}

