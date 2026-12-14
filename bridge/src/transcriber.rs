use crate::config::AUTO_LANGUAGE;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;
use thiserror::Error;
use tracing::info;
use transcribe_cpp::{Feature, Model, RunOptions, Session};

#[derive(Debug, Error)]
pub enum TranscribeError {
    #[error("failed to load model {path}: {message}")]
    Load { path: String, message: String },
    #[error("transcription failed: {0}")]
    Inference(String),
}

/// Per-run options for [`Transcriber::transcribe`].
#[derive(Debug)]
pub struct TranscribeOptions<'a> {
    /// ISO hint (e.g. `"sv"`), or `None` to autodetect.
    pub language: Option<&'a str>,
    /// Custom terms in priority order; empty unless the model supports them.
    pub vocabulary: &'a [String],
}

/// The languages a **Model** reports it can transcribe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageSupport {
    /// ISO codes such as `"sv"`, as the model reports them.
    pub languages: Vec<String>,
    /// Whether the model can detect the spoken language itself (`auto`).
    pub detects_language: bool,
}

impl LanguageSupport {
    pub fn supports(&self, code: &str) -> bool {
        self.languages.iter().any(|l| l.eq_ignore_ascii_case(code))
    }
}

/// The language hint to pass for the configured `language`: `None` for
/// `auto`, and `None` for a language the model does not support, so it falls
/// back to its own default instead of failing. A model that does not report
/// its languages (`support` is `None`) gets the configured language as is.
pub fn language_hint<'a>(
    configured: &'a str,
    support: Option<&LanguageSupport>,
) -> Option<&'a str> {
    if configured.eq_ignore_ascii_case(AUTO_LANGUAGE) {
        return None;
    }
    match support {
        Some(support) if !support.supports(configured) => None,
        _ => Some(configured),
    }
}

pub trait Transcriber: Send + Sync {
    fn model_name(&self) -> &str;
    /// Whether the model accepts [`TranscribeOptions::vocabulary`].
    fn supports_vocabulary(&self) -> bool {
        false
    }
    /// The model's languages, or `None` when it does not report them.
    fn language_support(&self) -> Option<&LanguageSupport> {
        None
    }
    fn transcribe(
        &self,
        pcm_f32: &[f32],
        options: &TranscribeOptions,
    ) -> Result<String, TranscribeError>;
}

/// The model name shown in the Status Menu and sent in `hello`: the file stem.
pub fn model_name_of(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// A local `transcribe-cpp` model on Metal: GGUF (e.g. Parakeet) or a
/// whisper.cpp `.bin`; the format is detected from the file header.
pub struct LocalTranscriber {
    model_name: String,
    supports_vocabulary: bool,
    language_support: Option<LanguageSupport>,
    _model: Model,
    session: Mutex<Session>,
}

impl LocalTranscriber {
    /// Load `path` and warm it up with 0.5 s of silence, using the configured
    /// `language` if the model supports it (see [`language_hint`]).
    pub fn load_and_warmup(path: &Path, language: &str) -> Result<Self, TranscribeError> {
        let load_err = |err: transcribe_cpp::Error| TranscribeError::Load {
            path: path.display().to_string(),
            message: err.to_string(),
        };
        let model_name = model_name_of(path);

        let t0 = Instant::now();
        let model = Model::load(path).map_err(load_err)?;
        let mut session = model.session().map_err(load_err)?;
        let supports_vocabulary = model.supports(Feature::Vocabulary);
        let language_support = model
            .capabilities()
            .ok()
            .filter(|caps| !caps.languages.is_empty())
            .map(|caps| LanguageSupport {
                languages: caps.languages,
                detects_language: caps.supports_language_detect,
            });
        info!(
            "Loaded {model_name} in {} ms (vocabulary {}, {})",
            t0.elapsed().as_millis(),
            if supports_vocabulary {
                "supported"
            } else {
                "not supported"
            },
            match &language_support {
                Some(s) => format!(
                    "{} language{}{}",
                    s.languages.len(),
                    if s.languages.len() == 1 { "" } else { "s" },
                    if s.detects_language {
                        ", detects language"
                    } else {
                        ""
                    }
                ),
                None => "languages not reported".to_string(),
            }
        );

        let warmup_pcm = vec![0.0f32; 8_000]; // 0.5 s @ 16 kHz
        let opts = RunOptions {
            language: language_hint(language, language_support.as_ref()).map(str::to_string),
            ..Default::default()
        };
        let t1 = Instant::now();
        session
            .run(&warmup_pcm, &opts)
            .map_err(|err| TranscribeError::Inference(err.to_string()))?;
        info!(
            "Warmed up {model_name} (Metal) in {} ms",
            t1.elapsed().as_millis()
        );

        Ok(Self {
            model_name,
            supports_vocabulary,
            language_support,
            _model: model,
            session: Mutex::new(session),
        })
    }
}

impl Transcriber for LocalTranscriber {
    fn model_name(&self) -> &str {
        &self.model_name
    }

    fn supports_vocabulary(&self) -> bool {
        self.supports_vocabulary
    }

    fn language_support(&self) -> Option<&LanguageSupport> {
        self.language_support.as_ref()
    }

    fn transcribe(
        &self,
        pcm_f32: &[f32],
        options: &TranscribeOptions,
    ) -> Result<String, TranscribeError> {
        let mut session = self
            .session
            .lock()
            .map_err(|err| TranscribeError::Inference(format!("session lock poisoned: {err}")))?;
        let opts = RunOptions {
            language: options.language.map(str::to_string),
            vocabulary: options.vocabulary.to_vec(),
            ..Default::default()
        };
        let result = session
            .run(pcm_f32, &opts)
            .map_err(|err| TranscribeError::Inference(err.to_string()))?;
        Ok(result.text)
    }
}

pub fn pcm_i16_le_to_f32(raw_bytes: &[u8]) -> Vec<f32> {
    raw_bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| i16::from_le_bytes(pair) as f32 / 32_768.0)
        .collect()
}

pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}
