use ptt_bridge::protocol::{EmptyReason, ErrorCode};
use ptt_bridge::settings::SettingsStatus;
use ptt_bridge::status::{
    BridgeEvent, MenuAction, MenuEntry, SessionOutcome, StatusIcon, StatusModel,
};
use std::net::SocketAddr;

fn peer(s: &str) -> SocketAddr {
    s.parse().unwrap()
}

fn ready_model() -> StatusModel {
    let mut m = StatusModel::default();
    m.apply(&BridgeEvent::AccessibilityTrusted(true));
    m.apply(&BridgeEvent::ModelLoaded {
        name: "pianissimo-sv-Q8_0".into(),
        vocabulary_supported: false,
    });
    m
}

fn info_rows(m: &StatusModel) -> Vec<String> {
    m.menu()
        .into_iter()
        .filter_map(|e| match e {
            MenuEntry::Info(t) => Some(t),
            _ => None,
        })
        .collect()
}

fn actions(m: &StatusModel) -> Vec<(String, MenuAction)> {
    m.menu()
        .into_iter()
        .filter_map(|e| match e {
            MenuEntry::Action { title, action } => Some((title, action)),
            _ => None,
        })
        .collect()
}

#[test]
fn starts_loading_with_disconnected_handset() {
    let mut m = StatusModel::default();
    m.apply(&BridgeEvent::AccessibilityTrusted(true));
    assert_eq!(m.icon(), StatusIcon::LoadingModel);
    assert_eq!(
        info_rows(&m),
        vec!["○ Handset frånkopplad", "Modell: laddar…"]
    );
}

#[test]
fn shows_connected_handset_battery_model_and_latency() {
    let mut m = ready_model();
    assert_eq!(m.icon(), StatusIcon::Ready);
    m.apply(&BridgeEvent::HandsetConnected {
        peer: peer("192.168.1.42:51234"),
    });
    m.apply(&BridgeEvent::Battery { pct: 78 });
    m.apply(&BridgeEvent::SessionStarted { session_id: 3 });
    assert_eq!(m.icon(), StatusIcon::Session);
    m.apply(&BridgeEvent::SessionFinished {
        session_id: 3,
        outcome: SessionOutcome::Transcribed { latency_ms: 212 },
    });
    assert_eq!(m.icon(), StatusIcon::Ready);
    assert_eq!(
        info_rows(&m),
        vec![
            "● Handset ansluten · 192.168.1.42 · 🔋 78 %",
            "Modell: pianissimo-sv-Q8_0 · senast 212 ms",
        ]
    );
}

#[test]
fn non_transcribed_outcomes_end_the_session_but_keep_last_latency() {
    let mut m = ready_model();
    for (id, outcome) in [
        (1, SessionOutcome::Transcribed { latency_ms: 90 }),
        (2, SessionOutcome::Empty(EmptyReason::Silence)),
        (3, SessionOutcome::Cancelled),
        (4, SessionOutcome::Failed(ErrorCode::PasteFailed)),
    ] {
        m.apply(&BridgeEvent::SessionStarted { session_id: id });
        m.apply(&BridgeEvent::SessionFinished {
            session_id: id,
            outcome,
        });
        assert_eq!(m.icon(), StatusIcon::Ready, "session {id}");
    }
    assert_eq!(m.last_latency_ms, Some(90));
}

#[test]
fn stale_session_finish_does_not_end_a_newer_session() {
    let mut m = ready_model();
    m.apply(&BridgeEvent::SessionStarted { session_id: 1 });
    m.apply(&BridgeEvent::SessionStarted { session_id: 2 });
    m.apply(&BridgeEvent::SessionFinished {
        session_id: 1,
        outcome: SessionOutcome::Transcribed { latency_ms: 50 },
    });
    assert_eq!(m.icon(), StatusIcon::Session);
}

#[test]
fn replaced_handset_disconnect_does_not_hide_the_new_connection() {
    let mut m = ready_model();
    let old = peer("192.168.1.10:1000");
    let new = peer("192.168.1.11:2000");
    m.apply(&BridgeEvent::HandsetConnected { peer: old });
    m.apply(&BridgeEvent::HandsetConnected { peer: new });
    m.apply(&BridgeEvent::HandsetDisconnected { peer: old });
    assert_eq!(m.handset, Some(new));
    m.apply(&BridgeEvent::HandsetDisconnected { peer: new });
    assert_eq!(m.handset, None);
    assert_eq!(info_rows(&m)[0], "○ Handset frånkopplad");
}

#[test]
fn missing_accessibility_needs_attention_with_grant_action_on_top() {
    let mut m = ready_model();
    m.apply(&BridgeEvent::AccessibilityTrusted(false));
    assert_eq!(m.icon(), StatusIcon::NeedsAttention);
    assert_eq!(
        m.menu()[0],
        MenuEntry::Action {
            title: "⚠ Ge behörighet för Hjälpmedel…".into(),
            action: MenuAction::GrantAccessibility,
        }
    );
    m.apply(&BridgeEvent::AccessibilityTrusted(true));
    assert_eq!(m.icon(), StatusIcon::Ready);
    assert!(!actions(&m)
        .iter()
        .any(|(_, a)| *a == MenuAction::GrantAccessibility));
}

#[test]
fn startup_failure_and_config_errors_are_shown_as_short_single_lines() {
    let mut m = StatusModel::default();
    m.apply(&BridgeEvent::AccessibilityTrusted(true));
    m.apply(&BridgeEvent::StartupFailed {
        message: "failed to load model /x.gguf: not found".into(),
    });
    m.apply(&BridgeEvent::Settings(SettingsStatus {
        error: Some(format!(
            "invalid TOML configuration: {}\nsecond line",
            "x".repeat(200)
        )),
        restart_required: false,
    }));
    assert_eq!(m.icon(), StatusIcon::NeedsAttention);
    let rows = info_rows(&m);
    assert_eq!(
        rows[0],
        "⚠ Bridge kunde inte starta: failed to load model /x.gguf: not found"
    );
    assert!(rows[1].starts_with("⚠ config.toml: invalid TOML configuration: xxx"));
    assert!(rows[1].ends_with('…'));
    assert!(rows[1].chars().count() <= 100, "{}", rows[1]);
    assert!(rows.contains(&"Modell: ej laddad".to_string()));
}

#[test]
fn restart_hint_and_fixed_actions() {
    let mut m = ready_model();
    assert_eq!(
        actions(&m),
        vec![
            ("Visa logg…".to_string(), MenuAction::ShowLog),
            ("Starta om Bridge".to_string(), MenuAction::Restart),
            ("Avsluta PTT Bridge".to_string(), MenuAction::Quit),
        ]
    );
    assert!(!info_rows(&m).iter().any(|r| r.contains("Starta om för")));
    m.apply(&BridgeEvent::Settings(SettingsStatus {
        error: None,
        restart_required: true,
    }));
    assert!(info_rows(&m).contains(&"Starta om för att tillämpa ändringar".to_string()));
}

#[test]
fn menu_action_tags_round_trip() {
    for action in [
        MenuAction::GrantAccessibility,
        MenuAction::ShowLog,
        MenuAction::Restart,
        MenuAction::Quit,
    ] {
        assert_eq!(MenuAction::from_tag(action.tag()), Some(action));
    }
    assert_eq!(MenuAction::from_tag(0), None);
}

#[test]
fn model_hot_swap_shows_loading_then_the_new_model() {
    let mut m = ready_model();
    m.apply(&BridgeEvent::ModelLoading {
        name: "kb-whisper-small-q5_0".into(),
    });
    assert_eq!(m.icon(), StatusIcon::LoadingModel);
    assert_eq!(
        info_rows(&m)[1],
        "Modell: pianissimo-sv-Q8_0 · laddar kb-whisper-small-q5_0…"
    );
    m.apply(&BridgeEvent::SessionStarted { session_id: 1 });
    assert_eq!(
        m.icon(),
        StatusIcon::Session,
        "the old model keeps serving sessions"
    );
    m.apply(&BridgeEvent::SessionFinished {
        session_id: 1,
        outcome: SessionOutcome::Transcribed { latency_ms: 300 },
    });

    m.apply(&BridgeEvent::ModelLoaded {
        name: "kb-whisper-small-q5_0".into(),
        vocabulary_supported: true,
    });
    assert_eq!(m.icon(), StatusIcon::Ready);
    assert!(m.vocabulary_supported);
    assert_eq!(
        info_rows(&m)[1],
        "Modell: kb-whisper-small-q5_0 · senast 300 ms"
    );
}

#[test]
fn failed_model_swap_needs_attention_until_the_next_attempt() {
    let mut m = ready_model();
    m.apply(&BridgeEvent::ModelLoading {
        name: "notes".into(),
    });
    m.apply(&BridgeEvent::ModelLoadFailed {
        name: "notes".into(),
        path: "/models/notes.bin".into(),
        message: "failed to load model /models/notes.bin: bad magic".into(),
    });
    assert_eq!(m.icon(), StatusIcon::NeedsAttention);
    let rows = info_rows(&m);
    assert!(
        rows[0].starts_with("⚠ Kunde inte byta modell: notes: failed to load model"),
        "{rows:?}"
    );
    assert!(rows.contains(&"Modell: pianissimo-sv-Q8_0".to_string()));

    m.apply(&BridgeEvent::ModelLoading {
        name: "kb-whisper-small-q5_0".into(),
    });
    assert_eq!(m.icon(), StatusIcon::LoadingModel);
    assert!(!info_rows(&m).iter().any(|r| r.starts_with('⚠')));
}
