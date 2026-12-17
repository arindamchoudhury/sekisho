//! Hidden characters (D168), as APM's content scanner sorts them: those that
//! can make text read differently from what a coding tool or a person sees.
//! The catalog scanner refuses or warns by these sets; the places that show
//! text a server wrote (a tool's description) drop them by the same sets.

/// How bad a hidden character is.
pub enum Class {
    /// Refuses an entry.
    Critical(&'static str),
    /// Listed as a warning.
    Warning(&'static str),
}

/// What `c` is, if it is hidden. `first` is whether it starts its text, where
/// a byte order mark is allowed.
pub fn classify(c: char, first: bool) -> Option<Class> {
    use Class::{Critical, Warning};
    Some(match c {
        '\u{202A}'..='\u{202E}' => Critical("bidirectional embedding or override"),
        '\u{2066}'..='\u{2069}' => Critical("bidirectional isolate"),
        '\u{E0001}'..='\u{E007F}' => Critical("tag character"),
        '\u{E0100}'..='\u{E01EF}' => Critical("variation selector supplement"),
        '\u{200B}'..='\u{200F}' => Warning("zero-width character or direction mark"),
        '\u{2060}'..='\u{2064}' => Warning("word joiner or invisible operator"),
        '\u{206A}'..='\u{206F}' => Warning("deprecated format character"),
        '\u{00AD}' => Warning("soft hyphen"),
        '\u{061C}' => Warning("Arabic letter mark"),
        '\u{FE00}'..='\u{FE0E}' => Warning("variation selector"),
        '\u{FFF9}'..='\u{FFFB}' => Warning("interlinear annotation"),
        '\u{FEFF}' if !first => Warning("byte order mark after the start"),
        _ => return None,
    })
}

/// What `c` is if it makes an instruction read differently from what a person
/// sees (D221): zero-width (U+200B–U+200D, U+2060, U+FEFF anywhere),
/// bidirectional (U+061C, U+200E, U+200F, U+202A–U+202E, U+2066–U+2069) or
/// tag (U+E0000–U+E007F).
pub fn invisible_kind(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}' => "zero-width character",
        '\u{061C}' | '\u{200E}' | '\u{200F}' => "direction mark",
        '\u{202A}'..='\u{202E}' => "bidirectional embedding or override",
        '\u{2066}'..='\u{2069}' => "bidirectional isolate",
        '\u{E0000}'..='\u{E007F}' => "tag character",
        _ => return None,
    })
}

/// Whether `c` is in any of the sets above, wherever it is in the text.
pub fn is_hidden(c: char) -> bool {
    classify(c, false).is_some() || invisible_kind(c).is_some()
}

/// `text` with every control and hidden character replaced by a space, for
/// showing to a person what someone else wrote.
pub fn plain(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || is_hidden(c) {
                ' '
            } else {
                c
            }
        })
        .collect()
}
