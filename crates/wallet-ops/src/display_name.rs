//! Names that a dapp or a remote publisher supplies, made safe to show in wallet text.

/// Drops control and bidirectional control characters, collapses whitespace to single spaces and
/// keeps at most 80 characters. `None` when nothing remains.
#[must_use]
pub fn sanitize_display_name(value: &str) -> Option<String> {
    const MAX_DISPLAY_NAME_CHARS: usize = 80;
    let mut sanitized = String::new();
    let mut pending_space = false;
    for character in value.chars() {
        if is_dropped(character) {
            pending_space = !sanitized.is_empty();
            continue;
        }
        if pending_space {
            sanitized.push(' ');
            pending_space = false;
        }
        sanitized.push(character);
    }
    let sanitized = sanitized
        .chars()
        .take(MAX_DISPLAY_NAME_CHARS)
        .collect::<String>();
    (!sanitized.is_empty()).then_some(sanitized)
}

/// Characters a display name never keeps; a run of them becomes one space between words.
const fn is_dropped(character: char) -> bool {
    character.is_control() || is_bidi_control(character) || character.is_whitespace()
}

/// Characters that reorder the text around them when it is shaped.
#[must_use]
pub const fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{61c}'
    )
}
