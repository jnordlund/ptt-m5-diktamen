use crate::config::Config;
use crate::gain::apply_input_gain;
use crate::model::TranscriberSlot;
use crate::paster::Paster;
use crate::protocol::{BridgeMessage, EmptyReason, ErrorCode, EXPECTED_SAMPLE_RATE};
use crate::settings::LiveConfig;
use crate::status::{BridgeEvent, EventSink, SessionOutcome};
use crate::transcriber::{
    compute_rms, language_hint, pcm_i16_le_to_f32, TranscribeOptions, Transcriber,
};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::mpsc;

pub enum WorkerJob {
    Dictation {
        session_id: u64,
        boot_id: Option<u64>,
        pcm_bytes: Vec<u8>,
        reply_tx: mpsc::UnboundedSender<BridgeMessage>,
    },
    Enter {
        reply_tx: mpsc::UnboundedSender<BridgeMessage>,
    },
}

pub async fn run_worker(
    mut rx: mpsc::UnboundedReceiver<WorkerJob>,
    config: LiveConfig,
    model_slot: TranscriberSlot,
    paster: Arc<dyn Paster>,
    events: EventSink,
) {
    // One pending dictation per Handset. Serializing retries here also covers a
    // reconnect while the original paste is still running. Never cache audio.
    let mut last_reply: Option<((u64, u64), BridgeMessage)> = None;
    while let Some(job) = rx.recv().await {
        match job {
            WorkerJob::Dictation {
                session_id,
                boot_id,
                pcm_bytes,
                reply_tx,
            } => {
                let key = boot_id.map(|boot| (boot, session_id));
                let cached = last_reply.as_ref().filter(|(id, _)| Some(*id) == key);
                let response = if let Some((_, reply)) = cached {
                    reply.clone()
                } else {
                    // Settings are read per Dictation Session so Status Menu and
                    // config.toml changes apply to the next session.
                    let cfg = config.get();
                    // Resolved per session too, so a model hot-swap lands between sessions.
                    let tr = model_slot.get();
                    let ps = Arc::clone(&paster);

                    let reply = tokio::task::spawn_blocking(move || {
                        process_dictation_session(
                            session_id,
                            &pcm_bytes,
                            &cfg,
                            tr.as_ref(),
                            ps.as_ref(),
                        )
                    })
                    .await
                    .unwrap_or_else(|err| BridgeMessage::Error {
                        session_id: Some(session_id),
                        code: ErrorCode::WorkerPanic,
                        message: err.to_string(),
                    });

                    last_reply = key.map(|id| (id, reply.clone()));
                    reply
                };

                if let Some(outcome) = SessionOutcome::from_reply(&response) {
                    events.emit(BridgeEvent::SessionFinished {
                        session_id,
                        outcome,
                    });
                }
                let _ = reply_tx.send(response);
            }
            WorkerJob::Enter { reply_tx } => {
                let ps = Arc::clone(&paster);
                let result = tokio::task::spawn_blocking(move || ps.send_enter()).await;
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        let _ = reply_tx.send(BridgeMessage::Error {
                            session_id: None,
                            code: ErrorCode::PasteFailed,
                            message: err.to_string(),
                        });
                    }
                    Err(err) => {
                        let _ = reply_tx.send(BridgeMessage::Error {
                            session_id: None,
                            code: ErrorCode::WorkerPanic,
                            message: err.to_string(),
                        });
                    }
                }
            }
        }
    }
}

fn process_dictation_session(
    session_id: u64,
    pcm_bytes: &[u8],
    config: &Config,
    transcriber: &dyn Transcriber,
    paster: &dyn Paster,
) -> BridgeMessage {
    let mut pcm_f32 = pcm_i16_le_to_f32(pcm_bytes);
    let min_samples = (EXPECTED_SAMPLE_RATE as u64 * config.min_duration_ms / 1_000) as usize;
    if pcm_f32.len() < min_samples {
        return BridgeMessage::Empty {
            session_id,
            reason: EmptyReason::TooShort,
        };
    }

    let rms = compute_rms(&pcm_f32);
    if rms < config.min_rms {
        return BridgeMessage::Empty {
            session_id,
            reason: EmptyReason::Silence,
        };
    }

    // After the gate, so `min_rms` keeps measuring the raw microphone level.
    apply_input_gain(&mut pcm_f32, config.input_gain);

    let started = Instant::now();
    let options = TranscribeOptions {
        language: language_hint(&config.language, transcriber.language_support()),
        // Models without vocabulary support would only log warnings about it.
        vocabulary: if transcriber.supports_vocabulary() {
            &config.vocabulary
        } else {
            &[]
        },
    };
    match transcriber.transcribe(&pcm_f32, &options) {
        Ok(raw_text) => {
            let text = raw_text.trim().to_string();
            if text.is_empty() {
                return BridgeMessage::Empty {
                    session_id,
                    reason: EmptyReason::Blank,
                };
            }
            let latency_ms = started.elapsed().as_millis() as u64;
            let paste_text = if config.trailing_space {
                format!("{text} ")
            } else {
                text.clone()
            };
            if let Err(err) = paster.paste(&paste_text) {
                return BridgeMessage::Error {
                    session_id: Some(session_id),
                    code: ErrorCode::PasteFailed,
                    message: err.to_string(),
                };
            }
            BridgeMessage::Result {
                session_id,
                text,
                latency_ms,
            }
        }
        Err(err) => BridgeMessage::Error {
            session_id: Some(session_id),
            code: ErrorCode::TranscribeFailed,
            message: err.to_string(),
        },
    }
}
