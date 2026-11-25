// Child of production windows_key_hook; all OS operations are injected.
// No RegisterHotKey, AppBar or live Webview is created by this suite. It pins the custom (user-set) slots on the
// message thread's state: status entries, capture diversion under `custom:<id>`, dispatch routing and the
// rollback snapshot.
#[cfg(windows)]
mod custom_hotkey_registry_acceptance {
    use super::*;
    use crate::settings::CanonicalHotkeyBinding;
    use crate::shell_action::ShellActionKind;

    fn caller() -> crate::snipping::coordinator::Caller {
        crate::snipping::coordinator::Caller {
            label: "settings-panel".into(),
            window_id: 31,
        }
    }

    fn hotkey(id: &str, chord: &str) -> CustomHotkey {
        CustomHotkey {
            id: id.into(),
            binding: CanonicalHotkeyBinding(chord.into()),
            action: ShellActionKind::SetMute,
            target: Some("toggle".into()),
        }
    }

    fn packed(chord: &str) -> u32 {
        let binding = registry_binding(chord, ConfiguredHotkeyAction::Search).unwrap();
        (binding.key << 16)
            | match binding.modifier {
                HotkeyModifier::Ctrl => MOD_CONTROL.0,
                HotkeyModifier::Alt => MOD_ALT.0,
            }
    }

    /// Two configured custom shortcuts; only the first is registered (the OS refused the second at startup).
    fn state_with_customs() -> NativeState {
        let mut registry =
            StandardHotkeyRegistry::from_settings(&StandardHotkeySettings::default()).unwrap();
        registry.custom = vec![hotkey("mute-key", "Alt+M"), hotkey("blocked-key", "Alt+N")];
        let mut native = NativeState::new(registry.clone(), registry.bindings);
        native.custom_active = vec![Slot {
            native_id: native_id(0),
            binding: "Alt+M".into(),
        }];
        native
            .custom_reasons
            .insert(native_id(1), "already in use by another application".into());
        native
    }

    #[test]
    fn status_lists_custom_entries_after_the_eight_with_their_own_reason() {
        let native = state_with_customs();
        let status = native.status();
        let bindings = status["bindings"].as_array().unwrap();
        assert_eq!(bindings.len(), 10);
        assert_eq!(bindings[7]["action"], "quickCommands");
        assert_eq!(bindings[8]["action"], "custom:mute-key");
        assert_eq!(bindings[8]["id"], 101);
        assert_eq!(bindings[8]["binding"], "Alt+M");
        assert_eq!(bindings[8]["active"], true);
        assert_eq!(bindings[8]["state"], "active");
        assert!(bindings[8]["reason"].is_null());
        assert_eq!(bindings[9]["action"], "custom:blocked-key");
        assert_eq!(bindings[9]["id"], 102);
        assert_eq!(bindings[9]["active"], false);
        assert_eq!(bindings[9]["state"], "inactive");
        assert_eq!(bindings[9]["reason"], "already in use by another application");
    }

    #[test]
    fn a_custom_press_dispatches_by_position_and_a_standard_press_is_unchanged() {
        let mut native = state_with_customs();
        let now = std::time::Instant::now();
        assert!(matches!(
            native.route_hotkey_observed(101, 1, packed("Alt+M"), now, true),
            HotkeyRoute::DispatchCustom(0)
        ));
        // A chord that does not match the registered slot is discarded, never dispatched.
        assert!(matches!(
            native.route_hotkey_observed(101, 2, packed("Alt+X"), now, true),
            HotkeyRoute::Discard
        ));
        // The inactive slot and ids outside both ranges never dispatch.
        for id in [102, 9, 100, 117] {
            assert!(matches!(
                native.route_hotkey_observed(id, 3, packed("Alt+N"), now, true),
                HotkeyRoute::Discard
            ));
        }
        let search = native.registry.bindings[0].expect("Search slot");
        assert!(matches!(
            native.route_hotkey_observed(1, 4, (search.key << 16) | MOD_CONTROL.0, now, true),
            HotkeyRoute::Dispatch(1)
        ));
    }

    #[test]
    fn a_capture_lease_diverts_custom_chords_under_their_stable_id_and_runs_nothing() {
        let mut native = state_with_customs();
        let now = std::time::Instant::now();
        let ack = native
            .capture_transition(caller(), "begin", 5, None, now, true)
            .unwrap();
        let registered = ack["registeredBindings"].as_array().unwrap();
        assert!(registered.contains(&serde_json::json!("Alt+M")));
        assert!(!registered.contains(&serde_json::json!("Alt+N")));
        let payload = match native.route_hotkey_observed(101, 2, packed("Alt+M"), now, true) {
            HotkeyRoute::Capture(payload) => payload,
            other => panic!("a custom shortcut escaped the capture lease: {other:?}"),
        };
        assert_eq!(payload["action"], "custom:mute-key");
        assert_eq!(payload["binding"], "Alt+M");
        assert_eq!(payload["leaseId"], ack["leaseId"]);
        assert_eq!(native.status()["bindings"][8]["state"], "capturePaused");
    }

    #[test]
    fn the_rollback_snapshot_carries_the_verified_custom_slots_and_their_configuration() {
        let native = state_with_customs();
        let mut snapshot = native.registry.clone();
        snapshot.bindings = native.current;
        snapshot.custom_active = native.custom_active.clone();
        assert_eq!(snapshot.custom.len(), 2);
        assert_eq!(snapshot.custom_active.len(), 1);
        let lost = vec![SlotFailure {
            native_id: native_id(0),
            binding: "Alt+M".into(),
            reason: "gone".into(),
        }];
        assert!(surviving(&snapshot.custom_active, &lost).is_empty());
        assert_eq!(surviving(&snapshot.custom_active, &[]).len(), 1);
        assert_eq!(
            custom_slots(&snapshot.custom)
                .iter()
                .map(|slot| slot.native_id)
                .collect::<Vec<_>>(),
            vec![101, 102]
        );
    }
}
