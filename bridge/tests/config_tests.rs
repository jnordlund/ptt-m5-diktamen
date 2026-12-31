use ptt_bridge::config::{Config, ConfigError, InputGain};

#[test]
fn parses_minimal_config_with_spec_defaults() {
    let cfg = Config::from_toml_str(r#"auth_token = "super-secret-token""#).expect("valid config");

    assert_eq!(cfg.bind_addr, "0.0.0.0");
    assert_eq!(cfg.port, 8765);
    assert_eq!(cfg.auth_token, "super-secret-token");
    assert_eq!(cfg.language, "sv");
    assert_eq!(cfg.min_duration_ms, 250);
    assert!((cfg.min_rms - 0.04).abs() < f32::EPSILON);
    assert_eq!(cfg.max_duration_s, 120);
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

#[test]
fn phase3_keys_default_to_off_empty_and_swedish() {
    let cfg = Config::from_toml_str(r#"auth_token = "tok""#).expect("valid config");
    assert_eq!(cfg.input_gain, InputGain::Off);
    assert!(cfg.vocabulary.is_empty());
    assert_eq!(cfg.language_hint(), Some("sv"));
}

#[test]
fn parses_input_gain_vocabulary_and_auto_language() {
    for (raw, expected) in [
        ("off", InputGain::Off),
        ("+6db", InputGain::Plus6Db),
        ("+12db", InputGain::Plus12Db),
        ("+18db", InputGain::Plus18Db),
        ("auto", InputGain::Auto),
    ] {
        let cfg = Config::from_toml_str(&format!(
            "auth_token = \"tok\"\ninput_gain = \"{raw}\"\nlanguage = \"auto\"\nvocabulary = [\"Klang\", \"StickS3\"]\n"
        ))
        .expect("valid config");
        assert_eq!(cfg.input_gain, expected);
        assert_eq!(cfg.input_gain.as_str(), raw);
        assert_eq!(cfg.language_hint(), None, "\"auto\" must mean autodetect");
        assert_eq!(
            cfg.vocabulary,
            vec!["Klang".to_string(), "StickS3".to_string()]
        );
    }
}

#[test]
fn rejects_unknown_input_gain() {
    assert!(matches!(
        Config::from_toml_str("auth_token = \"tok\"\ninput_gain = \"+99db\""),
        Err(ConfigError::Parse(_))
    ));
}

#[test]
fn explicit_one_minute_limit_is_preserved() {
    let cfg = Config::from_toml_str("auth_token = 'test'\nmax_duration_s = 60").unwrap();
    assert_eq!(cfg.max_duration_s, 60);
}
