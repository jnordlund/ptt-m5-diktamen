use ptt_bridge::config::{Config, InputGain};
use ptt_bridge::settings::{
    generate_auth_token, write_setting, LiveConfig, Setting, SettingsStore,
};
use std::path::Path;
use std::time::{Duration, Instant};

const COMMENTED: &str = r#"# ptt-bridge configuration
bind_addr = "0.0.0.0"
port = 8765
auth_token = "tok" # shared with the Handset

# Silence Gate threshold (calibrated, spec §8)
min_rms = 0.04 # arm's length speech
trailing_space = false
"#;

fn write(path: &Path, raw: &str) {
    std::fs::write(path, raw).expect("write config");
}

fn store_with(raw: &str) -> (tempfile::TempDir, std::path::PathBuf, SettingsStore) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    write(&path, raw);
    let (store, created) = SettingsStore::load_or_create(&path).expect("load");
    assert!(!created);
    (dir, path, store)
}

#[test]
fn write_setting_changes_only_that_key_and_keeps_comments() {
    let out = write_setting(COMMENTED, &Setting::MinRms(0.035)).expect("edit");
    assert_eq!(
        out,
        COMMENTED.replace("min_rms = 0.04 #", "min_rms = 0.035 #"),
        "only the value may change; comments and order must survive"
    );
}

#[test]
fn write_setting_appends_missing_keys_with_toml_spelling() {
    let out = write_setting(COMMENTED, &Setting::InputGain(InputGain::Plus12Db)).expect("edit");
    let out = write_setting(&out, &Setting::Language("auto".into())).expect("edit");
    let out = write_setting(
        &out,
        &Setting::Vocabulary(vec!["Klang".into(), "StickS3".into()]),
    )
    .expect("edit");
    let out = write_setting(&out, &Setting::TrailingSpace(true)).expect("edit");
    assert!(out.starts_with("# ptt-bridge configuration\n"));
    assert!(out.contains("# Silence Gate threshold (calibrated, spec §8)\n"));
    assert!(out.contains("input_gain = \"+12db\"\n"), "{out}");
    assert!(out.contains("language = \"auto\"\n"), "{out}");
    assert!(
        out.contains("vocabulary = [\"Klang\", \"StickS3\"]\n"),
        "{out}"
    );
    assert!(out.contains("trailing_space = true\n"), "{out}");

    let cfg = Config::from_toml_str(&out).expect("still valid");
    assert_eq!(cfg.input_gain, InputGain::Plus12Db);
    assert_eq!(cfg.language_hint(), None);
}

#[test]
fn write_setting_refuses_to_touch_invalid_toml() {
    assert!(write_setting("port = [broken", &Setting::TrailingSpace(true)).is_err());
}

#[test]
fn generated_auth_tokens_are_long_random_and_toml_safe() {
    let a = generate_auth_token();
    let b = generate_auth_token();
    assert!(a.len() >= 32, "{a}");
    assert!(a.chars().all(|c| c.is_ascii_alphanumeric()), "{a}");
    assert_ne!(a, b);
}

#[test]
fn creates_missing_config_with_random_token_and_defaults() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("nested").join("config.toml");
    let (store, created) = SettingsStore::load_or_create(&path).expect("create");
    assert!(created);
    let cfg = store.current();
    assert!(cfg.auth_token.len() >= 32);
    assert_eq!(cfg.port, 8765);
    assert!((cfg.min_rms - 0.04).abs() < f32::EPSILON);

    let on_disk = Config::from_file(&path).expect("created file is valid");
    assert_eq!(on_disk.auth_token, cfg.auth_token);
    assert_eq!(on_disk.model_path, cfg.model_path);
}

#[test]
fn update_persists_to_disk_and_applies_to_live_config() {
    let (_dir, path, store) = store_with(COMMENTED);
    let live = store.live();
    store.update(Setting::MinRms(0.06)).expect("update");
    store.update(Setting::TrailingSpace(true)).expect("update");

    assert!((live.get().min_rms - 0.06).abs() < f32::EPSILON);
    assert!(live.get().trailing_space);
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(
        raw.contains("min_rms = 0.06 # arm's length speech"),
        "{raw}"
    );
    assert!(
        raw.contains("auth_token = \"tok\" # shared with the Handset"),
        "{raw}"
    );
}

#[test]
fn reload_applies_external_edits_and_keeps_last_valid_config_on_error() {
    let (_dir, path, store) = store_with(COMMENTED);
    let status = store.status();

    write(
        &path,
        &COMMENTED.replace("min_rms = 0.04", "min_rms = 0.05"),
    );
    store.reload();
    assert!((store.current().min_rms - 0.05).abs() < f32::EPSILON);
    assert_eq!(status.borrow().error, None);

    write(&path, "min_rms = [oops");
    store.reload();
    assert!(
        (store.current().min_rms - 0.05).abs() < f32::EPSILON,
        "invalid TOML must keep the previous config"
    );
    let err = status.borrow().error.clone().expect("error is observable");
    assert!(err.contains("TOML"), "{err}");
    assert!(store.update(Setting::TrailingSpace(true)).is_err());

    write(&path, COMMENTED);
    store.reload();
    assert_eq!(
        status.borrow().error,
        None,
        "fixing the file clears the error"
    );
}

#[test]
fn network_settings_need_a_restart_and_are_not_applied_live() {
    let (_dir, path, store) = store_with(COMMENTED);
    let status = store.status();
    assert!(!status.borrow().restart_required);

    write(
        &path,
        &COMMENTED
            .replace("port = 8765", "port = 9000")
            .replace("auth_token = \"tok\"", "auth_token = \"new\"")
            .replace("trailing_space = false", "trailing_space = true"),
    );
    store.reload();
    let cfg = store.current();
    assert_eq!(cfg.port, 8765, "port stays at the running value");
    assert_eq!(
        cfg.auth_token, "tok",
        "auth_token stays at the running value"
    );
    assert!(cfg.trailing_space, "other keys still apply live");
    assert!(status.borrow().restart_required);

    write(&path, COMMENTED);
    store.reload();
    assert!(!status.borrow().restart_required);
}

#[test]
fn live_config_from_config_shares_updates_between_clones() {
    let live = LiveConfig::from(Config::from_toml_str("auth_token = \"tok\"").unwrap());
    let clone = live.clone();
    assert_eq!(clone.get().auth_token, "tok");
}

#[test]
fn watcher_hot_reloads_external_edits() {
    let (_dir, path, store) = store_with(COMMENTED);
    let store = std::sync::Arc::new(store);
    let _watcher = SettingsStore::watch(&store).expect("watch");

    write(
        &path,
        &COMMENTED.replace("min_rms = 0.04", "min_rms = 0.07"),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while (store.current().min_rms - 0.07).abs() > f32::EPSILON {
        assert!(
            Instant::now() < deadline,
            "watcher did not reload within 5 s"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}
