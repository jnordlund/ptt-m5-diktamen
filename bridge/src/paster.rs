use thiserror::Error;

#[derive(Debug, Error)]
pub enum PasteError {
    #[error("paste failed: {0}")]
    Failed(String),
}

pub trait Paster: Send + Sync {
    fn paste(&self, text: &str) -> Result<(), PasteError>;
    fn send_enter(&self) -> Result<(), PasteError>;
}

pub struct NoopPaster;

impl Paster for NoopPaster {
    fn paste(&self, _text: &str) -> Result<(), PasteError> {
        Ok(())
    }

    fn send_enter(&self) -> Result<(), PasteError> {
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{PasteError, Paster};
    use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{
        NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting,
    };
    use objc2_foundation::{NSArray, NSData, NSString};
    use std::sync::Arc;
    use std::time::Duration;

    const KEYCODE_ANSI_V: u16 = 0x09;
    const KEYCODE_RETURN: u16 = 0x24;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct PasteboardRepresentation {
        uti: String,
        data: Vec<u8>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct SavedPasteboardItem {
        representations: Vec<PasteboardRepresentation>,
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }

    pub fn is_accessibility_trusted() -> bool {
        unsafe { AXIsProcessTrusted() }
    }

    pub fn default_paster(restore_delay: Duration) -> Arc<dyn Paster> {
        Arc::new(MacOsPaster::new(restore_delay))
    }

    pub struct MacOsPaster {
        restore_delay: Duration,
    }

    impl MacOsPaster {
        pub fn new(restore_delay: Duration) -> Self {
            Self { restore_delay }
        }
    }

    fn ensure_accessibility_trusted() -> Result<(), PasteError> {
        if !is_accessibility_trusted() {
            return Err(PasteError::Failed(
                "macOS Accessibility permission not granted for ptt-bridge".into(),
            ));
        }
        Ok(())
    }

    impl Paster for MacOsPaster {
        fn paste(&self, text: &str) -> Result<(), PasteError> {
            ensure_accessibility_trusted()?;
            autoreleasepool(|_| {
                let pb = NSPasteboard::generalPasteboard();
                paste_with_action(&pb, text, self.restore_delay, post_cmd_v)
            })
        }

        fn send_enter(&self) -> Result<(), PasteError> {
            ensure_accessibility_trusted()?;
            post_return()
        }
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
                    representations.push(PasteboardRepresentation {
                        uti: uti.to_string(),
                        data: data.to_vec(),
                    });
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
            for rep in &saved_item.representations {
                let ns_data = NSData::with_bytes(&rep.data);
                let ns_uti = NSString::from_str(&rep.uti);
                pb_item.setData_forType(&ns_data, &ns_uti);
            }
            objects.push(ProtocolObject::from_retained(pb_item));
        }
        let array = NSArray::from_retained_slice(&objects);
        pb.writeObjects(&array);
    }

    fn post_key(keycode: u16, flags: CGEventFlags, label: &str) -> Result<(), PasteError> {
        let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState)
            .map_err(|_| PasteError::Failed("failed to create CGEventSource".into()))?;

        let key_down =
            CGEvent::new_keyboard_event(source.clone(), keycode, true).map_err(|_| {
                PasteError::Failed(format!("failed to create {label} key-down CGEvent"))
            })?;
        key_down.set_flags(flags);
        key_down.post(CGEventTapLocation::HID);

        let key_up = CGEvent::new_keyboard_event(source, keycode, false)
            .map_err(|_| PasteError::Failed(format!("failed to create {label} key-up CGEvent")))?;
        key_up.set_flags(flags);
        key_up.post(CGEventTapLocation::HID);

        Ok(())
    }

    fn post_cmd_v() -> Result<(), PasteError> {
        post_key(KEYCODE_ANSI_V, CGEventFlags::CGEventFlagCommand, "Cmd+V")
    }

    fn post_return() -> Result<(), PasteError> {
        post_key(KEYCODE_RETURN, CGEventFlags::CGEventFlagNull, "Return")
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn preserves_multiple_multi_type_items_including_binary_data_across_paste_cycle() {
            let unique_name = format!("se.jnordlund.ptt-bridge.test.{}", std::process::id());
            let original = vec![
                SavedPasteboardItem {
                    representations: vec![
                        PasteboardRepresentation {
                            uti: "public.utf8-plain-text".into(),
                            data: "Original urklipp åäö".as_bytes().to_vec(),
                        },
                        PasteboardRepresentation {
                            uti: "public.png".into(),
                            data: vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0xDE, 0xAD],
                        },
                    ],
                },
                SavedPasteboardItem {
                    representations: vec![PasteboardRepresentation {
                        uti: "public.utf8-plain-text".into(),
                        data: "Andra objektet".as_bytes().to_vec(),
                    }],
                },
            ];

            autoreleasepool(|_| {
                let ns_name = NSString::from_str(&unique_name);
                let pb = NSPasteboard::pasteboardWithName(&ns_name);
                restore_pasteboard(&pb, &original);

                let mut observed = String::new();
                paste_with_action(
                    &pb,
                    "Transkriberad svenska.",
                    Duration::from_millis(10),
                    || {
                        observed = pb
                            .stringForType(unsafe { NSPasteboardTypeString })
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        Ok(())
                    },
                )
                .expect("paste cycle should succeed");

                let restored = snapshot_pasteboard(&pb);
                pb.clearContents();

                assert_eq!(observed, "Transkriberad svenska.");
                assert_eq!(restored, original);
            });
        }

        #[test]
        fn accessibility_trust_check_is_callable_without_crashing() {
            let _trusted: bool = is_accessibility_trusted();
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::{NoopPaster, Paster};
    use std::sync::Arc;
    use std::time::Duration;

    pub fn is_accessibility_trusted() -> bool {
        true
    }

    pub fn default_paster(_restore_delay: Duration) -> Arc<dyn Paster> {
        Arc::new(NoopPaster)
    }
}

pub use platform::*;
