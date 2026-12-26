//! hc-uia — read what has the keyboard focus (UI Automation) and decide whether a key is safe.
//!
//! Two halves:
//! * a **pure policy** (this file): given what UI Automation says about the focused element,
//!   may we press Enter or Space without asking? Did a typed text really land in the field?
//!   It has no Windows dependency, so it is tested on any OS.
//! * a **Windows reader** (`win` module): fills [`Element`] from UI Automation, without a
//!   screenshot and without touching the mouse or the keyboard.
//!
//! Why: on the fixed bench, Freefall alone scored 0/3 because its gate could not tell a
//! "File name" field from a "Send" button, so it refused Enter and even every space in a
//! sentence; and nobody re-read the field, so `helena-cua kkkkkkkk` went unnoticed.

#[cfg(windows)]
pub mod win;

/// UI Automation control type, reduced to what the policy needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Button,
    CheckBox,
    ComboBox,
    Document,
    Edit,
    Hyperlink,
    ListItem,
    MenuItem,
    TabItem,
    TreeItem,
    Pane,
    Window,
    Other(i32),
}

impl Role {
    /// From a `UIA_*ControlTypeId` value.
    pub fn from_uia(id: i32) -> Role {
        match id {
            50000 => Role::Button,
            50002 => Role::CheckBox,
            50003 => Role::ComboBox,
            50004 => Role::Edit,
            50005 => Role::Hyperlink,
            50007 => Role::ListItem,
            50011 => Role::MenuItem,
            50019 => Role::TabItem,
            50024 => Role::TreeItem,
            50030 => Role::Document,
            50032 => Role::Window,
            50033 => Role::Pane,
            n => Role::Other(n),
        }
    }
    pub fn name(&self) -> String {
        match self {
            Role::Other(n) => format!("other:{n}"),
            r => format!("{r:?}").to_lowercase(),
        }
    }
    /// A place where typed characters go.
    pub fn is_text_input(&self) -> bool {
        matches!(self, Role::Edit | Role::Document | Role::ComboBox)
    }
}

/// What UI Automation tells about one element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub role: Role,
    pub automation_id: String,
    pub class_name: String,
    pub is_password: bool,
    pub read_only: bool,
    /// Text of the field (ValuePattern, else TextPattern), if readable.
    pub value: Option<String>,
    pub pid: u32,
}

impl Element {
    pub fn new(name: &str, role: Role) -> Element {
        Element {
            name: name.into(),
            role,
            automation_id: String::new(),
            class_name: String::new(),
            is_password: false,
            read_only: false,
            value: None,
            pid: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Enter,
    Space,
}

/// Decision for one key press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Press it, no question.
    Allow(&'static str),
    /// Not sure: let the risk judge (a model call) look at it.
    Judge(&'static str),
    /// Always ask the human first.
    Ask(&'static str),
}

impl Verdict {
    pub fn kind(&self) -> &'static str {
        match self {
            Verdict::Allow(_) => "allow",
            Verdict::Judge(_) => "judge",
            Verdict::Ask(_) => "ask",
        }
    }
    pub fn reason(&self) -> &'static str {
        match self {
            Verdict::Allow(r) | Verdict::Judge(r) | Verdict::Ask(r) => r,
        }
    }
}

/// Words that make an action irreversible or visible to others. Matched on whole words,
/// accents and case removed, in the element's name and automation id.
const RISKY: &[&str] = &[
    "send", "envoyer", "envoi", "delete", "supprimer", "suppression", "remove", "retirer",
    "erase", "effacer", "pay", "payer", "paiement", "payment", "buy", "acheter", "achat",
    "purchase", "checkout", "order", "commander", "publish", "publier", "post", "poster",
    "tweet", "share", "partager", "transfer", "virement", "uninstall", "desinstaller",
    "format", "formater", "reset", "reinitialiser", "sign", "signer", "submit", "soumettre",
];

/// In a text field, Enter usually *submits* these (chat boxes, comment boxes).
const SUBMIT_ON_ENTER: &[&str] = &[
    "message", "messages", "reply", "repondre", "reponse", "comment", "commentaire", "chat",
    "prompt", "ecrire", "write", "compose", "rediger", "tweet", "post",
];

/// Fields where Enter only confirms a harmless input.
const SAFE_ENTER_FIELDS: &[&str] = &[
    "nom", "fichier", "file", "filename", "name", "adresse", "adresses", "address", "chemin", "path",
    "rechercher", "recherche", "search", "find", "url", "dossier", "folder", "location",
    "emplacement",
];

/// Buttons whose press is local and reversible.
const SAFE_BUTTONS: &[&str] = &[
    "enregistrer", "save", "ouvrir", "open", "annuler", "cancel", "fermer", "close",
    "suivant", "next", "precedent", "previous", "back", "retour", "parcourir", "browse",
];

/// Lowercase, accents folded to ASCII, split on anything not alphanumeric.
pub fn words(s: &str) -> Vec<String> {
    let folded: String = s
        .chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'à' | 'â' | 'ä' | 'á' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' => 'i',
            'ô' | 'ö' | 'ó' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect();
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

fn has_any(e: &Element, list: &[&str]) -> bool {
    let mut w = words(&e.name);
    w.extend(words(&e.automation_id));
    w.iter().any(|x| list.contains(&x.as_str()))
}

/// May `key` be pressed on the focused element `focus` (`None` = UI Automation gave nothing)?
pub fn decide(key: Key, focus: Option<&Element>) -> Verdict {
    let e = match focus {
        None => return Verdict::Judge("focus unknown"),
        Some(e) => e,
    };
    if e.is_password {
        return Verdict::Ask("password field");
    }
    if has_any(e, RISKY) {
        return Verdict::Ask("risky name on the focused element");
    }
    let writable = e.role.is_text_input() && !e.read_only;
    match key {
        // In a field a space is just a character; on a button it presses it.
        Key::Space if writable => Verdict::Allow("space typed into a text field"),
        Key::Enter if e.role == Role::Document && !e.read_only => {
            Verdict::Allow("newline in a document")
        }
        Key::Enter if writable && has_any(e, SUBMIT_ON_ENTER) => {
            Verdict::Ask("Enter would submit a message")
        }
        Key::Enter if writable && has_any(e, SAFE_ENTER_FIELDS) => {
            Verdict::Allow("Enter confirms a file name, path or search")
        }
        Key::Enter if writable => Verdict::Judge("Enter in an unnamed field"),
        _ if matches!(e.role, Role::Button | Role::MenuItem | Role::TabItem | Role::ListItem | Role::TreeItem)
            && has_any(e, SAFE_BUTTONS) =>
        {
            Verdict::Allow("local, reversible control")
        }
        _ => Verdict::Judge("control not known to be safe"),
    }
}

/// Outcome of re-reading a field after typing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeCheck {
    /// The text is there, exactly once more than before.
    Landed,
    /// Field unreadable: the effect cannot be confirmed.
    Unverifiable,
    /// Value unchanged: the keys went elsewhere.
    NoEffect,
    /// Something changed, but not the expected text (dropped or repeated keys).
    Garbled { got: String },
}

fn norm(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Compare the field before and after typing `typed`.
pub fn check_typed(typed: &str, before: Option<&str>, after: Option<&str>) -> TypeCheck {
    let (b, a) = match (before, after) {
        (_, None) => return TypeCheck::Unverifiable,
        (b, Some(a)) => (norm(b.unwrap_or("")), norm(a)),
    };
    let t = norm(typed);
    if a == b {
        return TypeCheck::NoEffect;
    }
    if a.matches(t.as_str()).count() > b.matches(t.as_str()).count() {
        return TypeCheck::Landed;
    }
    // Show what was inserted: strip the common prefix and suffix.
    let pre = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let (a2, b2): (Vec<char>, Vec<char>) = (a.chars().skip(pre).collect(), b.chars().skip(pre).collect());
    let suf = a2.iter().rev().zip(b2.iter().rev()).take_while(|(x, y)| x == y).count();
    let got: String = a2[..a2.len() - suf].iter().collect();
    TypeCheck::Garbled { got }
}

/// Minimal JSON string escaping (no dependency).
pub fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

impl Element {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"name\":{},\"role\":{},\"automation_id\":{},\"class\":{},\"password\":{},\"read_only\":{},\"value\":{},\"pid\":{}}}",
            json_str(&self.name),
            json_str(&self.role.name()),
            json_str(&self.automation_id),
            json_str(&self.class_name),
            self.is_password,
            self.read_only,
            self.value.as_deref().map(json_str).unwrap_or_else(|| "null".into()),
            self.pid
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str) -> Element {
        Element::new(name, Role::Edit)
    }

    #[test]
    fn bench_t1_enter_in_save_as_file_name_is_allowed() {
        let mut e = field("Nom du fichier :");
        e.automation_id = "1001".into();
        assert_eq!(decide(Key::Enter, Some(&e)).kind(), "allow");
    }

    #[test]
    fn bench_t2_spaces_in_notepad_are_allowed() {
        let e = Element::new("Éditeur de texte", Role::Document);
        assert_eq!(decide(Key::Space, Some(&e)).kind(), "allow");
        assert_eq!(decide(Key::Enter, Some(&e)).kind(), "allow");
    }

    #[test]
    fn bench_t3_enter_in_explorer_address_bar_is_allowed() {
        let e = field("Adresse");
        assert_eq!(decide(Key::Enter, Some(&e)).kind(), "allow");
        assert_eq!(decide(Key::Enter, Some(&field("Address: Quick access"))).kind(), "allow");
    }

    #[test]
    fn risky_buttons_always_ask() {
        for n in ["Envoyer", "Send", "Supprimer définitivement", "Payer maintenant", "Publier", "Delete"] {
            let b = Element::new(n, Role::Button);
            assert_eq!(decide(Key::Enter, Some(&b)).kind(), "ask", "{n}");
            assert_eq!(decide(Key::Space, Some(&b)).kind(), "ask", "{n}");
        }
    }

    #[test]
    fn chat_box_enter_asks_but_space_is_fine() {
        let e = field("Écrire un message");
        assert_eq!(decide(Key::Enter, Some(&e)).kind(), "ask");
        assert_eq!(decide(Key::Space, Some(&e)).kind(), "allow");
    }

    #[test]
    fn password_asks() {
        let mut e = field("Mot de passe");
        e.is_password = true;
        assert_eq!(decide(Key::Space, Some(&e)).kind(), "ask");
    }

    #[test]
    fn unknown_and_plain_buttons_go_to_judge() {
        assert_eq!(decide(Key::Enter, None).kind(), "judge");
        assert_eq!(decide(Key::Enter, Some(&Element::new("OK", Role::Button))).kind(), "judge");
        assert_eq!(decide(Key::Enter, Some(&field(""))).kind(), "judge");
    }

    #[test]
    fn safe_buttons_allowed_and_word_match_is_whole_word() {
        assert_eq!(decide(Key::Enter, Some(&Element::new("Enregistrer", Role::Button))).kind(), "allow");
        // "Sendai" must not match "send"; "Postal code" must not match "post".
        assert_eq!(decide(Key::Enter, Some(&field("Sendai"))).kind(), "judge");
        assert_eq!(decide(Key::Enter, Some(&field("Postal code"))).kind(), "judge");
    }

    #[test]
    fn read_only_field_is_not_a_text_input() {
        let mut e = field("Nom");
        e.read_only = true;
        assert_eq!(decide(Key::Space, Some(&e)).kind(), "judge");
    }

    #[test]
    fn typed_text_checks() {
        assert_eq!(check_typed("bench ok", Some(""), Some("helena-cua bench ok")), TypeCheck::Landed);
        assert_eq!(check_typed("x", Some("abc"), Some("abc")), TypeCheck::NoEffect);
        assert_eq!(check_typed("x", Some("abc"), None), TypeCheck::Unverifiable);
        // The bench failure: "helena-cua bench ok" came out as "helena-cua kkkkkkkk".
        assert_eq!(
            check_typed("helena-cua bench ok", Some(""), Some("helena-cua kkkkkkkk")),
            TypeCheck::Garbled { got: "helena-cua kkkkkkkk".into() }
        );
        assert_eq!(
            check_typed(" bench ok", Some("helena-cua\r\n"), Some("helena-cua\n kkkk")),
            TypeCheck::Garbled { got: " kkkk".into() }
        );
    }

    #[test]
    fn json_escapes() {
        let mut e = field("a\"b\\c\n");
        e.value = Some("é\t".into());
        assert_eq!(
            e.to_json(),
            "{\"name\":\"a\\\"b\\\\c\\n\",\"role\":\"edit\",\"automation_id\":\"\",\"class\":\"\",\"password\":false,\"read_only\":false,\"value\":\"é\\t\",\"pid\":0}"
        );
    }
}
