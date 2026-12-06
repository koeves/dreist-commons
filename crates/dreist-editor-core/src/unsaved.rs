//! The question asked before a new document replaces one with unsaved
//! changes: an alert menu (question, separator, answers) as the apps'
//! other confirmations.

/// The alert's text.
pub const QUESTION: &str = "Do you want to save the changes to the current preset?";

/// What the user chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Save the preset first (cancelling the file dialog cancels).
    Save,
    /// Go on without saving.
    Discard,
    /// Keep the current preset.
    Cancel,
}

/// The alert menu's items, in the order of [`answer`]'s indices.
pub fn items() -> Vec<String> {
    vec![QUESTION.into(), String::new(), "Save".into(), "Don't Save".into(), "Cancel".into()]
}

/// The answer for the chosen item (the question itself cancels).
pub fn answer(index: usize) -> Answer {
    match index {
        2 => Answer::Save,
        3 => Answer::Discard,
        _ => Answer::Cancel,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_match_answers() {
        let items = items();
        assert_eq!((items[2].as_str(), answer(2)), ("Save", Answer::Save));
        assert_eq!((items[3].as_str(), answer(3)), ("Don't Save", Answer::Discard));
        assert_eq!((items[4].as_str(), answer(4)), ("Cancel", Answer::Cancel));
        assert_eq!(answer(0), Answer::Cancel, "the question itself cancels");
    }
}
