//! The visual language of the interface.
//!
//! One palette, one place. Colours are true-colour RGB values chosen to hold
//! their contrast on both dark and light terminals, and colour is never the only
//! carrier of meaning: every state also has a shape or a word next to it, so the
//! interface stays legible on a monochrome terminal and for colour-blind readers.

use ratatui::style::{Color, Modifier, Style};

/// Primary brand colour: electric sky.
pub const ACCENT: Color = Color::Rgb(56, 189, 248);
/// Secondary brand colour: soft violet, used for gradients and the plan.
pub const ACCENT_ALT: Color = Color::Rgb(167, 139, 250);
/// Positive state: mint.
pub const MINT: Color = Color::Rgb(52, 211, 153);
/// Caution: amber.
pub const WARN: Color = Color::Rgb(251, 191, 36);
/// Danger and refusals: coral red.
pub const DANGER: Color = Color::Rgb(248, 113, 113);
/// Primary text.
pub const TEXT: Color = Color::Rgb(228, 228, 231);
/// Secondary text and labels.
pub const MUTED: Color = Color::Rgb(113, 113, 122);
/// Quiet lines and inactive borders.
pub const BORDER: Color = Color::Rgb(63, 63, 74);
/// Stronger border when a surface has focus.
pub const BORDER_FOCUS: Color = ACCENT;
/// Text drawn on top of an accent background (pills, active tabs).
pub const ON_ACCENT: Color = Color::Rgb(9, 9, 11);
/// Surface behind dialogs and the About screen.
pub const SURFACE: Color = Color::Rgb(24, 24, 31);

/// Style for primary text.
pub const fn text() -> Style {
    Style::new().fg(TEXT)
}

/// Style for quiet labels and hints.
pub const fn muted() -> Style {
    Style::new().fg(MUTED)
}

/// Style for a bold accent title.
pub const fn title() -> Style {
    Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)
}

/// Style for an accent pill: dark text on the accent colour.
pub const fn pill(background: Color) -> Style {
    Style::new().fg(ON_ACCENT).bg(background).add_modifier(Modifier::BOLD)
}

/// Style for a focused rounded border.
pub const fn border_focus() -> Style {
    Style::new().fg(BORDER_FOCUS)
}

/// Colour along the brand gradient. The index runs `0..width`; `0` is [`ACCENT`]
/// and `width - 1` is [`ACCENT_ALT`].
#[must_use]
pub fn gradient_colour(index: usize, width: usize) -> Color {
    if width <= 1 {
        return ACCENT;
    }
    let position = index.min(width - 1);
    let step = u8::try_from(position * 255 / (width - 1)).unwrap_or(255);
    let (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) = (ACCENT, ACCENT_ALT) else {
        return ACCENT;
    };
    Color::Rgb(mix(r1, r2, step), mix(g1, g2, step), mix(b1, b2, step))
}

/// Integer linear interpolation between two channel values.
fn mix(from: u8, to: u8, step: u8) -> u8 {
    let t = u32::from(step);
    let value = (u32::from(from) * (255 - t) + u32::from(to) * t + 127) / 255;
    u8::try_from(value).unwrap_or(255)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gradient_starts_at_the_accent_and_ends_at_the_alternate() {
        assert_eq!(gradient_colour(0, 5), ACCENT);
        assert_eq!(gradient_colour(4, 5), ACCENT_ALT);
        assert_eq!(gradient_colour(3, 1), ACCENT);
    }

    #[test]
    fn a_gradient_never_exits_the_colour_range() {
        let Color::Rgb(r, g, b) = gradient_colour(2, 3) else {
            panic!("expected RGB");
        };
        assert!(r > 0 || g > 0 || b > 0);
    }
}
