use serde::Serialize;
use similar::TextDiff;

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct CorrectionSegment {
    before: String,
    after: String,
}

impl CorrectionSegment {
    fn changed(&self) -> bool {
        self.before != self.after
    }
}

pub(super) fn diff_correction(before: &str, after: &str) -> Vec<CorrectionSegment> {
    let diff = TextDiff::from_unicode_words(before, after);
    let old = diff.old_lookup();
    let new = diff.new_lookup();
    let mut segments: Vec<CorrectionSegment> = Vec::new();
    for op in diff.ops() {
        let segment = CorrectionSegment {
            before: op.old_range().map(|index| &old[index]).collect(),
            after: op.new_range().map(|index| &new[index]).collect(),
        };
        if let [.., previous, bridge] = segments.as_mut_slice()
            && segment.changed()
            && previous.changed()
            && !bridge.changed()
            && bridge
                .before
                .chars()
                .all(|c| matches!(c, ' ' | '\t' | '\u{a0}' | '\u{202f}'))
        {
            previous.before.push_str(&bridge.before);
            previous.before.push_str(&segment.before);
            previous.after.push_str(&bridge.after);
            previous.after.push_str(&segment.after);
            segments.pop();
        } else {
            segments.push(segment);
        }
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_reconstruct_both_versions() {
        for (before, after) in [
            ("Été\u{a0}☀️\r\n\r\nFin.", "Étés\u{a0}☀️\r\n\r\nFin !"),
            ("", "Ajout"),
            ("Retrait", ""),
        ] {
            let segments = diff_correction(before, after);
            assert_eq!(
                segments
                    .iter()
                    .map(|part| part.before.as_str())
                    .collect::<String>(),
                before
            );
            assert_eq!(
                segments
                    .iter()
                    .map(|part| part.after.as_str())
                    .collect::<String>(),
                after
            );
            assert!(segments.iter().any(CorrectionSegment::changed));
        }
    }

    #[test]
    fn groups_words_without_crossing_unchanged_newlines() {
        let segments = diff_correction("procéder à\nancien", "effectué\nnouveau");
        let changes: Vec<_> = segments
            .iter()
            .filter(|part| part.changed())
            .map(|part| (part.before.as_str(), part.after.as_str()))
            .collect();
        assert_eq!(changes, [("procéder à", "effectué"), ("ancien", "nouveau")]);
        assert!(
            diff_correction("été", "été")
                .iter()
                .all(|part| !part.changed())
        );
    }
}
