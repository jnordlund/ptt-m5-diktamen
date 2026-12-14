use crate::config::Config;
use std::sync::Mutex;
use std::time::Instant;
use thiserror::Error;
use tracing::info;
use transcribe_cpp::{Model, RunOptions, Session};

#[derive(Debug, Error)]
pub enum TranscribeError {
    #[error("failed to load model {path}: {message}")]
    Load { path: String, message: String },
    #[error("transcription failed: {0}")]
    Inference(String),
}

pub trait Transcriber: Send + Sync {
    fn model_name(&self) -> &str;
    /// `language` is an ISO hint (e.g. `"sv"`), or `None` to autodetect.
    fn transcribe(
        &self,
        pcm_f32: &[f32],
        language: Option<&str>,
    ) -> Result<String, TranscribeError>;
}

pub struct PianissimoTranscriber {
    model_name: String,
    _model: Model,
    session: Mutex<Session>,
}

impl PianissimoTranscriber {
    pub fn load_and_warmup(config: &Config) -> Result<Self, TranscribeError> {
        let path_str = config.model_path.to_string_lossy().to_string();
        let model_name = config
            .model_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "pianissimo".to_string());

        let t0 = Instant::now();
        let model = Model::load(&config.model_path).map_err(|err| TranscribeError::Load {
            path: path_str.clone(),
            message: err.to_string(),
        })?;
        let mut session = model.session().map_err(|err| TranscribeError::Load {
            path: path_str,
            message: err.to_string(),
        })?;
        info!("Loaded {model_name} in {} ms", t0.elapsed().as_millis());

        let warmup_pcm = vec![0.0f32; 8_000]; // 0.5 s @ 16 kHz
        let opts = RunOptions {
            language: config.language_hint().map(str::to_string),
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
            _model: model,
            session: Mutex::new(session),
        })
    }
}

impl Transcriber for PianissimoTranscriber {
    fn model_name(&self) -> &str {
        &self.model_name
    }

    fn transcribe(
        &self,
        pcm_f32: &[f32],
        language: Option<&str>,
    ) -> Result<String, TranscribeError> {
        let mut session = self
            .session
            .lock()
            .map_err(|err| TranscribeError::Inference(format!("session lock poisoned: {err}")))?;
        let opts = RunOptions {
            language: language.map(str::to_string),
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
