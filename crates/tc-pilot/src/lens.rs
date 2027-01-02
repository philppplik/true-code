//! Region-capture planning for TrueCode Lens.
//!
//! Lens captures the region under the cursor or a user selection instead of
//! the whole desktop. This module models the geometry and relative token
//! savings; it performs no OS calls.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// A rectangle in screen coordinates (top-left origin).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenRect {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width in pixels; must be positive for a non-empty rectangle.
    pub width: i32,
    /// Height in pixels; must be positive for a non-empty rectangle.
    pub height: i32,
}

impl ScreenRect {
    /// Creates a rectangle.
    #[must_use]
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    /// Area in square pixels (`0` for an empty rectangle).
    #[must_use]
    pub fn area(&self) -> i64 {
        if self.width <= 0 || self.height <= 0 {
            return 0;
        }
        i64::from(self.width) * i64::from(self.height)
    }

    /// True when the rectangle covers no pixels.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.area() == 0
    }

    /// True when `(x, y)` is inside the half-open rectangle.
    #[must_use]
    pub fn contains(&self, x: i32, y: i32) -> bool {
        if self.is_empty() {
            return false;
        }
        let right = i64::from(self.x) + i64::from(self.width);
        let bottom = i64::from(self.y) + i64::from(self.height);
        i64::from(x) >= i64::from(self.x)
            && i64::from(x) < right
            && i64::from(y) >= i64::from(self.y)
            && i64::from(y) < bottom
    }

    /// Intersection with another rectangle, clipped to both.
    #[must_use]
    pub fn intersect(&self, other: Self) -> Option<Self> {
        if self.is_empty() || other.is_empty() {
            return None;
        }
        let left = i64::from(self.x).max(i64::from(other.x));
        let top = i64::from(self.y).max(i64::from(other.y));
        let right = (i64::from(self.x) + i64::from(self.width))
            .min(i64::from(other.x) + i64::from(other.width));
        let bottom = (i64::from(self.y) + i64::from(self.height))
            .min(i64::from(other.y) + i64::from(other.height));
        if right <= left || bottom <= top {
            return None;
        }
        Some(Self {
            x: i32::try_from(left).ok()?,
            y: i32::try_from(top).ok()?,
            width: i32::try_from(right - left).ok()?,
            height: i32::try_from(bottom - top).ok()?,
        })
    }
}

/// Why Lens asked for a capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LensKind {
    /// A small square around the cursor.
    Cursor,
    /// A user-selected rectangle.
    Selection,
    /// The whole screen (fallback).
    FullScreen,
}

/// Lens planning errors.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LensError {
    /// The supplied screen bounds are empty.
    #[error("screen bounds are empty")]
    EmptyScreen,
    /// The selection does not overlap the screen.
    #[error("selection does not overlap the screen")]
    EmptySelection,
    /// The cursor is outside the target screen.
    #[error("cursor ({x}, {y}) is outside the screen bounds")]
    CursorOutside {
        /// Cursor X.
        x: i32,
        /// Cursor Y.
        y: i32,
    },
    /// The cursor radius is zero.
    #[error("Lens radius must be at least 1 pixel")]
    InvalidRadius,
}

/// A concrete capture plan for one screen region.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LensPlan {
    /// Zero-based screen index.
    pub screen: u32,
    /// How the region was chosen.
    pub kind: LensKind,
    /// Region to capture after clipping to the screen.
    pub region: ScreenRect,
    /// Full screen bounds used for clipping and comparison.
    pub screen_bounds: ScreenRect,
    /// Full-screen pixel area.
    pub full_area_px: i64,
    /// Captured pixel area.
    pub included_area_px: i64,
    /// Region area divided by full-screen area (0.0–1.0).
    pub relative_token_ratio: f64,
    /// Relative token reduction versus capturing the whole screen, 0–100.
    pub estimated_token_saving_percent: f64,
}

impl LensPlan {
    /// A short plain-text summary.
    #[must_use]
    pub fn summary(&self) -> String {
        format!(
            "capture screen {} {}x{} at ({}, {}) — {:.1}% smaller than the full screen (relative token ratio {:.3})",
            self.screen,
            self.region.width,
            self.region.height,
            self.region.x,
            self.region.y,
            self.estimated_token_saving_percent,
            self.relative_token_ratio
        )
    }
}

/// Plans a Lens capture for the cursor region, selection or full screen.
///
/// Selection wins over the cursor; the cursor wins over the full screen.
/// Selected and cursor rectangles are clipped to the target screen.
pub fn plan_lens(
    screen_bounds: ScreenRect,
    selection: Option<ScreenRect>,
    cursor: Option<(i32, i32)>,
    radius: u32,
    screen: u32,
) -> Result<LensPlan, LensError> {
    if screen_bounds.is_empty() {
        return Err(LensError::EmptyScreen);
    }
    let (kind, region) = if let Some(selection) = selection {
        let clipped = screen_bounds.intersect(selection).ok_or(LensError::EmptySelection)?;
        (LensKind::Selection, clipped)
    } else if let Some((cx, cy)) = cursor {
        if !screen_bounds.contains(cx, cy) {
            return Err(LensError::CursorOutside { x: cx, y: cy });
        }
        if radius == 0 {
            return Err(LensError::InvalidRadius);
        }
        let half = i32::try_from(radius).unwrap_or(i32::MAX).min(4096);
        let wanted = ScreenRect::new(
            cx.saturating_sub(half),
            cy.saturating_sub(half),
            half.saturating_mul(2),
            half.saturating_mul(2),
        );
        let clipped =
            screen_bounds.intersect(wanted).ok_or(LensError::CursorOutside { x: cx, y: cy })?;
        (LensKind::Cursor, clipped)
    } else {
        (LensKind::FullScreen, screen_bounds)
    };
    let full_area_px = screen_bounds.area();
    let included_area_px = region.area();
    let relative_token_ratio = included_area_px as f64 / full_area_px as f64;
    let estimated_token_saving_percent = ((1.0 - relative_token_ratio) * 100.0).clamp(0.0, 100.0);
    Ok(LensPlan {
        screen,
        kind,
        region,
        screen_bounds,
        full_area_px,
        included_area_px,
        relative_token_ratio,
        estimated_token_saving_percent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> ScreenRect {
        ScreenRect::new(0, 0, 1920, 1080)
    }

    #[test]
    fn cursor_region_is_centered_clipped_and_smaller() {
        let plan = plan_lens(screen(), None, Some((960, 540)), 160, 1).expect("plans");
        assert_eq!(plan.kind, LensKind::Cursor);
        assert_eq!(plan.region, ScreenRect::new(800, 380, 320, 320));
        assert_eq!(plan.screen, 1);
        assert!(plan.estimated_token_saving_percent > 90.0);
        assert_eq!(
            plan.relative_token_ratio,
            plan.included_area_px as f64 / plan.full_area_px as f64
        );
    }

    #[test]
    fn cursor_region_clips_at_screen_edges() {
        let plan = plan_lens(screen(), None, Some((10, 10)), 160, 0).expect("plans");
        assert_eq!(plan.kind, LensKind::Cursor);
        assert_eq!(plan.region, ScreenRect::new(0, 0, 170, 170));
    }

    #[test]
    fn selection_is_clipped_and_wins_over_cursor() {
        let selection = ScreenRect::new(-100, -50, 500, 400);
        let plan = plan_lens(screen(), Some(selection), Some((960, 540)), 160, 0).expect("plans");
        assert_eq!(plan.kind, LensKind::Selection);
        assert_eq!(plan.region, ScreenRect::new(0, 0, 400, 350));
        assert!(plan.estimated_token_saving_percent > 90.0);
    }

    #[test]
    fn full_screen_is_the_fallback_and_saves_nothing() {
        let plan = plan_lens(screen(), None, None, 160, 0).expect("plans");
        assert_eq!(plan.kind, LensKind::FullScreen);
        assert_eq!(plan.region, screen());
        assert_eq!(plan.estimated_token_saving_percent, 0.0);
        assert_eq!(plan.relative_token_ratio, 1.0);
    }

    #[test]
    fn invalid_inputs_return_errors() {
        assert_eq!(
            plan_lens(ScreenRect::new(0, 0, 0, 10), None, None, 160, 0),
            Err(LensError::EmptyScreen)
        );
        assert_eq!(
            plan_lens(screen(), Some(ScreenRect::new(3000, 3000, 10, 10)), None, 160, 0),
            Err(LensError::EmptySelection)
        );
        assert_eq!(
            plan_lens(screen(), None, Some((5000, 5000)), 160, 0),
            Err(LensError::CursorOutside { x: 5000, y: 5000 })
        );
        assert_eq!(plan_lens(screen(), None, Some((10, 10)), 0, 0), Err(LensError::InvalidRadius));
    }

    #[test]
    fn rectangle_geometry_helpers_are_half_open() {
        let bounds = screen();
        assert!(bounds.contains(0, 0));
        assert!(bounds.contains(1919, 1079));
        assert!(!bounds.contains(1920, 1079));
        assert!(!bounds.contains(0, 1080));
        assert_eq!(
            bounds.intersect(ScreenRect::new(100, 100, 10, 10)),
            Some(ScreenRect::new(100, 100, 10, 10))
        );
        assert_eq!(bounds.intersect(ScreenRect::new(-10, -10, 5, 5)), None);
    }
}
