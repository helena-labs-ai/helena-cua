
use super::*;

fn el(name: &str, role: Role, value: &str) -> Element {
    let mut e = Element::new(name, role);
    e.value = Some(value.into());
    e
}

#[test]
fn parses_gestures() {
    assert_eq!(parse_line("open paint"), Ok(Action::Open(App::Paint)));
    assert_eq!(parse_line("key Ctrl+S"), Ok(Action::Key("ctrl+s".into())));
    assert_eq!(parse_line("ctrl+l"), Ok(Action::Key("ctrl+l".into())));
    assert_eq!(parse_line("type a  b "), Ok(Action::Type("a  b ".into())));
    assert_eq!(parse_line("press #7"), Ok(Action::Press(7)));
    assert_eq!(parse_line("click 3 4"), Ok(Action::Stroke(vec![(3.0, 4.0)])));
    let Ok(Action::Stroke(p)) = parse_line("drag 0,0 60,0") else { panic!() };
    assert_eq!((p.len(), p[10]), (11, (60.0, 0.0)));
    let Ok(Action::Stroke(c)) = parse_line("circle 100 100 50") else { panic!() };
    assert!(c.iter().all(|(x, y)| ((x - 100.0).hypot(y - 100.0) - 50.0).abs() < 1e-6));
}

#[test]
fn refuses_everything_else() {
    for l in [
        "open cmd", "open", "key win+r", "key alt+f4", "key ctrl+w", "key ctrl+v", "type", "type a\tb",
        "press x", "click 1", "drag 1,2", "drag 1,2 3", "circle 1 2 nan", "circle 1 2 99999",
        "drag 0,0 999999999,0", "I will now click", "```", "",
    ] {
        assert!(parse_line(l).is_err(), "{l:?} was accepted");
    }
}

#[test]
fn risky_elements_need_a_person() {
    for n in ["Supprimer", "Envoyer", "Oui", "Remplacer", "Fermer", "Partager", "Imprimer"] {
        assert!(may_press(&el(n, Role::Button, "")).is_err(), "{n}");
    }
    assert!(may_press(&el("Autre note", Role::TabItem, "")).is_err());
    assert!(may_press(&el("Remplissage", Role::Button, "")).is_ok());
    assert!(may_press(&el("Jaune", Role::ListItem, "")).is_ok());
}

#[test]
fn enter_never_runs_or_overwrites() {
    let addr = el("Barre d'adresse", Role::Edit, "C:\\Windows");
    let prog = el("Barre d'adresse", Role::Edit, "cmd /c del x");
    let file = el("Nom du fichier :", Role::Edit, "C:\\a.txt");
    let dir = |p: &str| p == "C:\\Windows";
    assert!(may_enter(Some(&addr), Place::Explorer, None, dir, |_| false).is_ok());
    assert!(may_enter(Some(&prog), Place::Explorer, None, dir, |_| false).is_err());
    assert!(may_enter(Some(&file), Place::Dialog, file.value.as_deref(), dir, |_| false).is_ok());
    assert!(may_enter(Some(&file), Place::Dialog, file.value.as_deref(), dir, |_| true).is_err());
    assert!(may_enter(Some(&el("Oui", Role::Button, "")), Place::Dialog, Some("C:\\a.txt"), dir, |_| false).is_err());
    assert!(may_enter(None, Place::Other, None, dir, |_| false).is_err());
}

#[test]
fn saving_never_overwrites() {
    let there = |p: &str| p == r"C:\a\note.txt" || p == r"\\nas\x\sun.png";
    assert!(may_save(Some(r"C:\a\new.txt"), there).is_ok());
    assert!(may_save(Some(r"C:\a\note.txt"), there).is_err());
    // The dialog adds the extension itself.
    assert!(may_save(Some(r"C:\a\note"), there).is_err());
    assert!(may_save(Some(r"\\nas\x\sun"), there).is_err());
    // Not checkable: refused even when nothing is there.
    for n in ["note.txt", r"a\note.txt", "C:note.txt", r"%TEMP%\note.txt", "\"C:\\a\\new.txt\"", "", "  ", "C:\\"] {
        assert!(may_save(Some(n), |_| false).is_err(), "{n:?}");
    }
    assert!(may_save(None, |_| false).is_err());
}

#[test]
fn save_button_is_recognised() {
    let mut ok = el("Speichern", Role::Button, "");
    assert!(!is_save_button(&ok));
    ok.automation_id = "1".into();
    assert!(is_save_button(&ok));
    assert!(is_save_button(&el("Enregistrer", Role::Button, "")));
    assert!(!is_save_button(&el("Annuler", Role::Button, "")));
    ok.name = "Ouvrir".into();
    assert!(!is_save_button(&ok));
}

#[test]
fn outlook_only_files_mails() {
    assert_eq!(parse_line("open outlook"), Ok(Action::Open(App::Outlook)));
    assert_eq!(parse_line("move #12 À traiter"), Ok(Action::Move(12, "À traiter")));
    assert_eq!(parse_line("move 3 Receipts"), Ok(Action::Move(3, "Receipts")));
    for l in ["move #1 Deleted Items", "move #1 Éléments supprimés", "move #1 Junk Email", "move #1 receipts", "move #1", "move Receipts", "move #x Personal"] {
        assert!(parse_line(l).is_err(), "{l:?}");
    }
    for l in ["key delete", "key ctrl+a", "key enter", "type hello", "press #1", "click 3 4", "open notepad"] {
        assert!(!outlook_allows(&parse_line(l).unwrap()), "{l:?}");
    }
    assert!(outlook_allows(&Action::Move(1, "Personal")));
    assert!(same_folder("Boîte de réception", "Inbox") && same_folder("Receipts", "Receipts"));
    assert!(!same_folder("Deleted Items", "Inbox") && !same_folder("Receipts 2", "Receipts"));
}

#[test]
fn diff_lists_both_sides() {
    let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(diff(&v(&["a", "b"]), &v(&["b", "c"])), (v(&["c"]), v(&["a"])));
}

#[test]
fn deepseek_answer_is_whole_or_refused() {
    let v = |why: &str, text: &str| serde_json::json!({"choices": [{"finish_reason": why, "message": {"content": text}}],
        "usage": {"prompt_cache_miss_tokens": 5, "prompt_cache_hit_tokens": 64, "completion_tokens": 3}});
    let r = deepseek::read(&v("stop", "key enter")).unwrap();
    assert_eq!((r.text.as_str(), r.fresh_in, r.cached_in, r.out), ("key enter", 5, 64, 3));
    assert!(deepseek::read(&v("length", "drag 0,0 1")).is_err());
    assert!(deepseek::read(&v("stop", " ")).is_err());
}

#[test]
fn fill_tool_is_recognised() {
    assert!(is_fill_tool("canvas 1032x637 px, active tool: Utilisation de l’outil Remplissage avec de la couleur"));
    assert!(!is_fill_tool("canvas 1032x637 px, active tool: Utilisation de l’outil Pinceau sur la zone de dessin"));
}

#[test]
fn picture_keeps_its_colours() {
    // One orange pixel, one blue, in BGRA.
    let b = pic::png(2, 1, &[0, 128, 255, 0, 255, 0, 0, 0]).unwrap();
    let mut r = png::Decoder::new(&b[..]).read_info().unwrap();
    let mut out = vec![0; r.output_buffer_size()];
    r.next_frame(&mut out).unwrap();
    assert_eq!(out, [255, 128, 0, 0, 0, 255]);
    assert!(pic::b64(&b).starts_with("iVBOR"));
}

#[test]
fn only_sentences_are_skipped() {
    assert!(is_prose("The orange circle is drawn. Now fill it yellow."));
    for l in ["press #12", "Press the button number twelve now", "rightclick 3 4 5 6 7", "I will click", "```", "Type a b c d e"] {
        assert!(!is_prose(l), "{l:?} was skipped");
    }
}

#[test]
fn lines_come_out_while_the_model_writes() {
    let part = |t: &str| serde_json::json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": t}}});
    let whole = serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "open notepad\ntype C:\\a.txt"}]}});
    let end = serde_json::json!({"type": "result", "is_error": false, "usage": {"output_tokens": 9}});
    let mut s = claude::Stream::default();
    s.feed(&part("open note")).unwrap();
    assert_eq!(s.line(), None);
    s.feed(&part("pad\ntype C:\\a")).unwrap();
    assert_eq!(s.line().as_deref(), Some("open notepad"));
    // Half a path must never be typed.
    assert_eq!(s.line(), None);
    s.feed(&part(".txt")).unwrap();
    s.feed(&whole).unwrap();
    assert_eq!(s.line(), None);
    s.feed(&end).unwrap();
    assert_eq!(s.line().as_deref(), Some("type C:\\a.txt"));
    assert_eq!((s.line(), s.finished, s.reply.out), (None, true, 9));
    // Without partial events, everything comes at the end, once.
    let mut s = claude::Stream::default();
    s.feed(&whole).unwrap();
    assert_eq!(s.line(), None);
    s.feed(&end).unwrap();
    assert_eq!((s.line().as_deref(), s.line().as_deref(), s.line()), (Some("open notepad"), Some("type C:\\a.txt"), None));
    assert!(claude::Stream::default().feed(&serde_json::json!({"type": "result", "is_error": true})).is_err());
}

#[test]
fn enter_risk_judge_rules() {
    let dir = |_: &str| true;
    let ambig = el("OK", Role::Button, "");
    let risky = el("Envoyer", Role::Button, "");
    let low = RiskAssessment { risk: 0.02, saw_frame: true, reason: "harmless confirm".into() };
    let border = RiskAssessment { risk: 0.05, saw_frame: true, reason: "at threshold".into() };
    let high = RiskAssessment { risk: 0.25, saw_frame: true, reason: "unclear dialog".into() };
    let blind = RiskAssessment { risk: 0.0, saw_frame: false, reason: "no screenshot".into() };
    let nan = RiskAssessment { risk: f32::NAN, saw_frame: true, reason: "bad score".into() };
    let neg = RiskAssessment { risk: -0.01, saw_frame: true, reason: "bad score".into() };

    // Ambiguous button (Verdict::Judge) passes only with saw_frame && 0.0 <= risk < 0.05
    assert!(may_enter_with_judge(Some(&ambig), Place::Other, None, Some(&low), dir, |_| false).is_ok());
    assert!(may_enter_with_judge(None, Place::Other, None, Some(&low), dir, |_| false).is_ok());

    // Refused when no judge, blind judge, >= 0.05, negative, or NaN
    assert!(may_enter_with_judge(Some(&ambig), Place::Other, None, None, dir, |_| false).is_err());
    assert!(may_enter_with_judge(Some(&ambig), Place::Other, None, Some(&blind), dir, |_| false).is_err());
    assert!(may_enter_with_judge(Some(&ambig), Place::Other, None, Some(&border), dir, |_| false).is_err());
    assert!(may_enter_with_judge(Some(&ambig), Place::Other, None, Some(&high), dir, |_| false).is_err());
    assert!(may_enter_with_judge(Some(&ambig), Place::Other, None, Some(&nan), dir, |_| false).is_err());
    assert!(may_enter_with_judge(Some(&ambig), Place::Other, None, Some(&neg), dir, |_| false).is_err());

    // High-risk target (Verdict::Ask) NEVER passes even with risk = 0.0 and saw_frame = true
    let zero = RiskAssessment { risk: 0.0, saw_frame: true, reason: "trying to bypass".into() };
    assert!(may_enter_with_judge(Some(&risky), Place::Other, None, Some(&zero), dir, |_| false).is_err());

    // Dialog overwrite guard still refuses even when judge says risk < 0.05
    assert!(may_enter_with_judge(Some(&ambig), Place::Dialog, Some("C:\\a.txt"), Some(&low), dir, |_| true).is_err());
}

#[test]
fn risk_assessment_json_parsing() {
    let ok = RiskAssessment::parse_json(r#"{"risk": 0.01, "reason": "search box"}"#, true).unwrap();
    assert_eq!(ok.risk, 0.01);
    assert!(ok.saw_frame);
    assert_eq!(ok.reason, "search box");

    assert!(RiskAssessment::parse_json(r#"{"risk": 1.5, "reason": "oob"}"#, true).is_err());
    assert!(RiskAssessment::parse_json(r#"{"reason": "missing risk"}"#, true).is_err());
    assert!(RiskAssessment::parse_json("not json", true).is_err());
}

#[test]
fn parses_focus_value_and_look_gestures() {
    assert_eq!(parse_line("focus #12").unwrap(), Action::Focus(12));
    assert_eq!(parse_line("focus 3").unwrap(), Action::Focus(3));
    assert!(parse_line("focus nope").is_err());

    assert_eq!(parse_line("value #2 hello world").unwrap(), Action::Value(2, "hello world".into()));
    assert!(parse_line("value #2").is_err());
    assert!(parse_line("value #2 ").is_err());
    assert!(parse_line("value #2 a\nb").is_err());

    assert_eq!(parse_line("look").unwrap(), Action::Look);
    assert_eq!(parse_line("look dirty").unwrap(), Action::LookDirty);
    assert_eq!(parse_line("look 100 50 300 200").unwrap(), Action::LookRegion(100, 50, 300, 200));
    assert!(parse_line("look -1 0 100 100").is_err());
    assert!(parse_line("look 0 0 0 100").is_err());
    assert!(parse_line("look 10 20").is_err());

    // Outlook guard still blocks focus, value, and look.
    assert!(!outlook_allows(&Action::Focus(1)));
    assert!(!outlook_allows(&Action::Value(1, "x".into())));
    assert!(!outlook_allows(&Action::Look));
    assert!(!outlook_allows(&Action::LookDirty));
    assert!(!outlook_allows(&Action::LookRegion(0, 0, 50, 50)));
}

#[test]
fn only_listed_games_open_and_only_arrows_play() {
    assert_eq!(parse_line("open game pixel-pursuit"), Ok(Action::Open(App::Game("pixel-pursuit"))));
    for bad in ["open game autre-chose", "open game https://example.com", "open game ../x", "open game "] {
        assert!(parse_line(bad).is_err(), "{bad}");
    }
    for ok in ["key up", "key down", "key left", "key right"] {
        assert!(game_allows(&parse_line(ok).unwrap()), "{ok}");
    }
    for no in ["key esc", "key ctrl+l", "key enter", "type bonjour", "press #1"] {
        assert!(!game_allows(&parse_line(no).unwrap()), "{no}");
    }
}

#[test]
fn only_an_arrow_is_held_and_never_for_long() {
    assert_eq!(parse_line("open game casse-briques"), Ok(Action::Open(App::Game("casse-briques"))));
    assert_eq!(parse_line("hold left 120"), Ok(Action::Hold("left".into(), 120)));
    assert_eq!(parse_line("hold right 999999"), Ok(Action::Hold("right".into(), HOLD_MAX_MS)));
    assert!(game_allows(&parse_line("hold left 120").unwrap()));
    assert!(!game_allows(&Action::Hold("left".into(), HOLD_MAX_MS + 1)));
    assert!(!outlook_allows(&parse_line("hold left 120").unwrap()));
    for bad in ["hold", "hold left", "hold ctrl 50", "hold space 50", "hold enter 50", "hold left x", "hold left -5"] {
        assert!(parse_line(bad).is_err(), "{bad}");
    }
}
