//! Whiteboard ink primitives and structured `[POINT:…]` tags.
//!
//! The overlay draws primitives rather than screenshots. Annotations are
//! click-through by default and fade after a short window.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default time an annotation stays visible before fading out.
pub const DEFAULT_FADE_MS: u64 = 12_000;
/// Shortest allowed fade window.
pub const MIN_FADE_MS: u64 = 5_000;
/// Longest allowed fade window.
pub const MAX_FADE_MS: u64 = 20_000;
/// Pointer targets are half this size around the annotated point.
pub const DEFAULT_POINT_RADIUS: f32 = 22.0;

/// Errors from parsing coordinates or annotation tags.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum InkError {
    /// A tag did not start with `[POINT:` or had no closing bracket.
    #[error("invalid POINT tag: {0}")]
    InvalidPointTag(String),
    /// X or Y was not an integer.
    #[error("invalid POINT coordinates: {0}")]
    InvalidCoordinates(String),
    /// The screen id after `screen` was not a positive integer.
    #[error("invalid POINT screen: {0}")]
    InvalidScreen(String),
}

/// A structured pointer tag, e.g. `[POINT:640,360:Save:screen2]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointTag {
    /// X coordinate on the target screen.
    pub x: i32,
    /// Y coordinate on the target screen.
    pub y: i32,
    /// Optional label shown next to the pointer.
    pub label: Option<String>,
    /// Optional zero-based screen index from `screenN`.
    pub screen: Option<u32>,
}

impl PointTag {
    /// Parses one complete tag including its brackets.
    pub fn parse(raw: &str) -> Result<Self, InkError> {
        let trimmed = raw.trim();
        let inner = trimmed
            .strip_prefix("[POINT:")
            .and_then(|value| value.strip_suffix(']'))
            .ok_or_else(|| InkError::InvalidPointTag(raw.to_owned()))?;
        let mut parts = inner.splitn(3, ':');
        let coords = parts.next().unwrap_or_default();
        let mut numbers = coords.split(',');
        let x_raw = numbers.next().unwrap_or_default().trim();
        let y_raw = numbers.next().unwrap_or_default().trim();
        if y_raw.is_empty() || numbers.next().is_some() {
            return Err(InkError::InvalidCoordinates(coords.to_owned()));
        }
        let x =
            x_raw.parse::<i32>().map_err(|_| InkError::InvalidCoordinates(coords.to_owned()))?;
        let y =
            y_raw.parse::<i32>().map_err(|_| InkError::InvalidCoordinates(coords.to_owned()))?;

        let second = parts.next();
        let third = parts.next();
        let mut label = None;
        let mut screen = None;
        if let Some(value) = second {
            if let Some(screen_raw) = value.strip_prefix("screen") {
                let index = screen_raw
                    .parse::<u32>()
                    .map_err(|_| InkError::InvalidScreen(value.to_owned()))?;
                screen = Some(index);
            } else if !value.trim().is_empty() {
                label = Some(value.trim().to_owned());
            }
        }
        if let Some(value) = third {
            let screen_raw = value
                .strip_prefix("screen")
                .ok_or_else(|| InkError::InvalidScreen(value.to_owned()))?;
            let index =
                screen_raw.parse::<u32>().map_err(|_| InkError::InvalidScreen(value.to_owned()))?;
            screen = Some(index);
        }
        Ok(Self { x, y, label, screen })
    }

    /// Renders the tag back to the compact form.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = format!("[POINT:{},{}", self.x, self.y);
        if let Some(label) = &self.label {
            out.push(':');
            out.push_str(label);
        }
        if let Some(screen) = self.screen {
            out.push_str(&format!(":screen{screen}"));
        }
        out.push(']');
        out
    }

    /// The structured annotation action this tag asks for.
    #[must_use]
    pub fn annotation(&self) -> InkPrimitive {
        let cx = self.x as f32;
        let cy = self.y as f32;
        InkPrimitive::Group(vec![
            InkPrimitive::Circle { cx, cy, r: DEFAULT_POINT_RADIUS },
            InkPrimitive::Arrow {
                from: InkPoint { x: cx + 78.0, y: cy - 64.0 },
                to: InkPoint {
                    x: cx + DEFAULT_POINT_RADIUS * 0.72,
                    y: cy - DEFAULT_POINT_RADIUS * 0.72,
                },
            },
            InkPrimitive::Text {
                x: cx + 84.0,
                y: cy - 68.0,
                text: self.label.clone().unwrap_or_else(|| "Here".to_owned()),
            },
        ])
    }
}

/// Extracts every `[POINT:…]` tag from prose.
///
/// Bracketed chunks that are not POINT tags are ignored; a malformed POINT
/// tag is returned as an error rather than silently dropped.
pub fn extract_point_tags(text: &str) -> Result<Vec<PointTag>, InkError> {
    let mut tags = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("[POINT:") {
        let after = &rest[start..];
        let Some(end) = after.find(']') else {
            return Err(InkError::InvalidPointTag(after.to_owned()));
        };
        let raw = &after[..=end];
        tags.push(PointTag::parse(raw)?);
        rest = &after[end + 1..];
    }
    Ok(tags)
}

/// A point in whiteboard coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InkPoint {
    /// X coordinate.
    pub x: f32,
    /// Y coordinate.
    pub y: f32,
}

/// A drawable ink primitive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InkPrimitive {
    /// A straight line.
    Line {
        /// Start point.
        from: InkPoint,
        /// End point.
        to: InkPoint,
    },
    /// An arrow pointing at a target.
    Arrow {
        /// Start point.
        from: InkPoint,
        /// Arrow tip.
        to: InkPoint,
    },
    /// A freehand stroke made of ordered points.
    Freehand {
        /// Points in drawing order.
        points: Vec<InkPoint>,
    },
    /// A circle.
    Circle {
        /// Centre X.
        cx: f32,
        /// Centre Y.
        cy: f32,
        /// Radius.
        r: f32,
    },
    /// A rectangle with a top-left origin.
    Rect {
        /// Left edge.
        x: f32,
        /// Top edge.
        y: f32,
        /// Width.
        w: f32,
        /// Height.
        h: f32,
    },
    /// Text placed on the whiteboard.
    Text {
        /// Left baseline X.
        x: f32,
        /// Baseline Y.
        y: f32,
        /// Text content.
        text: String,
    },
    /// A group of primitives that animate together.
    Group(Vec<InkPrimitive>),
}

impl InkPrimitive {
    /// A rough ink length in pixels, used to pace drawing.
    #[must_use]
    pub fn path_length(&self) -> f32 {
        match self {
            Self::Line { from, to } | Self::Arrow { from, to } => distance(*from, *to),
            Self::Freehand { points } => {
                points.windows(2).map(|pair| distance(pair[0], pair[1])).sum()
            }
            Self::Circle { r, .. } => 2.0 * std::f32::consts::PI * r.abs(),
            Self::Rect { w, h, .. } => 2.0 * (w.abs() + h.abs()),
            Self::Text { text, .. } => text.chars().count() as f32 * 12.0,
            Self::Group(items) => items.iter().map(Self::path_length).sum(),
        }
    }

    /// Estimated animation time in milliseconds, clamped to a readable range.
    #[must_use]
    pub fn estimated_duration_ms(&self) -> u64 {
        let base = match self {
            Self::Text { .. } => 240.0,
            Self::Group(_) => 320.0,
            _ => 180.0,
        };
        let raw = (base + self.path_length() * 1.35).round() as u64;
        raw.clamp(180, 2_400)
    }
}

fn distance(a: InkPoint, b: InkPoint) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

/// A primitive placed on a timeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    /// Stable stroke id.
    pub id: u64,
    /// The primitive to draw.
    pub primitive: InkPrimitive,
    /// When drawing starts, relative to the explanation.
    pub start_ms: u64,
    /// How long drawing takes.
    pub duration_ms: u64,
    /// Fade out after this many milliseconds; always within 5–20 s.
    pub fade_after_ms: u64,
}

impl Stroke {
    /// Progress from 0.0 to 1.0 at `elapsed_ms`, or `None` when faded out.
    #[must_use]
    pub fn progress_at(&self, elapsed_ms: u64) -> Option<f32> {
        if elapsed_ms < self.start_ms {
            return Some(0.0);
        }
        let fade_start = self.start_ms.saturating_add(self.fade_after_ms);
        if elapsed_ms >= fade_start.saturating_add(400) {
            return None;
        }
        if self.duration_ms == 0 {
            return Some(1.0);
        }
        let progress = elapsed_ms.saturating_sub(self.start_ms) as f32 / self.duration_ms as f32;
        Some(progress.min(1.0))
    }
}

/// Whiteboard state: ordered strokes, fade window and pointer policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InkBoard {
    /// Ordered strokes.
    pub strokes: Vec<Stroke>,
    /// Whether the overlay passes clicks through to apps below. Defaults to true.
    pub click_through: bool,
    /// Fade window applied to new strokes, within 5–20 seconds.
    pub fade_after_ms: u64,
    next_id: u64,
}

impl Default for InkBoard {
    fn default() -> Self {
        Self {
            strokes: Vec::new(),
            click_through: true,
            fade_after_ms: DEFAULT_FADE_MS,
            next_id: 1,
        }
    }
}

impl InkBoard {
    /// Creates an empty board with the click-through invariant on.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the fade window, clamped to 5–20 seconds.
    pub fn set_fade_window(&mut self, fade_after_ms: u64) {
        self.fade_after_ms = fade_after_ms.clamp(MIN_FADE_MS, MAX_FADE_MS);
    }

    /// Toggles click-through. Only the small overlay controls should turn it off.
    pub fn set_click_through(&mut self, click_through: bool) {
        self.click_through = click_through;
    }

    /// Adds one primitive at `start_ms`, computing its draw duration.
    pub fn add_primitive(&mut self, primitive: InkPrimitive, start_ms: u64) -> &Stroke {
        let id = self.next_id;
        self.next_id += 1;
        let stroke = Stroke {
            id,
            duration_ms: primitive.estimated_duration_ms(),
            primitive,
            start_ms,
            fade_after_ms: self.fade_after_ms,
        };
        self.strokes.push(stroke);
        self.strokes.last().expect("just pushed")
    }

    /// Adds a structured POINT annotation.
    pub fn annotate(&mut self, tag: &PointTag, start_ms: u64) -> &Stroke {
        self.add_primitive(tag.annotation(), start_ms)
    }

    /// Adds several primitives one after another, paced to `speech_duration_ms`.
    ///
    /// The last stroke starts no later than the speech ends, so ink stays in
    /// sync with the voice track.
    pub fn add_sequence(&mut self, primitives: &[InkPrimitive], speech_duration_ms: u64) {
        let durations: Vec<u64> =
            primitives.iter().map(InkPrimitive::estimated_duration_ms).collect();
        let total: u64 = durations.iter().sum();
        let mut cursor = 0u64;
        for (primitive, duration) in primitives.iter().zip(durations) {
            let start = if total == 0 {
                0
            } else {
                speech_duration_ms.saturating_sub(duration).saturating_mul(cursor) / total.max(1)
            };
            self.add_primitive(primitive.clone(), start);
            cursor = cursor.saturating_add(duration);
        }
    }

    /// Clears every stroke.
    pub fn clear(&mut self) {
        self.strokes.clear();
    }

    /// Renders the board as an SVG document with a transparent background.
    #[must_use]
    pub fn to_svg(&self, width: u32, height: u32) -> String {
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\" fill=\"none\" stroke=\"#38bdf8\" stroke-width=\"3\" stroke-linecap=\"round\" stroke-linejoin=\"round\">"
        );
        for stroke in &self.strokes {
            render_primitive(&stroke.primitive, &mut out);
        }
        out.push_str("</svg>");
        out
    }
}

fn render_primitive(primitive: &InkPrimitive, out: &mut String) {
    match primitive {
        InkPrimitive::Line { from, to } | InkPrimitive::Arrow { from, to } => {
            out.push_str(&format!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"/>",
                from.x, from.y, to.x, to.y
            ));
        }
        InkPrimitive::Freehand { points } => {
            let Some(first) = points.first() else { return };
            out.push_str(&format!("<polyline points=\"{}", first.x));
            out.push(',');
            out.push_str(&first.y.to_string());
            for point in &points[1..] {
                out.push(' ');
                out.push_str(&format!("{},{}", point.x, point.y));
            }
            out.push_str("\"/>");
        }
        InkPrimitive::Circle { cx, cy, r } => {
            out.push_str(&format!("<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\"/>"));
        }
        InkPrimitive::Rect { x, y, w, h } => {
            out.push_str(&format!("<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\"/>"));
        }
        InkPrimitive::Text { x, y, text } => {
            out.push_str(&format!(
                "<text x=\"{x}\" y=\"{y}\" fill=\"#e2e8f0\" stroke=\"none\" font-size=\"16\">{}</text>",
                escape_xml(text)
            ));
        }
        InkPrimitive::Group(items) => {
            out.push_str("<g>");
            for item in items {
                render_primitive(item, out);
            }
            out.push_str("</g>");
        }
    }
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_tag_roundtrips_and_extracts_from_text() {
        let tag = PointTag::parse("[POINT:640,360:Save:screen2]").expect("parses");
        assert_eq!(tag.x, 640);
        assert_eq!(tag.y, 360);
        assert_eq!(tag.label.as_deref(), Some("Save"));
        assert_eq!(tag.screen, Some(2));
        assert_eq!(tag.render(), "[POINT:640,360:Save:screen2]");

        let tags = extract_point_tags("Click [POINT:10,20:Run] then [POINT:30,40:Next:screen1].")
            .expect("extracts");
        assert_eq!(tags.len(), 2);
        assert_eq!(tags[1].screen, Some(1));

        assert!(PointTag::parse("[POINT:x,2]").is_err());
        assert!(PointTag::parse("[POINT:1,2:label:screenX]").is_err());
        assert!(extract_point_tags("[POINT:1,2").is_err());
    }

    #[test]
    fn point_annotation_produces_structured_primitives() {
        let tag = PointTag { x: 100, y: 200, label: Some("Save".to_owned()), screen: Some(1) };
        let InkPrimitive::Group(items) = tag.annotation() else {
            panic!("annotation must be a group");
        };
        assert_eq!(items.len(), 3);
        assert!(matches!(items[0], InkPrimitive::Circle { .. }));
        assert!(matches!(items[1], InkPrimitive::Arrow { .. }));
        assert!(matches!(&items[2], InkPrimitive::Text { text, .. } if text == "Save"));
    }

    #[test]
    fn board_is_click_through_by_default_and_fades_within_bounds() {
        let mut board = InkBoard::new();
        assert!(board.click_through);
        board.set_fade_window(1);
        assert_eq!(board.fade_after_ms, MIN_FADE_MS);
        board.set_fade_window(99_000);
        assert_eq!(board.fade_after_ms, MAX_FADE_MS);

        let stroke = board
            .add_primitive(
                InkPrimitive::Line {
                    from: InkPoint { x: 0.0, y: 0.0 },
                    to: InkPoint { x: 100.0, y: 0.0 },
                },
                1_000,
            )
            .clone();
        assert!(stroke.duration_ms >= 180);
        assert_eq!(stroke.progress_at(0), Some(0.0));
        assert_eq!(stroke.progress_at(stroke.start_ms + stroke.duration_ms), Some(1.0));
        assert!(stroke.progress_at(stroke.start_ms + stroke.fade_after_ms + 500).is_none());
    }

    #[test]
    fn streaming_sequence_stays_within_speech_window() {
        let primitives = vec![
            InkPrimitive::Line {
                from: InkPoint { x: 0.0, y: 0.0 },
                to: InkPoint { x: 200.0, y: 0.0 },
            },
            InkPrimitive::Circle { cx: 300.0, cy: 100.0, r: 40.0 },
            InkPrimitive::Text { x: 40.0, y: 80.0, text: "TCP handshake".to_owned() },
        ];
        let mut board = InkBoard::new();
        board.add_sequence(&primitives, 6_000);
        assert_eq!(board.strokes.len(), 3);
        let mut previous = 0;
        for stroke in &board.strokes {
            assert!(stroke.start_ms >= previous);
            assert!(stroke.start_ms + stroke.duration_ms <= 6_000 + 2_400);
            previous = stroke.start_ms;
        }
    }

    #[test]
    fn svg_output_contains_escaped_text_and_shapes() {
        let mut board = InkBoard::new();
        board.annotate(
            &PointTag { x: 10, y: 20, label: Some("<Save & run>".to_owned()), screen: None },
            0,
        );
        let svg = board.to_svg(800, 600);
        assert!(svg.contains("<svg"));
        assert!(svg.contains("<circle"));
        assert!(svg.contains("&lt;Save &amp; run&gt;"));
        assert!(!svg.contains("<Save"));
    }
}
