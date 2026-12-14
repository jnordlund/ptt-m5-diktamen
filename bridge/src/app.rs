//! The menu bar app: AppKit owns the main thread, the Bridge runtime runs on
//! a background thread and reports [`BridgeEvent`]s that are rendered into
//! the Status Menu (`spec.md` §9, ADR-0001).

use crate::model::models_next_to;
use crate::service::{
    forward_settings_status, shutdown_signal, warn_if_accessibility_missing, watch_accessibility,
    RunningBridge,
};
use crate::settings::SettingsStore;
use crate::status::{
    BridgeEvent, EventSink, MenuAction, MenuEntry, MenuSettings, StatusIcon, StatusModel,
};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, sel, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSControlStateValueOn, NSImage, NSMenu,
    NSMenuDelegate, NSMenuItem, NSModalResponseOK, NSOpenPanel, NSPasteboard,
    NSPasteboardTypeString, NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{MainThreadMarker, NSArray, NSObject, NSObjectProtocol, NSString, NSURL};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tracing::{error, info, warn};

/// Quit must finish within 2 s (#24): cap the Bridge shutdown, then the runtime.
const BRIDGE_SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(1200);

const ACCESSIBILITY_SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

/// What the Status Menu asks of the Bridge runtime.
#[derive(Debug)]
enum Command {
    SwapModel(PathBuf),
    SetPaused(bool),
}

/// How the app should end once the Bridge runtime has shut down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exit {
    Quit,
    Restart,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and MenuTarget has no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PttBridgeMenuTarget"]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(menuAction:))]
        fn menu_action(&self, sender: &NSMenuItem) {
            if let Some(action) = action_for_tag(sender.tag()) {
                on_action(action);
            }
        }
    }

    unsafe impl NSObjectProtocol for MenuTarget {}

    unsafe impl NSMenuDelegate for MenuTarget {
        /// Re-read `config.toml` and the model folder every time the menu opens.
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, _menu: &NSMenu) {
            render();
        }
    }
);

impl MenuTarget {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// Main-thread UI state.
struct Ui {
    status_item: Retained<NSStatusItem>,
    menu: Retained<NSMenu>,
    target: Retained<MenuTarget>,
    model: StatusModel,
    rendered: Option<(StatusIcon, Vec<MenuEntry>)>,
    /// The action of each enabled item; an item's tag is its index + 1.
    actions: Vec<MenuAction>,
    /// `None` when `config.toml` could not be loaded at launch.
    store: Option<Arc<SettingsStore>>,
    commands: mpsc::UnboundedSender<Command>,
    exit_tx: watch::Sender<Option<Exit>>,
    log_path: PathBuf,
    /// The runtime thread has finished (or never started); exit directly.
    runtime_done: bool,
}

impl Ui {
    /// The serving model's file, or the configured one before it has loaded.
    fn active_model_path(&self) -> Option<PathBuf> {
        self.model
            .model_path
            .clone()
            .or_else(|| Some(self.store.as_ref()?.current().model_path.clone()))
    }
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// Run the menu bar app until the user quits. `store` is `Err` when
/// `config.toml` could not be loaded; the menu then shows the error.
pub fn run(store: Result<Arc<SettingsStore>, String>, log_path: PathBuf) {
    let mtm = MainThreadMarker::new().expect("the menu bar app must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let status_item =
        NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    status_item.setMenu(Some(&menu));

    let (exit_tx, exit_rx) = watch::channel(None);
    let (commands, command_rx) = mpsc::unbounded_channel();
    let target = MenuTarget::new(mtm);
    menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    let mut model = StatusModel::default();
    let runtime_done = match &store {
        Ok(_) => false,
        Err(message) => {
            model.apply(&BridgeEvent::StartupFailed {
                message: message.clone(),
            });
            true
        }
    };

    UI.with(|ui| {
        *ui.borrow_mut() = Some(Ui {
            status_item,
            menu,
            target,
            model,
            rendered: None,
            actions: Vec::new(),
            store: store.as_ref().ok().cloned(),
            commands,
            exit_tx,
            log_path,
            runtime_done,
        });
    });
    render();

    if let Ok(store) = store {
        std::thread::Builder::new()
            .name("bridge-runtime".into())
            .spawn(move || runtime_main(store, exit_rx, command_rx))
            .expect("spawn Bridge runtime thread");
    }

    app.run();
}

/// The Bridge runtime: runs until the menu asks to quit/restart or a signal arrives.
fn runtime_main(
    store: Arc<SettingsStore>,
    mut exit_rx: watch::Receiver<Option<Exit>>,
    mut commands: mpsc::UnboundedReceiver<Command>,
) {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(err) => {
            error!("failed to start tokio runtime: {err}");
            post_event(BridgeEvent::StartupFailed {
                message: err.to_string(),
            });
            post_finished(Exit::Quit);
            return;
        }
    };

    let exit = runtime.block_on(async move {
        let (events_tx, mut events_rx) = mpsc::unbounded_channel::<BridgeEvent>();
        tokio::spawn(async move {
            while let Some(event) = events_rx.recv().await {
                post_event(event);
            }
        });
        let sink = EventSink::new(events_tx.clone());

        let _watcher = SettingsStore::watch(&store)
            .map_err(|err| warn!("config.toml hot reload disabled: {err}"))
            .ok();
        tokio::spawn(forward_settings_status(Arc::clone(&store), sink.clone()));
        warn_if_accessibility_missing();
        tokio::spawn(watch_accessibility(sink.clone()));

        // Resolves once: the menu asked to quit/restart, or SIGTERM/Ctrl-C arrived.
        let exit_requested = async {
            tokio::select! {
                exit = wait_for_exit_request(&mut exit_rx) => exit,
                _ = shutdown_signal() => Exit::Quit,
            }
        };
        tokio::pin!(exit_requested);

        let bridge = tokio::select! {
            started = RunningBridge::start(&store, Some(events_tx)) => started,
            exit = &mut exit_requested => return exit,
        };
        let mut bridge = match bridge {
            Ok(bridge) => bridge,
            Err(err) => {
                error!("Bridge failed to start: {err}");
                sink.emit(BridgeEvent::StartupFailed {
                    message: err.to_string(),
                });
                return (&mut exit_requested).await;
            }
        };

        let exit = loop {
            tokio::select! {
                exit = &mut exit_requested => break exit,
                Some(command) = commands.recv() => match command {
                    Command::SwapModel(path) => bridge.models().swap_model(path),
                    // Pausing waits for a queued Dictation Session; Quit must not.
                    Command::SetPaused(paused) => tokio::select! {
                        _ = bridge.set_paused(paused) => {}
                        exit = &mut exit_requested => break exit,
                    },
                },
            }
        };
        info!("Shutting down Bridge...");
        // A Dictation Session still transcribing must not hold up Quit.
        if tokio::time::timeout(BRIDGE_SHUTDOWN_TIMEOUT, bridge.shutdown())
            .await
            .is_err()
        {
            warn!("Bridge did not stop within {BRIDGE_SHUTDOWN_TIMEOUT:?}; exiting anyway");
        }
        // Let the forwarder drain the last events before the runtime stops.
        tokio::time::sleep(Duration::from_millis(50)).await;
        exit
    });

    // A model load still running on a blocking thread must not hold up Quit.
    runtime.shutdown_timeout(Duration::from_millis(300));
    post_finished(exit);
}

async fn wait_for_exit_request(exit_rx: &mut watch::Receiver<Option<Exit>>) -> Exit {
    loop {
        if let Some(exit) = *exit_rx.borrow_and_update() {
            return exit;
        }
        if exit_rx.changed().await.is_err() {
            // The UI is gone; nothing left to wait for.
            return Exit::Quit;
        }
    }
}

fn post_event(event: BridgeEvent) {
    DispatchQueue::main().exec_async(move || {
        let changed = UI.with(|ui| match ui.borrow_mut().as_mut() {
            Some(ui) => {
                ui.model.apply(&event);
                true
            }
            None => false,
        });
        if changed {
            render();
        }
    });
}

fn post_finished(exit: Exit) {
    DispatchQueue::main().exec_async(move || {
        UI.with(|ui| {
            if let Some(ui) = ui.borrow_mut().as_mut() {
                ui.runtime_done = true;
            }
        });
        finish(exit);
    });
}

/// Called on the main thread once nothing else needs to shut down.
fn finish(exit: Exit) {
    if exit == Exit::Restart {
        relaunch();
    }
    let mtm = MainThreadMarker::new().expect("main thread");
    NSApplication::sharedApplication(mtm).terminate(None);
}

fn on_action(action: MenuAction) {
    match action {
        MenuAction::GrantAccessibility => {
            prompt_for_accessibility();
            open(&[ACCESSIBILITY_SETTINGS_URL]);
        }
        MenuAction::ShowLog => {
            let path = UI.with(|ui| ui.borrow().as_ref().map(|ui| ui.log_path.clone()));
            if let Some(path) = path {
                open(&["-a", "Console", &path.to_string_lossy()]);
            }
        }
        MenuAction::Restart => request_exit(Exit::Restart),
        MenuAction::Quit => request_exit(Exit::Quit),
        MenuAction::Set(setting) => {
            if let Some(store) = ui_store() {
                if let Err(err) = store.update(setting) {
                    warn!("Could not save setting: {err}");
                }
            }
            render();
        }
        MenuAction::SwapModel(path) => send_command(Command::SwapModel(path)),
        MenuAction::ChooseModelFile => {
            if let Some(path) = choose_model_file() {
                send_command(Command::SwapModel(path));
            }
        }
        MenuAction::SetPaused(paused) => send_command(Command::SetPaused(paused)),
        MenuAction::OpenConfig => {
            if let Some(store) = ui_store() {
                // `-t`: the default text editor, since .toml often has no handler.
                open(&["-t", &store.path().to_string_lossy()]);
            }
        }
        MenuAction::CopyAuthToken => {
            // The token the running listener accepts; a changed token on disk
            // only applies after "Starta om Bridge" (see the restart hint).
            if let Some(store) = ui_store() {
                copy_to_pasteboard(&store.current().auth_token);
            }
        }
    }
}

fn ui_store() -> Option<Arc<SettingsStore>> {
    UI.with(|ui| ui.borrow().as_ref().and_then(|ui| ui.store.clone()))
}

fn send_command(command: Command) {
    UI.with(|ui| {
        if let Some(ui) = ui.borrow().as_ref() {
            if ui.commands.send(command).is_err() {
                warn!("Bridge runtime is not running; menu command ignored");
            }
        }
    });
}

fn action_for_tag(tag: isize) -> Option<MenuAction> {
    let index = usize::try_from(tag.checked_sub(1)?).ok()?;
    UI.with(|ui| ui.borrow().as_ref()?.actions.get(index).cloned())
}

/// Write `text` to the general pasteboard as a plain string. Deliberately not
/// the Paster: no Cmd+V and no restore of the previous clipboard.
fn copy_to_pasteboard(text: &str) {
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    // SAFETY: NSPasteboardTypeString is a valid, immutable pasteboard type constant.
    let ok =
        pasteboard.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
    if !ok {
        warn!("Could not copy to the pasteboard");
    }
}

/// Ask for a `.gguf` / `.bin` model file, starting in the active model's folder.
fn choose_model_file() -> Option<PathBuf> {
    let mtm = MainThreadMarker::new().expect("main thread");
    let start_dir = UI.with(|ui| {
        let active = ui.borrow().as_ref()?.active_model_path()?;
        active.parent().map(Path::to_path_buf)
    });

    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseDirectories(false);
    panel.setAllowsMultipleSelection(false);
    let types =
        NSArray::from_retained_slice(&[NSString::from_str("gguf"), NSString::from_str("bin")]);
    #[allow(deprecated)] // allowedContentTypes needs UTTypes for unregistered extensions.
    panel.setAllowedFileTypes(Some(&types));
    if let Some(dir) = start_dir {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&dir.to_string_lossy()));
        panel.setDirectoryURL(Some(&url));
    }
    // An accessory app must come to the front for the panel to get focus.
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    let url = panel.URLs().firstObject()?;
    url.path().map(|p| PathBuf::from(p.to_string()))
}

fn request_exit(exit: Exit) {
    let runtime_done = UI.with(|ui| match ui.borrow().as_ref() {
        Some(ui) => {
            ui.exit_tx.send_replace(Some(exit));
            ui.runtime_done
        }
        None => true,
    });
    if runtime_done {
        finish(exit);
    }
}

/// Rebuild the status item icon and menu from the model and the settings
/// store (only when something changed).
fn render() {
    UI.with(|ui| {
        let mut guard = ui.borrow_mut();
        let Some(ui) = guard.as_mut() else { return };
        let icon = ui.model.icon();
        let config = ui.store.as_ref().map(|store| store.current());
        let models = ui
            .active_model_path()
            .map(|active| {
                models_next_to(&active).unwrap_or_else(|err| {
                    warn!("Could not list models next to {}: {err}", active.display());
                    Vec::new()
                })
            })
            .unwrap_or_default();
        let entries = ui.model.menu(config.as_deref().map(|config| MenuSettings {
            config,
            models: &models,
        }));
        if ui.rendered.as_ref() == Some(&(icon, entries.clone())) {
            return;
        }
        let mtm = MainThreadMarker::new().expect("main thread");

        if let Some(button) = ui.status_item.button(mtm) {
            let (symbol, tooltip) = icon_symbol(icon);
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(symbol),
                Some(&NSString::from_str(tooltip)),
            );
            if let Some(image) = &image {
                image.setTemplate(true);
            }
            button.setImage(image.as_deref());
            button.setToolTip(Some(&NSString::from_str(tooltip)));
        }

        ui.actions.clear();
        fill_menu(mtm, &ui.menu, &entries, &ui.target, &mut ui.actions);
        ui.rendered = Some((icon, entries));
    });
}

fn fill_menu(
    mtm: MainThreadMarker,
    menu: &NSMenu,
    entries: &[MenuEntry],
    target: &MenuTarget,
    actions: &mut Vec<MenuAction>,
) {
    menu.removeAllItems();
    for entry in entries {
        let item = match entry {
            MenuEntry::Separator => NSMenuItem::separatorItem(mtm),
            MenuEntry::Submenu { title, entries } => {
                let item = menu_item(mtm, title, None);
                let submenu = NSMenu::new(mtm);
                submenu.setAutoenablesItems(false);
                fill_menu(mtm, &submenu, entries, target, actions);
                item.setSubmenu(Some(&submenu));
                item.setEnabled(true);
                item
            }
            MenuEntry::Item(entry) => {
                let item = match &entry.action {
                    None => {
                        let item = menu_item(mtm, &entry.title, None);
                        item.setEnabled(false);
                        item
                    }
                    Some(action) => {
                        let item = menu_item(mtm, &entry.title, Some(sel!(menuAction:)));
                        // SAFETY: MenuTarget implements `menuAction:`, and the item
                        // holds its target weakly: `Ui.target` keeps it alive for
                        // the lifetime of the app.
                        unsafe { item.setTarget(Some(target)) };
                        actions.push(action.clone());
                        item.setTag(actions.len() as isize);
                        item.setEnabled(true);
                        item
                    }
                };
                if entry.checked {
                    item.setState(NSControlStateValueOn);
                }
                item
            }
        };
        menu.addItem(&item);
    }
}

fn menu_item(
    mtm: MainThreadMarker,
    title: &str,
    action: Option<objc2::runtime::Sel>,
) -> Retained<NSMenuItem> {
    // SAFETY: a plain title/selector/empty key equivalent; the selector, when
    // given, is implemented by the target set by the caller.
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            action,
            &NSString::from_str(""),
        )
    }
}

fn icon_symbol(icon: StatusIcon) -> (&'static str, &'static str) {
    match icon {
        StatusIcon::Ready => ("waveform", "PTT Bridge: redo"),
        StatusIcon::Session => ("waveform.badge.mic", "PTT Bridge: diktering pågår"),
        StatusIcon::LoadingModel => ("hourglass", "PTT Bridge: laddar modell"),
        StatusIcon::Paused => ("pause.circle", "PTT Bridge: diktering pausad"),
        StatusIcon::NeedsAttention => ("exclamationmark.triangle", "PTT Bridge: åtgärd krävs"),
    }
}

fn open(args: &[&str]) {
    if let Err(err) = std::process::Command::new("/usr/bin/open")
        .args(args)
        .spawn()
    {
        warn!("failed to run open {args:?}: {err}");
    }
}

/// Start a fresh instance: the enclosing `.app` via LaunchServices, or the
/// bare executable (e.g. `cargo run`) with the same arguments.
fn relaunch() {
    let Ok(exe) = std::env::current_exe() else {
        warn!("cannot relaunch: current executable unknown");
        return;
    };
    let bundle = exe
        .ancestors()
        .find(|p| p.extension().is_some_and(|ext| ext == "app"))
        .map(|p| p.to_path_buf());
    let result = match bundle {
        Some(app) => std::process::Command::new("/usr/bin/open")
            .arg("-n")
            .arg(app)
            .spawn(),
        None => std::process::Command::new(&exe)
            .args(std::env::args_os().skip(1))
            .spawn(),
    };
    if let Err(err) = result {
        error!("failed to relaunch Bridge: {err}");
    }
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrustedWithOptions(options: core_foundation::dictionary::CFDictionaryRef)
        -> bool;
}

/// Show macOS's "grant Accessibility" prompt for this executable.
fn prompt_for_accessibility() {
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;

    let options = CFDictionary::from_CFType_pairs(&[(
        CFString::from_static_string("AXTrustedCheckOptionPrompt").as_CFType(),
        CFBoolean::true_value().as_CFType(),
    )]);
    // SAFETY: `options` is a valid CFDictionary for the duration of the call.
    let trusted = unsafe { AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) };
    info!("Accessibility prompt shown (currently trusted: {trusted})");
}
