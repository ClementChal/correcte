use slint::Keys;

const DEFAULT_CORRECT_SHORTCUT: &str = "Control+Return";
const DEFAULT_COPY_ALL_SHORTCUT: &str = "Control+Shift+C";
const DEFAULT_CLOSE_SHORTCUT: &str = "Control+W";

#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShortcutConfig {
    correct: Option<String>,
    copy_all: Option<String>,
    close: Option<String>,
}

#[derive(Debug)]
pub(crate) struct ShortcutBindings {
    pub(crate) correct: Keys,
    pub(crate) copy_all: Keys,
    pub(crate) close: Keys,
}

impl Default for ShortcutBindings {
    fn default() -> Self {
        ShortcutConfig::default()
            .bindings()
            .expect("built-in keyboard shortcuts must be valid and distinct")
    }
}

impl ShortcutConfig {
    pub(crate) fn bindings(&self) -> Result<ShortcutBindings, &'static str> {
        let correct = parse_shortcut(self.correct.as_deref().unwrap_or(DEFAULT_CORRECT_SHORTCUT))
            .ok_or("shortcuts.correct")?;
        let copy_all = parse_shortcut(
            self.copy_all
                .as_deref()
                .unwrap_or(DEFAULT_COPY_ALL_SHORTCUT),
        )
        .ok_or("shortcuts.copy_all")?;
        let close = parse_shortcut(self.close.as_deref().unwrap_or(DEFAULT_CLOSE_SHORTCUT))
            .ok_or("shortcuts.close")?;
        if correct == copy_all || correct == close || copy_all == close {
            return Err("[shortcuts]");
        }
        Ok(ShortcutBindings {
            correct,
            copy_all,
            close,
        })
    }
}

fn parse_shortcut(value: &str) -> Option<Keys> {
    let parts: Vec<_> = value.split('+').map(str::trim).collect();
    let (&key, modifiers) = parts.split_last()?;
    let control = modifiers.contains(&"Control");
    let shift = modifiers.contains(&"Shift");
    if modifiers.len() != usize::from(control) + usize::from(shift) {
        return None;
    }

    let is_function_key = key
        .strip_prefix('F')
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|number| (1..=12).contains(&number));
    let is_letter = matches!(key.as_bytes(), [letter] if letter.is_ascii_alphabetic());
    if !is_function_key && !(control && (is_letter || key == "Return")) {
        return None;
    }

    // TextEdit consumes these chords before the enclosing FocusScope sees them.
    let editor_shortcut = match (control, shift) {
        (true, false) => matches!(
            key.to_ascii_uppercase().as_str(),
            "A" | "C" | "V" | "X" | "Y" | "Z"
        ),
        (true, true) => key.eq_ignore_ascii_case("Z"),
        _ => false,
    };
    if editor_shortcut {
        return None;
    }
    Keys::from_parts(parts).ok()
}
