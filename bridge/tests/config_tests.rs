use ptt_bridge::config::{Config, ConfigError};

#[test]
fn parses_minimal_config_with_spec_defaults() {
    let cfg = Config::from_toml_str(r#"auth_token = "super-secret-token""#).expect("valid config");

    assert_eq!(cfg.bind_addr, "0.0.0.0");
    assert_eq!(cfg.port, 8765);
    assert_eq!(cfg.auth_token, "super-secret-token");
    assert_eq!(cfg.language, "sv");
    assert_eq!(cfg.min_duration_ms, 250);
    assert!((cfg.min_rms - 0.005).abs() < f32::EPSILON);
    assert_eq!(cfg.max_duration_s, 60);
    assert_eq!(cfg.restore_delay_ms, 150);
    assert!(!cfg.trailing_space);
    assert!(
        cfg.model_path
            .to_string_lossy()
            .ends_with("pianissimo-sv-Q8_0.gguf"),
        "unexpected default model_path: {:?}",
        cfg.model_path
    );
}

#[test]
fn parses_custom_paste_settings_from_toml() {
    let cfg = Config::from_toml_str(
        r#"
auth_token = "tok"
restore_delay_ms = 220
trailing_space = true
"#,
    )
    .expect("valid config");
    assert_eq!(cfg.restore_delay_ms, 220);
    assert!(cfg.trailing_space);
}

#[test]
fn rejects_missing_or_blank_auth_token_and_invalid_toml() {
    assert!(matches!(
        Config::from_toml_str("port = 9000"),
        Err(ConfigError::EmptyAuthToken)
    ));
    assert!(matches!(
        Config::from_toml_str(r#"auth_token = "   ""#),
        Err(ConfigError::EmptyAuthToken)
    ));
    assert!(matches!(
        Config::from_toml_str("port = [not valid"),
        Err(ConfigError::Parse(_))
    ));
}

#[test]
fn example_config_file_parses_cleanly() {
    let raw = include_str!("../config.example.toml");
    let cfg = Config::from_toml_str(raw).expect("config.example.toml must stay valid");
    assert_eq!(cfg.port, 8765);
    assert_eq!(cfg.language, "sv");
}
