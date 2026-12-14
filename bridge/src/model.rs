//! Model choice and hot-swap (`spec.md` §9 "Modellval & hot-swap").
//!
//! The [`TranscriberSlot`] holds the model that serves Dictation Sessions; the
//! worker resolves it once per session. The [`ModelManager`] loads a new model
//! in the background while the old one keeps serving, swaps it in between two
//! sessions, and persists `model_path` only once the load succeeded.

use crate::config::Config;
use crate::settings::{Setting, SettingsStore};
use crate::status::{BridgeEvent, EventSink};
use crate::transcriber::{model_name_of, TranscribeError, Transcriber};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::{info, warn};

/// The model currently serving Dictation Sessions.
#[derive(Clone)]
pub struct TranscriberSlot {
    inner: Arc<RwLock<Arc<dyn Transcriber>>>,
}

impl TranscriberSlot {
    pub fn new(transcriber: Arc<dyn Transcriber>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(transcriber)),
        }
    }

    /// The current model. A session keeps the model it resolved even if a
    /// swap happens meanwhile; the old model is dropped when it finishes.
    pub fn get(&self) -> Arc<dyn Transcriber> {
        Arc::clone(&self.inner.read().expect("transcriber slot poisoned"))
    }

    pub fn set(&self, transcriber: Arc<dyn Transcriber>) {
        *self.inner.write().expect("transcriber slot poisoned") = transcriber;
    }
}

impl<T: Transcriber + 'static> From<Arc<T>> for TranscriberSlot {
    fn from(transcriber: Arc<T>) -> Self {
        Self::new(transcriber)
    }
}

/// Loads and warms up the model at a path. Runs on a blocking thread.
pub type ModelLoader =
    Arc<dyn Fn(&Path) -> Result<Arc<dyn Transcriber>, TranscribeError> + Send + Sync>;

/// A model file the Status Menu can offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelEntry {
    pub name: String,
    pub path: PathBuf,
    pub active: bool,
}

/// The `*.gguf` and `*.bin` files in `dir`, sorted by name.
pub fn list_models(dir: &Path, active: &Path) -> std::io::Result<Vec<ModelEntry>> {
    let mut models: Vec<ModelEntry> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_model_file(path))
        .map(|path| ModelEntry {
            name: model_name_of(&path),
            active: path == active,
            path,
        })
        .collect();
    models.sort_by_key(|m| m.name.to_lowercase());
    Ok(models)
}

fn is_model_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf") || ext.eq_ignore_ascii_case("bin"))
}

/// Owns model hot-swap. Background tasks stop when the manager is dropped.
pub struct ModelManager {
    slot: TranscriberSlot,
    active_path: Arc<Mutex<PathBuf>>,
    request_tx: watch::Sender<PathBuf>,
    tasks: Vec<JoinHandle<()>>,
}

impl ModelManager {
    /// Start serving `initial` (loaded from `initial_path`). Must be called
    /// inside a tokio runtime. External edits of `model_path` in the store
    /// trigger the same hot-swap as [`ModelManager::swap_model`].
    pub fn start(
        initial: Arc<dyn Transcriber>,
        initial_path: PathBuf,
        store: Arc<SettingsStore>,
        loader: ModelLoader,
        events: EventSink,
    ) -> Self {
        let slot = TranscriberSlot::new(initial);
        let active_path = Arc::new(Mutex::new(initial_path.clone()));
        let (request_tx, request_rx) = watch::channel(initial_path.clone());
        let config = store.live().subscribe();

        let swapper = Swapper {
            slot: slot.clone(),
            active_path: Arc::clone(&active_path),
            store: Arc::clone(&store),
            loader,
            events,
        };
        let tasks = vec![
            tokio::spawn(swapper.run(request_rx)),
            tokio::spawn(follow_config(config, initial_path, request_tx.clone())),
        ];
        Self {
            slot,
            active_path,
            request_tx,
            tasks,
        }
    }

    pub fn slot(&self) -> TranscriberSlot {
        self.slot.clone()
    }

    /// The file the serving model was loaded from.
    pub fn active_path(&self) -> PathBuf {
        self.active_path
            .lock()
            .expect("active path poisoned")
            .clone()
    }

    /// Ask for `path` to be loaded and swapped in. Returns at once; progress
    /// is published as `ModelLoading` / `ModelLoaded` / `ModelLoadFailed`.
    /// A newer request supersedes one that is still loading.
    pub fn swap_model(&self, path: impl Into<PathBuf>) {
        self.request_tx.send_replace(path.into());
    }

    /// Models next to the active one, for the Status Menu.
    pub fn list_models(&self) -> std::io::Result<Vec<ModelEntry>> {
        let active = self.active_path();
        let dir = active.parent().unwrap_or(Path::new("."));
        list_models(dir, &active)
    }
}

impl Drop for ModelManager {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

struct Swapper {
    slot: TranscriberSlot,
    active_path: Arc<Mutex<PathBuf>>,
    store: Arc<SettingsStore>,
    loader: ModelLoader,
    events: EventSink,
}

impl Swapper {
    /// Serve swap requests one at a time; the newest request wins.
    async fn run(self, mut requests: watch::Receiver<PathBuf>) {
        // Set when `ModelLoading` was announced for a load that was then superseded.
        let mut announced_loading = false;
        while requests.changed().await.is_ok() {
            let path = requests.borrow_and_update().clone();
            if path == self.active() {
                if announced_loading {
                    self.announce_loaded();
                    announced_loading = false;
                }
                continue;
            }

            self.events.emit(BridgeEvent::ModelLoading {
                name: model_name_of(&path),
            });
            announced_loading = true;
            info!("Loading model {} in the background", path.display());
            let loader = Arc::clone(&self.loader);
            let load_path = path.clone();
            let result = tokio::task::spawn_blocking(move || loader(&load_path))
                .await
                .unwrap_or_else(|err| {
                    Err(TranscribeError::Load {
                        path: path.display().to_string(),
                        message: format!("loader panicked: {err}"),
                    })
                });

            let superseded = requests.has_changed().unwrap_or(false) && *requests.borrow() != path;
            if superseded {
                info!("Discarding {}: a newer model was requested", path.display());
                continue;
            }
            announced_loading = false;
            match result {
                Ok(transcriber) => self.activate(path, transcriber),
                Err(err) => {
                    warn!("Keeping {}: {err}", self.active().display());
                    self.events.emit(BridgeEvent::ModelLoadFailed {
                        path,
                        message: err.to_string(),
                    });
                }
            }
        }
    }

    fn active(&self) -> PathBuf {
        self.active_path
            .lock()
            .expect("active path poisoned")
            .clone()
    }

    fn activate(&self, path: PathBuf, transcriber: Arc<dyn Transcriber>) {
        self.slot.set(transcriber);
        *self.active_path.lock().expect("active path poisoned") = path.clone();
        info!("Switched to model {}", model_name_of(&path));
        if self.store.current().model_path != path {
            if let Err(err) = self.store.update(Setting::ModelPath(path)) {
                warn!("Model switched, but model_path could not be saved: {err}");
            }
        }
        self.announce_loaded();
    }

    fn announce_loaded(&self) {
        let transcriber = self.slot.get();
        self.events.emit(BridgeEvent::ModelLoaded {
            name: transcriber.model_name().to_string(),
            vocabulary_supported: transcriber.supports_vocabulary(),
        });
    }
}

/// Request a swap whenever `model_path` in the live settings changes.
async fn follow_config(
    mut config: watch::Receiver<Arc<Config>>,
    mut last: PathBuf,
    requests: watch::Sender<PathBuf>,
) {
    loop {
        let path = config.borrow_and_update().model_path.clone();
        if path != last {
            last = path.clone();
            requests.send_replace(path);
        }
        if config.changed().await.is_err() {
            break;
        }
    }
}
