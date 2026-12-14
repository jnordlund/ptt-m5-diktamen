use ptt_bridge::config::{Config, InputGain};
use ptt_bridge::model::ModelEntry;
use ptt_bridge::protocol::{EmptyReason, ErrorCode};
use ptt_bridge::settings::{Setting, SettingsStatus};
use ptt_bridge::status::{
    BridgeEvent, LoginItem, MenuAction, MenuEntry, MenuItem, MenuSettings, SessionOutcome,
    StatusIcon, StatusModel,
};
use std::net::SocketAddr;
use std::path::PathBuf;

fn peer(s: &str) -> SocketAddr {
    s.parse().unwrap()
}

const PIANISSIMO: &str = "/models/pianissimo-sv-Q8_0.gguf";
const WHISPER: &str = "/models/kb-whisper-small-q5_0.bin";

fn ready_model() -> StatusModel {
    let mut m = StatusModel::default();
    m.apply(&BridgeEvent::AccessibilityTrusted(true));
    m.apply(&BridgeEvent::ModelLoaded {
        name: "pianissimo-sv-Q8_0".into(),
        path: PIANISSIMO.into(),
        vocabulary_supported: true,
    });
    m
}

fn loading(path: &str) -> BridgeEvent {
    let path = PathBuf::from(path);
    BridgeEvent::ModelLoading {
        name: path.file_stem().unwrap().to_string_lossy().into_owned(),
        path,
    }
}

fn config(extra: &str) -> Config {
    Config::from_toml_str(&format!("auth_token = \"tok\"\n{extra}")).unwrap()
}

fn models() -> Vec<ModelEntry> {
    vec![
        ModelEntry {
            name: "kb-whisper-small-q5_0".into(),
            path: WHISPER.into(),
            active: false,
        },
        ModelEntry {
            name: "pianissimo-sv-Q8_0".into(),
            path: PIANISSIMO.into(),
            active: true,
        },
    ]
}

fn menu_with(m: &StatusModel, cfg: &Config) -> Vec<MenuEntry> {
    let models = models();
    m.menu(Some(MenuSettings {
        config: cfg,
        models: &models,
    }))
}

/// Top-level disabled rows.
fn info_rows(entries: &[MenuEntry]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item(MenuItem {
                title,
                action: None,
                ..
            }) => Some(title.clone()),
            _ => None,
        })
        .collect()
}

/// Top-level enabled items.
fn actions(entries: &[MenuEntry]) -> Vec<(String, MenuAction)> {
    entries
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item(MenuItem {
                title,
                action: Some(action),
                ..
            }) => Some((title.clone(), action.clone())),
            _ => None,
        })
        .collect()
}

fn item<'a>(entries: &'a [MenuEntry], title: &str) -> &'a MenuItem {
    entries
        .iter()
        .find_map(|e| match e {
            MenuEntry::Item(item) if item.title == title => Some(item),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no item {title:?} in {entries:#?}"))
}

fn submenu<'a>(entries: &'a [MenuEntry], title: &str) -> &'a [MenuEntry] {
    entries
        .iter()
        .find_map(|e| match e {
            MenuEntry::Submenu { title: t, entries } if t == title => Some(entries.as_slice()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no submenu {title:?} in {entries:#?}"))
}

/// `(title, checked, enabled)` for every item in a submenu.
fn summary(entries: &[MenuEntry]) -> Vec<(String, bool, bool)> {
    entries
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item(item) => {
                Some((item.title.clone(), item.checked, item.action.is_some()))
            }
            _ => None,
        })
        .collect()
}

fn s(title: &str, checked: bool, enabled: bool) -> (String, bool, bool) {
    (title.to_string(), checked, enabled)
}

#[test]
fn starts_loading_with_disconnected_handset() {
    let mut m = StatusModel::default();
    m.apply(&BridgeEvent::AccessibilityTrusted(true));
    assert_eq!(m.icon(), StatusIcon::LoadingModel);
    assert_eq!(
        info_rows(&m.menu(None)),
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
        info_rows(&m.menu(None)),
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
    assert_eq!(info_rows(&m.menu(None))[0], "○ Handset frånkopplad");
}

#[test]
fn missing_accessibility_needs_attention_with_grant_action_on_top() {
    let mut m = ready_model();
    m.apply(&BridgeEvent::AccessibilityTrusted(false));
    assert_eq!(m.icon(), StatusIcon::NeedsAttention);
    assert_eq!(
        m.menu(None)[0],
        MenuEntry::action(
            "⚠ Ge behörighet för Hjälpmedel…",
            MenuAction::GrantAccessibility
        )
    );
    m.apply(&BridgeEvent::AccessibilityTrusted(true));
    assert_eq!(m.icon(), StatusIcon::Ready);
    assert!(!actions(&m.menu(None))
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
    let rows = info_rows(&m.menu(None));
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
fn restart_hint_and_fixed_actions_without_settings() {
    let mut m = ready_model();
    assert_eq!(
        actions(&m.menu(None)),
        vec![
            ("Visa logg…".to_string(), MenuAction::ShowLog),
            ("Starta om Bridge".to_string(), MenuAction::Restart),
            ("Avsluta PTT Bridge".to_string(), MenuAction::Quit),
        ]
    );
    m.apply(&BridgeEvent::Settings(SettingsStatus {
        error: None,
        restart_required: true,
    }));
    let entries = m.menu(None);
    let hint = entries
        .iter()
        .position(|e| *e == MenuEntry::info("Starta om för att tillämpa ändringar"))
        .expect("restart hint");
    assert_eq!(
        entries[hint + 1],
        MenuEntry::action("Starta om Bridge", MenuAction::Restart),
        "the hint sits right above Starta om Bridge"
    );
}

#[test]
fn model_hot_swap_shows_loading_then_the_new_model() {
    let mut m = ready_model();
    m.apply(&loading(WHISPER));
    assert_eq!(m.icon(), StatusIcon::LoadingModel);
    assert_eq!(
        info_rows(&m.menu(None))[1],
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
        path: WHISPER.into(),
        vocabulary_supported: false,
    });
    assert_eq!(m.icon(), StatusIcon::Ready);
    assert!(!m.vocabulary_supported);
    assert_eq!(m.model_path, Some(PathBuf::from(WHISPER)));
    assert_eq!(
        info_rows(&m.menu(None))[1],
        "Modell: kb-whisper-small-q5_0 · senast 300 ms"
    );
}

#[test]
fn failed_model_swap_needs_attention_until_the_next_attempt() {
    let mut m = ready_model();
    m.apply(&loading("/models/notes.bin"));
    m.apply(&BridgeEvent::ModelLoadFailed {
        name: "notes".into(),
        path: "/models/notes.bin".into(),
        message: "failed to load model /models/notes.bin: bad magic".into(),
    });
    assert_eq!(m.icon(), StatusIcon::NeedsAttention);
    let rows = info_rows(&m.menu(None));
    assert!(
        rows[0].starts_with("⚠ Kunde inte byta modell: notes: failed to load model"),
        "{rows:?}"
    );
    assert!(rows.contains(&"Modell: pianissimo-sv-Q8_0".to_string()));

    m.apply(&loading(WHISPER));
    assert_eq!(m.icon(), StatusIcon::LoadingModel);
    assert!(!info_rows(&m.menu(None)).iter().any(|r| r.starts_with('⚠')));
}

#[test]
fn settings_menu_layout_follows_the_spec() {
    let m = ready_model();
    let entries = menu_with(&m, &config(""));
    let titles: Vec<String> = entries
        .iter()
        .map(|e| match e {
            MenuEntry::Item(item) => item.title.clone(),
            MenuEntry::Submenu { title, .. } => format!("{title} ▸"),
            MenuEntry::Separator => "---".into(),
        })
        .collect();
    assert_eq!(
        titles,
        vec![
            "○ Handset frånkopplad",
            "Modell: pianissimo-sv-Q8_0",
            "---",
            "Förstärkning ▸",
            "Känslighet ▸",
            "Modell ▸",
            "Språk ▸",
            "Avslutande mellanslag",
            "Ordlista: 0 termer…",
            "---",
            "Pausa diktering",
            "---",
            "Kopiera auth-token",
            "Öppna config.toml…",
            "Visa logg…",
            "Starta om Bridge",
            "Avsluta PTT Bridge",
        ]
    );
    assert_eq!(
        item(&entries, "Kopiera auth-token").action,
        Some(MenuAction::CopyAuthToken)
    );
    assert_eq!(
        item(&entries, "Öppna config.toml…").action,
        Some(MenuAction::OpenConfig)
    );
}

#[test]
fn gain_submenu_checks_the_current_value_and_sets_input_gain() {
    let m = ready_model();
    let entries = menu_with(&m, &config("input_gain = \"+12db\""));
    let gain = submenu(&entries, "Förstärkning");
    assert_eq!(
        summary(gain),
        vec![
            s("Av", false, true),
            s("+6 dB", false, true),
            s("+12 dB", true, true),
            s("+18 dB", false, true),
            s("Auto", false, true),
        ]
    );
    assert_eq!(
        item(gain, "Auto").action,
        Some(MenuAction::Set(Setting::InputGain(InputGain::Auto)))
    );
}

#[test]
fn sensitivity_submenu_maps_presets_and_shows_a_custom_file_value() {
    let m = ready_model();
    let entries = menu_with(&m, &config("min_rms = 0.035"));
    let sens = submenu(&entries, "Känslighet");
    assert_eq!(
        summary(sens),
        vec![
            s("Låg", false, true),
            s("Normal", false, true),
            s("Hög", true, true),
        ]
    );
    assert_eq!(
        item(sens, "Låg").action,
        Some(MenuAction::Set(Setting::MinRms(0.06)))
    );

    let entries = menu_with(&m, &config("min_rms = 0.05"));
    assert_eq!(
        summary(submenu(&entries, "Känslighet")),
        vec![
            s("Låg", false, true),
            s("Normal", false, true),
            s("Hög", false, true),
            s("Eget (0.05)", true, false),
        ]
    );
}

#[test]
fn language_submenu_offers_swedish_and_auto() {
    let m = ready_model();
    let entries = menu_with(&m, &config("language = \"auto\""));
    let lang = submenu(&entries, "Språk");
    assert_eq!(
        summary(lang),
        vec![s("Svenska", false, true), s("Automatiskt", true, true)]
    );
    assert_eq!(
        item(lang, "Svenska").action,
        Some(MenuAction::Set(Setting::Language("sv".into())))
    );

    let entries = menu_with(&m, &config("language = \"en\""));
    assert_eq!(
        summary(submenu(&entries, "Språk")),
        vec![
            s("Svenska", false, true),
            s("Automatiskt", false, true),
            s("Eget (en)", true, false),
        ]
    );
}

#[test]
fn trailing_space_and_pause_are_checkboxes_that_toggle() {
    let mut m = ready_model();
    let entries = menu_with(&m, &config("trailing_space = true"));
    let trailing = item(&entries, "Avslutande mellanslag");
    assert!(trailing.checked);
    assert_eq!(
        trailing.action,
        Some(MenuAction::Set(Setting::TrailingSpace(false)))
    );
    let pause = item(&entries, "Pausa diktering");
    assert!(!pause.checked);
    assert_eq!(pause.action, Some(MenuAction::SetPaused(true)));

    m.apply(&BridgeEvent::Paused(true));
    assert_eq!(m.icon(), StatusIcon::Paused);
    let entries = menu_with(&m, &config(""));
    let pause = item(&entries, "Pausa diktering");
    assert!(pause.checked);
    assert_eq!(pause.action, Some(MenuAction::SetPaused(false)));

    m.apply(&BridgeEvent::Paused(false));
    assert_eq!(m.icon(), StatusIcon::Ready);
}

#[test]
fn vocabulary_row_counts_terms_or_says_the_model_lacks_support() {
    let mut m = ready_model();
    let cfg = config("vocabulary = [\"Klang\", \"StickS3\"]");
    let entries = menu_with(&m, &cfg);
    assert_eq!(
        item(&entries, "Ordlista: 2 termer…").action,
        Some(MenuAction::OpenConfig)
    );
    let one = config("vocabulary = [\"Klang\"]");
    item(&menu_with(&m, &one), "Ordlista: 1 term…");

    m.apply(&BridgeEvent::ModelLoaded {
        name: "kb-whisper-small-q5_0".into(),
        path: WHISPER.into(),
        vocabulary_supported: false,
    });
    let entries = menu_with(&m, &cfg);
    assert_eq!(
        item(&entries, "Ordlista: stöds inte av kb-whisper-small-q5_0").action,
        None
    );
}

#[test]
fn model_submenu_lists_models_checks_the_active_one_and_offers_a_file_picker() {
    let mut m = ready_model();
    let entries = menu_with(&m, &config(""));
    let models = submenu(&entries, "Modell");
    assert_eq!(
        summary(models),
        vec![
            s("kb-whisper-small-q5_0", false, true),
            s("pianissimo-sv-Q8_0", true, true),
            s("Välj fil…", false, true),
        ]
    );
    assert_eq!(models[2], MenuEntry::Separator);
    assert_eq!(
        item(models, "kb-whisper-small-q5_0").action,
        Some(MenuAction::SwapModel(WHISPER.into()))
    );
    assert_eq!(
        item(models, "Välj fil…").action,
        Some(MenuAction::ChooseModelFile)
    );

    m.apply(&loading(WHISPER));
    let entries = menu_with(&m, &config(""));
    assert_eq!(
        summary(submenu(&entries, "Modell")),
        vec![
            s("Laddar kb-whisper-small-q5_0…", false, false),
            s("pianissimo-sv-Q8_0", true, true),
            s("Välj fil…", false, true),
        ]
    );

    m.apply(&BridgeEvent::ModelLoadFailed {
        name: "kb-whisper-small-q5_0".into(),
        path: WHISPER.into(),
        message: "out of memory".into(),
    });
    let entries = menu_with(&m, &config(""));
    assert!(summary(submenu(&entries, "Modell")).contains(&s(
        "⚠ kb-whisper-small-q5_0: out of memory",
        false,
        false
    )));
}

#[test]
fn a_model_loading_from_outside_the_list_gets_its_own_row() {
    let mut m = ready_model();
    m.apply(&loading("/elsewhere/custom.gguf"));
    let entries = menu_with(&m, &config(""));
    assert_eq!(
        summary(submenu(&entries, "Modell"))[0],
        s("Laddar custom…", false, false)
    );
}

#[test]
fn loading_row_matches_the_model_file_not_just_its_name() {
    let mut m = ready_model();
    m.apply(&loading("/models/twin.bin"));
    let models = vec![
        ModelEntry {
            name: "twin".into(),
            path: "/models/twin.bin".into(),
            active: false,
        },
        ModelEntry {
            name: "twin".into(),
            path: "/models/twin.gguf".into(),
            active: false,
        },
    ];
    let cfg = config("");
    let entries = m.menu(Some(MenuSettings {
        config: &cfg,
        models: &models,
    }));
    assert_eq!(
        summary(submenu(&entries, "Modell")),
        vec![
            s("Laddar twin…", false, false),
            s("twin", false, true),
            s("Välj fil…", false, true),
        ]
    );
}

#[test]
fn failed_resume_needs_attention_until_pause_changes_again() {
    let mut m = ready_model();
    m.apply(&BridgeEvent::Paused(true));
    m.apply(&BridgeEvent::ResumeFailed {
        message: "Address already in use (os error 48)".into(),
    });
    assert_eq!(m.icon(), StatusIcon::NeedsAttention);
    let rows = info_rows(&m.menu(None));
    assert_eq!(
        rows[0],
        "⚠ Kunde inte återuppta diktering: Address already in use (os error 48)"
    );
    assert!(m.startup_error.is_none(), "not a startup failure");

    m.apply(&BridgeEvent::Paused(false));
    assert_eq!(m.icon(), StatusIcon::Ready);
    assert!(!info_rows(&m.menu(None)).iter().any(|r| r.starts_with('⚠')));
}

#[test]
fn launch_at_login_row_appears_only_for_the_installed_app() {
    let mut m = ready_model();
    let titles = |entries: &[MenuEntry]| -> Vec<String> {
        entries
            .iter()
            .filter_map(|e| match e {
                MenuEntry::Item(item) => Some(item.title.clone()),
                _ => None,
            })
            .collect()
    };
    assert!(!titles(&menu_with(&m, &config(""))).contains(&"Starta vid inloggning".to_string()));

    m.login_item = Some(LoginItem::Disabled);
    let entries = menu_with(&m, &config(""));
    let all = titles(&entries);
    let pause = all.iter().position(|t| t == "Pausa diktering").unwrap();
    assert_eq!(all[pause + 1], "Starta vid inloggning", "{all:?}");
    let login = item(&entries, "Starta vid inloggning");
    assert!(!login.checked);
    assert_eq!(login.action, Some(MenuAction::SetLaunchAtLogin(true)));

    m.login_item = Some(LoginItem::Enabled);
    let login = item(&menu_with(&m, &config("")), "Starta vid inloggning").clone();
    assert!(login.checked);
    assert_eq!(login.action, Some(MenuAction::SetLaunchAtLogin(false)));
}

#[test]
fn launch_at_login_awaiting_approval_opens_login_items_settings() {
    let mut m = ready_model();
    m.login_item = Some(LoginItem::RequiresApproval);
    let entries = menu_with(&m, &config(""));
    let login = item(
        &entries,
        "Starta vid inloggning: godkänn i Systeminställningar…",
    );
    assert!(!login.checked);
    assert_eq!(login.action, Some(MenuAction::OpenLoginItemsSettings));
}

#[test]
fn launch_at_login_works_without_a_settings_store() {
    let mut m = ready_model();
    m.login_item = Some(LoginItem::Enabled);
    let entries = m.menu(None);
    assert!(item(&entries, "Starta vid inloggning").checked);
}
