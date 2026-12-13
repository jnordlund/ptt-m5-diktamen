#![cfg(target_os = "macos")]

use ptt_bridge::paster::{
    is_accessibility_trusted, paste_cycle_on_named_pasteboard, SavedPasteboardItem,
};
use std::time::Duration;

#[test]
fn preserves_multi_type_pasteboard_items_including_binary_data_across_paste_cycle() {
    let unique_name = format!("se.jnordlund.ptt-bridge.test.{}", std::process::id());
    let original = vec![SavedPasteboardItem {
        representations: vec![
            (
                "public.utf8-plain-text".to_string(),
                "Original urklipp åäö".as_bytes().to_vec(),
            ),
            (
                "public.png".to_string(),
                vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0xDE, 0xAD],
            ),
        ],
    }];

    let (observed_during_paste, restored) = paste_cycle_on_named_pasteboard(
        &unique_name,
        &original,
        "Transkriberad svenska.",
        Duration::from_millis(10),
    )
    .expect("pasteboard cycle should succeed");

    assert_eq!(observed_during_paste, "Transkriberad svenska.");
    assert_eq!(restored, original);
}

#[test]
fn accessibility_trust_check_is_callable_without_crashing() {
    let _trusted: bool = is_accessibility_trusted();
}
