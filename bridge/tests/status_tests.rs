use ptt_bridge::config::{Config, InputGain};
use ptt_bridge::model::ModelEntry;
use ptt_bridge::protocol::{EmptyReason, ErrorCode};
use ptt_bridge::settings::{Setting, SettingsStatus};
use ptt_bridge::status::{
    BridgeEvent, LoginItem, MenuAction, MenuEntry, MenuItem, MenuSettings, SessionOutcome,
    StatusIcon, StatusModel,
};
use ptt_bridge::transcriber::LanguageSupport;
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
        languages: None,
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
        vec!["○ Handset disconnected", "Model: loading…"]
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
            "● Handset connected · 192.168.1.42 · 🔋 78%",
            "Model: pianissimo-sv-Q8_0 · last 212 ms",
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
    assert_eq!(info_rows(&m.menu(None))[0], "○ Handset disconnected");
}

#[test]
fn missing_accessibility_needs_attention_with_grant_action_on_top() {
    let mut m = ready_model();
    m.apply(&BridgeEvent::AccessibilityTrusted(false));
    assert_eq!(m.icon(), StatusIcon::NeedsAttention);
    assert_eq!(
        m.menu(None)[0],
        MenuEntry::action(
            "⚠ Grant Accessibility Access…",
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
        "⚠ Bridge could not start: failed to load model /x.gguf: not found"
    );
    assert!(rows[1].starts_with("⚠ config.toml: invalid TOML configuration: xxx"));
    assert!(rows[1].ends_with('…'));
    assert!(rows[1].chars().count() <= 100, "{}", rows[1]);
    assert!(rows.contains(&"Model: not loaded".to_string()));
}

#[test]
fn choosing_a_model_after_a_failed_start_clears_the_error() {
    let mut m = StatusModel::default();
    m.apply(&loading("/models/missing.gguf"));
    m.apply(&BridgeEvent::StartupFailed {
        message: "not found".into(),
    });
    assert_eq!(m.icon(), StatusIcon::NeedsAttention);
    assert!(m.loading_model.is_none());

    m.apply(&loading(PIANISSIMO));
    assert_eq!(m.icon(), StatusIcon::LoadingModel);
    assert!(m.startup_error.is_none());
}

#[test]
fn restart_hint_and_fixed_actions_without_settings() {
    let mut m = ready_model();
    assert_eq!(
        actions(&m.menu(None)),
        vec![
            ("Show Log…".to_string(), MenuAction::ShowLog),
            ("Restart Bridge".to_string(), MenuAction::Restart),
            ("Quit PTT Bridge".to_string(), MenuAction::Quit),
        ]
    );
    m.apply(&BridgeEvent::Settings(SettingsStatus {
        error: None,
        restart_required: true,
    }));
    let entries = m.menu(None);
    let hint = entries
        .iter()
        .position(|e| *e == MenuEntry::info("Restart to apply changes"))
        .expect("restart hint");
    assert_eq!(
        entries[hint + 1],
        MenuEntry::action("Restart Bridge", MenuAction::Restart),
        "the hint sits right above Restart Bridge"
    );
}

#[test]
fn model_hot_swap_shows_loading_then_the_new_model() {
    let mut m = ready_model();
    m.apply(&loading(WHISPER));
    assert_eq!(m.icon(), StatusIcon::LoadingModel);
    assert_eq!(
        info_rows(&m.menu(None))[1],
        "Model: pianissimo-sv-Q8_0 · loading kb-whisper-small-q5_0…"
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
        languages: None,
    });
    assert_eq!(m.icon(), StatusIcon::Ready);
    assert!(!m.vocabulary_supported);
    assert_eq!(m.model_path, Some(PathBuf::from(WHISPER)));
    assert_eq!(
        info_rows(&m.menu(None))[1],
        "Model: kb-whisper-small-q5_0 · last 300 ms"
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
        rows[0].starts_with("⚠ Could not switch model: notes: failed to load model"),
        "{rows:?}"
    );
    assert!(rows.contains(&"Model: pianissimo-sv-Q8_0".to_string()));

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
            "○ Handset disconnected",
            "Model: pianissimo-sv-Q8_0",
            "---",
            "Input Gain ▸",
            "Sensitivity ▸",
            "Model ▸",
            "Language ▸",
            "Trailing Space",
            "Vocabulary: 0 terms…",
            "---",
            "Pause Dictation",
            "---",
            "Copy Auth Token",
            "Open config.toml…",
            "Show Log…",
            "Restart Bridge",
            "Quit PTT Bridge",
        ]
    );
    assert_eq!(
        item(&entries, "Copy Auth Token").action,
        Some(MenuAction::CopyAuthToken)
    );
    assert_eq!(
        item(&entries, "Open config.toml…").action,
        Some(MenuAction::OpenConfig)
    );
}

#[test]
fn gain_submenu_checks_the_current_value_and_sets_input_gain() {
    let m = ready_model();
    let entries = menu_with(&m, &config("input_gain = \"+12db\""));
    let gain = submenu(&entries, "Input Gain");
    assert_eq!(
        summary(gain),
        vec![
            s("Off", false, true),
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
    let sens = submenu(&entries, "Sensitivity");
    assert_eq!(
        summary(sens),
        vec![
            s("Low", false, true),
            s("Normal", false, true),
            s("High", true, true),
        ]
    );
    assert_eq!(
        item(sens, "Low").action,
        Some(MenuAction::Set(Setting::MinRms(0.06)))
    );

    let entries = menu_with(&m, &config("min_rms = 0.05"));
    assert_eq!(
        summary(submenu(&entries, "Sensitivity")),
        vec![
            s("Low", false, true),
            s("Normal", false, true),
            s("High", false, true),
            s("Custom (0.05)", true, false),
        ]
    );
}

#[test]
fn language_submenu_falls_back_to_swedish_and_auto_while_languages_are_unknown() {
    let m = ready_model();
    let entries = menu_with(&m, &config("language = \"auto\""));
    let lang = submenu(&entries, "Language");
    assert_eq!(
        summary(lang),
        vec![s("Swedish", false, true), s("Auto-Detect", true, true)]
    );
    assert_eq!(
        item(lang, "Swedish").action,
        Some(MenuAction::Set(Setting::Language("sv".into())))
    );

    let entries = menu_with(&m, &config("language = \"en\""));
    assert_eq!(
        summary(submenu(&entries, "Language")),
        vec![
            s("Swedish", false, true),
            s("Auto-Detect", false, true),
            s("Custom (en)", true, false),
        ]
    );
}

fn with_languages(name: &str, path: &str, languages: &[&str], detects: bool) -> StatusModel {
    let mut m = ready_model();
    m.apply(&BridgeEvent::ModelLoaded {
        name: name.into(),
        path: path.into(),
        vocabulary_supported: true,
        languages: Some(LanguageSupport {
            languages: languages.iter().map(|l| l.to_string()).collect(),
            detects_language: detects,
        }),
    });
    m
}

fn pianissimo() -> StatusModel {
    with_languages("pianissimo-sv-Q8_0", PIANISSIMO, &["sv"], false)
}

fn whisper() -> StatusModel {
    with_languages(
        "kb-whisper-small-q5_0",
        WHISPER,
        &["en", "zh", "de", "sv", "fi", "no", "nn"],
        true,
    )
}

#[test]
fn language_submenu_offers_only_what_a_swedish_only_model_supports() {
    let entries = menu_with(&pianissimo(), &config("language = \"sv\""));
    let lang = submenu(&entries, "Language");
    assert_eq!(summary(lang), vec![s("Swedish", true, true)]);
    assert!(
        !lang.iter().any(|e| matches!(e, MenuEntry::Submenu { .. })),
        "no More Languages for a single-language model"
    );
}

#[test]
fn language_submenu_lists_a_multilingual_models_languages() {
    let entries = menu_with(&whisper(), &config("language = \"nn\""));
    let lang = submenu(&entries, "Language");
    assert_eq!(
        summary(lang),
        vec![
            s("Swedish", false, true),
            s("English", false, true),
            s("Auto-Detect", false, true),
        ]
    );
    assert_eq!(
        item(lang, "English").action,
        Some(MenuAction::Set(Setting::Language("en".into())))
    );
    let more = submenu(lang, "More Languages");
    assert_eq!(
        summary(more),
        vec![
            s("Chinese", false, true),
            s("Finnish", false, true),
            s("German", false, true),
            s("Norwegian", false, true),
            s("Norwegian Nynorsk", true, true),
        ],
        "sorted by name, without Swedish and English"
    );
    assert_eq!(
        item(more, "Finnish").action,
        Some(MenuAction::Set(Setting::Language("fi".into())))
    );
}

#[test]
fn a_language_the_model_does_not_support_is_shown_disabled_and_checked() {
    let entries = menu_with(&pianissimo(), &config("language = \"en\""));
    assert_eq!(
        summary(submenu(&entries, "Language")),
        vec![
            s("Swedish", false, true),
            s("English (not supported by pianissimo-sv-Q8_0)", true, false),
        ]
    );

    let entries = menu_with(&pianissimo(), &config("language = \"auto\""));
    assert_eq!(
        summary(submenu(&entries, "Language")),
        vec![
            s("Swedish", false, true),
            s(
                "Auto-Detect (not supported by pianissimo-sv-Q8_0)",
                true,
                false
            ),
        ]
    );

    let entries = menu_with(&pianissimo(), &config("language = \"xx\""));
    assert_eq!(
        summary(submenu(&entries, "Language")),
        vec![
            s("Swedish", false, true),
            s("xx (not supported by pianissimo-sv-Q8_0)", true, false),
        ]
    );
}

#[test]
fn trailing_space_and_pause_are_checkboxes_that_toggle() {
    let mut m = ready_model();
    let entries = menu_with(&m, &config("trailing_space = true"));
    let trailing = item(&entries, "Trailing Space");
    assert!(trailing.checked);
    assert_eq!(
        trailing.action,
        Some(MenuAction::Set(Setting::TrailingSpace(false)))
    );
    let pause = item(&entries, "Pause Dictation");
    assert!(!pause.checked);
    assert_eq!(pause.action, Some(MenuAction::SetPaused(true)));

    m.apply(&BridgeEvent::Paused(true));
    assert_eq!(m.icon(), StatusIcon::Paused);
    let entries = menu_with(&m, &config(""));
    let pause = item(&entries, "Pause Dictation");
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
        item(&entries, "Vocabulary: 2 terms…").action,
        Some(MenuAction::OpenConfig)
    );
    let one = config("vocabulary = [\"Klang\"]");
    item(&menu_with(&m, &one), "Vocabulary: 1 term…");

    m.apply(&BridgeEvent::ModelLoaded {
        name: "kb-whisper-small-q5_0".into(),
        path: WHISPER.into(),
        vocabulary_supported: false,
        languages: None,
    });
    let entries = menu_with(&m, &cfg);
    assert_eq!(
        item(
            &entries,
            "Vocabulary: not supported by kb-whisper-small-q5_0"
        )
        .action,
        None
    );
}

#[test]
fn model_submenu_lists_models_checks_the_active_one_and_offers_a_file_picker() {
    let mut m = ready_model();
    let entries = menu_with(&m, &config(""));
    let models = submenu(&entries, "Model");
    assert_eq!(
        summary(models),
        vec![
            s("kb-whisper-small-q5_0", false, true),
            s("pianissimo-sv-Q8_0", true, true),
            s("Choose File…", false, true),
        ]
    );
    assert_eq!(models[2], MenuEntry::Separator);
    assert_eq!(
        item(models, "kb-whisper-small-q5_0").action,
        Some(MenuAction::SwapModel(WHISPER.into()))
    );
    assert_eq!(
        item(models, "Choose File…").action,
        Some(MenuAction::ChooseModelFile)
    );

    m.apply(&loading(WHISPER));
    let entries = menu_with(&m, &config(""));
    assert_eq!(
        summary(submenu(&entries, "Model")),
        vec![
            s("Loading kb-whisper-small-q5_0…", false, false),
            s("pianissimo-sv-Q8_0", true, true),
            s("Choose File…", false, true),
        ]
    );

    m.apply(&BridgeEvent::ModelLoadFailed {
        name: "kb-whisper-small-q5_0".into(),
        path: WHISPER.into(),
        message: "out of memory".into(),
    });
    let entries = menu_with(&m, &config(""));
    assert!(summary(submenu(&entries, "Model")).contains(&s(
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
        summary(submenu(&entries, "Model"))[0],
        s("Loading custom…", false, false)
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
        summary(submenu(&entries, "Model")),
        vec![
            s("Loading twin…", false, false),
            s("twin", false, true),
            s("Choose File…", false, true),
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
        "⚠ Could not resume dictation: Address already in use (os error 48)"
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
    assert!(!titles(&menu_with(&m, &config(""))).contains(&"Open at Login".to_string()));

    m.login_item = Some(LoginItem::Disabled);
    let entries = menu_with(&m, &config(""));
    let all = titles(&entries);
    let pause = all.iter().position(|t| t == "Pause Dictation").unwrap();
    assert_eq!(all[pause + 1], "Open at Login", "{all:?}");
    let login = item(&entries, "Open at Login");
    assert!(!login.checked);
    assert_eq!(login.action, Some(MenuAction::SetLaunchAtLogin(true)));

    m.login_item = Some(LoginItem::Enabled);
    let login = item(&menu_with(&m, &config("")), "Open at Login").clone();
    assert!(login.checked);
    assert_eq!(login.action, Some(MenuAction::SetLaunchAtLogin(false)));
}

#[test]
fn launch_at_login_awaiting_approval_opens_login_items_settings() {
    let mut m = ready_model();
    m.login_item = Some(LoginItem::RequiresApproval);
    let entries = menu_with(&m, &config(""));
    let login = item(&entries, "Open at Login: Approve in System Settings…");
    assert!(!login.checked);
    assert_eq!(login.action, Some(MenuAction::OpenLoginItemsSettings));
}

#[test]
fn launch_at_login_works_without_a_settings_store() {
    let mut m = ready_model();
    m.login_item = Some(LoginItem::Enabled);
    let entries = m.menu(None);
    assert!(item(&entries, "Open at Login").checked);
}

#[test]
fn dims_the_ready_icon_while_no_handset_is_connected() {
    let mut m = ready_model();
    // Ready but nobody to dictate from (Handset asleep or out of range): dimmed.
    assert_eq!(m.icon(), StatusIcon::Ready);
    assert!(m.dim_icon());

    let handset = peer("192.168.1.42:51234");
    m.apply(&BridgeEvent::HandsetConnected { peer: handset });
    assert!(!m.dim_icon());

    m.apply(&BridgeEvent::HandsetDisconnected { peer: handset });
    assert!(m.dim_icon());
}

#[test]
fn never_dims_badged_icons_without_a_handset() {
    // Loading, paused and needs-attention badges matter more than the Handset link
    // and stay at full strength.
    let mut loading_model = StatusModel::default();
    loading_model.apply(&BridgeEvent::AccessibilityTrusted(true));
    assert_eq!(loading_model.icon(), StatusIcon::LoadingModel);
    assert!(!loading_model.dim_icon());

    let mut untrusted = ready_model();
    untrusted.apply(&BridgeEvent::AccessibilityTrusted(false));
    assert_eq!(untrusted.icon(), StatusIcon::NeedsAttention);
    assert!(!untrusted.dim_icon());
}
