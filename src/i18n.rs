use std::fmt::Display;

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Language {
    #[default]
    English,
    French,
    Spanish,
    German,
}

impl Language {
    pub(crate) fn configured(value: Option<&str>) -> Result<Option<Self>, &str> {
        match value {
            None | Some("system") => Ok(None),
            Some(code) => Self::from_code(code).map(Some).ok_or(code),
        }
    }

    pub(crate) fn system() -> Self {
        Self::from_locales(sys_locale::get_locales())
    }

    fn from_locales(locales: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        locales
            .into_iter()
            .find_map(|locale| {
                let primary = locale.as_ref().split(['-', '_', '.', '@']).next()?;
                Self::from_code(&primary.to_ascii_lowercase())
            })
            .unwrap_or_default()
    }

    fn from_code(code: &str) -> Option<Self> {
        match code {
            "en" => Some(Self::English),
            "fr" => Some(Self::French),
            "es" => Some(Self::Spanish),
            "de" => Some(Self::German),
            _ => None,
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::French => "fr",
            Self::Spanish => "es",
            Self::German => "de",
        }
    }

    fn catalog(self) -> &'static str {
        match self {
            Self::English => include_str!("i18n/en.ftl"),
            Self::French => include_str!("i18n/fr.ftl"),
            Self::Spanish => include_str!("i18n/es.ftl"),
            Self::German => include_str!("i18n/de.ftl"),
        }
    }

    pub(crate) fn prompt(self) -> &'static str {
        match self {
            Self::English => include_str!("prompts/strict.en.md"),
            Self::French => include_str!("prompts/strict.fr.md"),
            Self::Spanish => include_str!("prompts/strict.es.md"),
            Self::German => include_str!("prompts/strict.de.md"),
        }
    }
}

pub(crate) struct Localizer {
    bundle: FluentBundle<FluentResource>,
}

impl Localizer {
    pub(crate) fn new(language: Language) -> Self {
        let locale = language
            .code()
            .parse()
            .expect("valid built-in language identifier");
        let mut bundle = FluentBundle::new(vec![locale]);
        let resource = FluentResource::try_new(language.catalog().to_owned())
            .expect("valid embedded Fluent catalog");
        bundle
            .add_resource(resource)
            .expect("unique embedded Fluent messages");
        Self { bundle }
    }

    pub(crate) fn text(&self, id: &str) -> String {
        self.message(id, None)
    }

    pub(crate) fn with_arg(&self, id: &str, name: &str, value: impl Display) -> String {
        let mut args = FluentArgs::new();
        args.set(name, value.to_string());
        self.message(id, Some(&args))
    }

    fn message(&self, id: &str, args: Option<&FluentArgs<'_>>) -> String {
        self.format(id, args).unwrap_or_else(|| {
            log::error!("localization_failed message_id={id}");
            id.to_owned()
        })
    }

    fn format(&self, id: &str, args: Option<&FluentArgs<'_>>) -> Option<String> {
        let pattern = self.bundle.get_message(id)?.value()?;
        let mut errors = Vec::new();
        let text = self.bundle.format_pattern(pattern, args, &mut errors);
        (errors.is_empty() && !text.is_empty()).then(|| text.into_owned())
    }
}

#[cfg(test)]
#[path = "../tests/unit/i18n.rs"]
mod tests;
