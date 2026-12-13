use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PasteError {
    #[error("paste failed: {0}")]
    Failed(String),
}

pub trait Paster: Send + Sync {
    fn paste(&self, text: &str) -> Result<(), PasteError>;
}

pub struct NoopPaster;

impl Paster for NoopPaster {
    fn paste(&self, _text: &str) -> Result<(), PasteError> {
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedPasteboardItem {
    pub representations: Vec<(String, Vec<u8>)>,
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{PasteError, Paster, SavedPasteboardItem};
    use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{
        NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting,
    };
    use objc2_foundation::{NSArray, NSData, NSString};
    use std::time::Duration;

    const KEYCODE_ANSI_V: u16 = 0x09;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }

    pub fn is_accessibility_trusted() -> bool {
        unsafe { AXIsProcessTrusted() }
    }

    pub struct MacOsPaster {
        restore_delay: Duration,
    }

    impl MacOsPaster {
        pub fn new(restore_delay: Duration) -> Self {
            Self { restore_delay }
        }
    }

    impl Paster for MacOsPaster {
        fn paste(&self, text: &str) -> Result<(), PasteError> {
            autoreleasepool(|_| {
                let pb = NSPasteboard::generalPasteboard();
                paste_with_action(&pb, text, self.restore_delay, post_cmd_v)
            })
        }
    }

    pub fn paste_cycle_on_named_pasteboard(
        name: &str,
        initial: &[SavedPasteboardItem],
        transcript: &str,
        restore_delay: Duration,
    ) -> Result<(String, Vec<SavedPasteboardItem>), PasteError> {
        autoreleasepool(|_| {
            let ns_name = NSString::from_str(name);
            let pb = NSPasteboard::pasteboardWithName(&ns_name);
            restore_pasteboard(&pb, initial);

            let mut observed = String::new();
            paste_with_action(&pb, transcript, restore_delay, || {
                let txt = pb
                    .stringForType(unsafe { NSPasteboardTypeString })
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                observed = txt;
                Ok(())
            })?;

            let restored = snapshot_pasteboard(&pb);
            pb.clearContents();
            Ok((observed, restored))
        })
    }

    fn paste_with_action<F>(
        pb: &NSPasteboard,
        text: &str,
        restore_delay: Duration,
        action: F,
    ) -> Result<(), PasteError>
    where
        F: FnOnce() -> Result<(), PasteError>,
    {
        let snapshot = snapshot_pasteboard(pb);

        pb.clearContents();
        let ns_text = NSString::from_str(text);
        let written = pb.setString_forType(&ns_text, unsafe { NSPasteboardTypeString });
        if !written {
            restore_pasteboard(pb, &snapshot);
            return Err(PasteError::Failed(
                "NSPasteboard::setString_forType returned false".into(),
            ));
        }
        let written_change_count = pb.changeCount();

        let action_result = action();
        if action_result.is_ok() && !restore_delay.is_zero() {
            std::thread::sleep(restore_delay);
        }

        // Only restore if the user didn't copy something else during the restore delay.
        if pb.changeCount() == written_change_count {
            restore_pasteboard(pb, &snapshot);
        }

        action_result
    }

    fn snapshot_pasteboard(pb: &NSPasteboard) -> Vec<SavedPasteboardItem> {
        let Some(items) = pb.pasteboardItems() else {
            return Vec::new();
        };
        let mut saved = Vec::with_capacity(items.len());
        for item in items {
            let types = item.types();
            let mut representations = Vec::with_capacity(types.len());
            for uti in types {
                if let Some(data) = item.dataForType(&uti) {
                    representations.push((uti.to_string(), data.to_vec()));
                }
            }
            if !representations.is_empty() {
                saved.push(SavedPasteboardItem { representations });
            }
        }
        saved
    }

    fn restore_pasteboard(pb: &NSPasteboard, snapshot: &[SavedPasteboardItem]) {
        pb.clearContents();
        if snapshot.is_empty() {
            return;
        }
        let mut objects: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> =
            Vec::with_capacity(snapshot.len());
        for saved_item in snapshot {
            let pb_item = NSPasteboardItem::new();
            for (uti, bytes) in &saved_item.representations {
                let ns_data = NSData::with_bytes(bytes);
                let ns_uti = NSString::from_str(uti);
                pb_item.setData_forType(&ns_data, &ns_uti);
            }
            objects.push(ProtocolObject::from_retained(pb_item));
        }
        let array = NSArray::from_retained_slice(&objects);
        pb.writeObjects(&array);
    }

    fn post_cmd_v() -> Result<(), PasteError> {
        let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState)
            .map_err(|_| PasteError::Failed("failed to create CGEventSource".into()))?;

        let key_down = CGEvent::new_keyboard_event(source.clone(), KEYCODE_ANSI_V, true)
            .map_err(|_| PasteError::Failed("failed to create Cmd+V key-down CGEvent".into()))?;
        key_down.set_flags(CGEventFlags::CGEventFlagCommand);
        key_down.post(CGEventTapLocation::HID);

        let key_up = CGEvent::new_keyboard_event(source, KEYCODE_ANSI_V, false)
            .map_err(|_| PasteError::Failed("failed to create Cmd+V key-up CGEvent".into()))?;
        key_up.set_flags(CGEventFlags::CGEventFlagCommand);
        key_up.post(CGEventTapLocation::HID);

        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub use macos::{is_accessibility_trusted, paste_cycle_on_named_pasteboard, MacOsPaster};

#[cfg(not(target_os = "macos"))]
pub fn is_accessibility_trusted() -> bool {
    true
}

#[cfg(not(target_os = "macos"))]
pub fn default_paster(_restore_delay: Duration) -> std::sync::Arc<dyn Paster> {
    std::sync::Arc::new(NoopPaster)
}

#[cfg(target_os = "macos")]
pub fn default_paster(restore_delay: Duration) -> std::sync::Arc<dyn Paster> {
    std::sync::Arc::new(MacOsPaster::new(restore_delay))
}
