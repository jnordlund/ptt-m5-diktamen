use ptt_bridge::languages::language_name;
use ptt_bridge::transcriber::{language_hint, LanguageSupport};

fn whisper() -> LanguageSupport {
    LanguageSupport {
        languages: vec!["en".into(), "sv".into(), "no".into()],
        detects_language: true,
    }
}

fn pianissimo() -> LanguageSupport {
    LanguageSupport {
        languages: vec!["sv".into()],
        detects_language: false,
    }
}

#[test]
fn a_supported_language_is_passed_as_the_hint() {
    assert_eq!(language_hint("sv", Some(&pianissimo())), Some("sv"));
    assert_eq!(language_hint("EN", Some(&whisper())), Some("EN"));
}

#[test]
fn an_unsupported_language_falls_back_to_the_models_default() {
    assert_eq!(language_hint("en", Some(&pianissimo())), None);
}

#[test]
fn auto_never_sends_a_hint() {
    assert_eq!(language_hint("auto", Some(&whisper())), None);
    assert_eq!(language_hint("auto", Some(&pianissimo())), None);
    assert_eq!(language_hint("auto", None), None);
}

#[test]
fn an_unknown_model_gets_the_configured_language() {
    assert_eq!(language_hint("en", None), Some("en"));
}

#[test]
fn language_names_cover_the_whisper_codes() {
    assert_eq!(language_name("sv"), Some("Swedish"));
    assert_eq!(language_name("nn"), Some("Norwegian Nynorsk"));
    assert_eq!(language_name("no"), Some("Norwegian"));
    assert_eq!(language_name("haw"), Some("Hawaiian"));
    assert_eq!(language_name("xx"), None);
    for code in [
        "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv",
        "it", "id", "hi", "fi", "vi", "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no",
        "th", "ur", "hr", "bg", "lt", "la", "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr",
        "az", "sl", "kn", "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw",
        "gl", "mr", "pa", "si", "km", "sn", "yo", "so", "af", "oc", "ka", "be", "tg", "sd", "gu",
        "am", "yi", "lo", "uz", "fo", "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl",
        "mg", "as", "tt", "haw", "ln", "ha", "ba", "jw", "su", "yue",
    ] {
        assert!(language_name(code).is_some(), "no name for {code}");
    }
}
