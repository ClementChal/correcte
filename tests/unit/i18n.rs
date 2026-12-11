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

    for (language, download_label) in [
        (Language::English, "Download model"),
        (Language::French, "Télécharger le modèle"),
        (Language::Spanish, "Descargar el modelo"),
        (Language::German, "Modell herunterladen"),
    ] {
        let localizer = Localizer::new(language);
        assert_eq!(ids(language.catalog()), expected, "{language:?}");
        assert_eq!(localizer.text("download-model"), download_label);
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
