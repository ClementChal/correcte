use super::ShortcutBindings;
use crate::config::Config;

#[test]
fn shortcut_overrides_keep_the_other_defaults() {
    let defaults = toml::from_str::<Config>("").expect("empty config is valid");
    let customized = toml::from_str::<Config>("[shortcuts]\ncopy_all = 'Control+Shift+Y'")
        .expect("custom shortcuts are valid TOML");
    let defaults =
        ShortcutBindings::from_config(&defaults.shortcuts).expect("valid default bindings");
    let customized =
        ShortcutBindings::from_config(&customized.shortcuts).expect("valid custom bindings");

    assert_eq!(customized.correct, defaults.correct);
    assert_eq!(customized.close, defaults.close);
    assert_eq!(customized.copy_all, "Control+Shift+Y");
}

#[test]
fn rejects_conflicting_shortcuts_and_preserves_builtin_editing_keys() {
    for settings in [
        "copy_all = 'Control+W'",
        "copy_all = 'Control+C'",
        "correct = 'Control+Z'",
        "correct = 'Control+Shift+Z'",
        "correct = 'Return'",
        "close = 'W'",
        "close = 'Control+Unknown'",
    ] {
        let config = toml::from_str::<Config>(&format!("[shortcuts]\n{settings}"))
            .expect("shortcut config is valid TOML");
        assert!(
            ShortcutBindings::from_config(&config.shortcuts).is_err(),
            "{settings}"
        );
    }
}

#[test]
fn detects_conflicts_with_different_modifier_order_and_letter_case() {
    let config = toml::from_str::<Config>(
        "[shortcuts]\ncorrect = 'Shift+Control+c'\ncopy_all = 'Control+Shift+C'",
    )
    .expect("valid TOML");
    assert_eq!(
        ShortcutBindings::from_config(&config.shortcuts).unwrap_err(),
        "[shortcuts]"
    );
}
