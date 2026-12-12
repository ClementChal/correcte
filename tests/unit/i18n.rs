use fluent_bundle::FluentArgs;

use super::{Language, Localizer};

#[test]
fn explicit_preference_overrides_the_system_language() {
    assert_eq!(
        Language::configured(Some("es")),
        Ok(Some(Language::Spanish))
    );
    assert_eq!(Language::configured(Some("system")), Ok(None));
    assert_eq!(Language::configured(None), Ok(None));
    assert_eq!(Language::configured(Some("it")), Err("it"));
}

#[test]
fn uses_first_supported_system_language_and_matches_regional_variants() {
    assert_eq!(
        Language::from_locales(["it-IT", "de-CH", "fr-CA"]),
        Language::German
    );
    assert_eq!(Language::from_locales(["fr-CA", "de-CH"]), Language::French);
    assert_eq!(Language::from_locales(["es-419"]), Language::Spanish);
}

#[test]
fn falls_back_to_english_without_a_supported_system_language() {
    assert_eq!(
        Language::from_locales(["it-IT", "C", "POSIX"]),
        Language::English
    );
    assert_eq!(Language::from_locales([] as [&str; 0]), Language::English);
}

#[test]
fn all_catalogs_format_the_same_messages() {
    fn ids(source: &str) -> Vec<&str> {
        let mut ids: Vec<_> = source
            .lines()
            .filter(|line| line.starts_with(|character: char| character.is_ascii_lowercase()))
            .map(|line| line.split_once(" =").expect("Fluent message declaration").0)
            .collect();
        ids.sort_unstable();
        ids
    }

    let expected = ids(Language::English.catalog());
    let mut args = FluentArgs::new();
    args.set("shortcut", "Ctrl+Enter");
    args.set("setting", "shortcuts.correct");
    args.set("detail", "example error");
    args.set("count", 2usize);

    for (language, retry_label) in [
        (Language::English, "Retry"),
        (Language::French, "Réessayer"),
        (Language::Spanish, "Reintentar"),
        (Language::German, "Erneut versuchen"),
    ] {
        let localizer = Localizer::new(language);
        assert_eq!(ids(language.catalog()), expected, "{language:?}");
        assert_eq!(localizer.text("model-setup-retry"), retry_label);
        assert!(
            localizer
                .with_arg("correct-button", "shortcut", "Ctrl+Enter")
                .contains("Ctrl+Enter")
        );
        for id in &expected {
            assert!(
                localizer.format(id, Some(&args)).is_some(),
                "{language:?}: {id}"
            );
        }
    }
}

#[test]
fn word_count_selects_each_languages_plural_forms() {
    for (language, expected) in [
        (Language::English, ["0 words", "1 word", "2 words"]),
        (Language::French, ["0 mot", "1 mot", "2 mots"]),
        (Language::Spanish, ["0 palabras", "1 palabra", "2 palabras"]),
        (Language::German, ["0 Wörter", "1 Wort", "2 Wörter"]),
    ] {
        let localizer = Localizer::new(language);
        for (count, label) in expected.into_iter().enumerate() {
            assert_eq!(
                localizer
                    .word_count(count)
                    .replace(['\u{2068}', '\u{2069}'], ""),
                label,
                "{language:?}"
            );
        }
    }
}
