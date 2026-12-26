//! Place an anchored panel without depending on a window system.
//!
//! The caller chooses a display, a side, and **one** coordinate space. Use the
//! target display's scale for all conversions, including gaps and margins.
//! Coordinates increase to the right and down. A point is a zero-size anchor.
//!
//! For physical pixels, convert the inputs first and use [`Grid::WholePixels`].
//! Round the preferred size and distances. For the anchor and work area, round
//! both edges on each axis and derive the size from their difference. Use this
//! same edge rule when converting fractional output to pixels. Rounding the
//! origin and size independently can push the far edge out by one pixel.
//!
//! ```
//! use orivelle_native::geometry::{place, Options, Rect, Side, Size};
//!
//! let panel = place(
//!     Rect::new(-100.0, 760.0, 24.0, 24.0),
//!     Rect::new(-1280.0, 0.0, 1280.0, 760.0),
//!     Size::new(320.0, 180.0),
//!     Options { side: Side::Above, margin: 8.0, gap: 4.0, ..Options::default() },
//! )?;
//! assert_eq!(panel.rect, Rect::new(-328.0, 572.0, 320.0, 180.0));
//! # Ok::<(), orivelle_native::geometry::GeometryError>(())
//! ```

use core::fmt;

/// A rectangle in the selected display's coordinate space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// Left edge, possibly negative.
    pub x: f64,
    /// Top edge, possibly negative.
    pub y: f64,
    /// Horizontal extent.
    pub width: f64,
    /// Vertical extent.
    pub height: f64,
}

impl Rect {
    /// Construct a rectangle. [`place`] validates its use as an anchor or work area.
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    fn valid(self, grid: Grid) -> bool {
        let axis = |start: f64, length: f64| {
            grid.accepts(start)
                && grid.distance(length)
                && grid.accepts(start + length)
                && (length == 0.0 || start + length > start)
        };
        axis(self.x, self.width) && axis(self.y, self.height)
    }
}

/// Preferred panel size before fitting to the work area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    /// Positive width.
    pub width: f64,
    /// Positive height.
    pub height: f64,
}

impl Size {
    /// Construct a size. [`place`] checks that both dimensions are positive.
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// Preferred side of the anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Panel bottom faces the top of the anchor.
    Above,
    /// Panel top faces the bottom of the anchor.
    Below,
    /// Panel right edge faces the left of the anchor.
    Left,
    /// Panel left edge faces the right of the anchor.
    Right,
}

/// Alignment perpendicular to the opening direction. Start means left for
/// vertical openings and top for horizontal openings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Alignment {
    /// Align the panel's start with the anchor's start.
    Start,
    /// Center the panel on the anchor.
    Center,
    /// Align the panel's end with the anchor's end.
    End,
    /// Align the panel's end with the work area's inner margin.
    WorkAreaEnd,
    /// Align the anchor's center this far from the panel's end. Capped at
    /// the fitted panel length.
    FromEnd(f64),
}

/// How to represent coordinates and divide centered offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grid {
    /// Preserve fractional coordinates.
    Fractional,
    /// Require integer inputs. Truncate each halved offset toward zero
    /// **before** adding the origin, even on a display with a negative origin.
    WholePixels,
}

impl Grid {
    fn accepts(self, value: f64) -> bool {
        // Stay in the range where adjacent integer pixels are distinguishable.
        value.abs() < 9_007_199_254_740_992.0 && (self == Self::Fractional || value.fract() == 0.0)
    }

    fn distance(self, value: f64) -> bool {
        value >= 0.0 && self.accepts(value)
    }

    fn half(self, offset: f64) -> f64 {
        match self {
            Self::Fractional => offset / 2.0,
            Self::WholePixels => (offset / 2.0).trunc(),
        }
    }
}

/// Optional space reserved for an arrow on the edge facing the anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrow {
    /// Arrow length along the edge. Use zero for a point.
    pub extent: f64,
    /// Minimum clearance at each end of the edge.
    pub inset: f64,
}

/// Placement preferences. Distances must be nonnegative.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// Preferred opening direction, defaulting to [`Side::Below`].
    pub side: Side,
    /// Cross-axis alignment, defaulting to [`Alignment::Center`].
    pub alignment: Alignment,
    /// Inset from the edges of the work area, zero by default.
    pub margin: f64,
    /// Desired separation between the anchor and the panel, zero by default.
    pub gap: f64,
    /// Coordinate convention, defaulting to [`Grid::Fractional`].
    pub grid: Grid,
    /// Request an arrow offset, disabled by default.
    pub arrow: Option<Arrow>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            side: Side::Below,
            alignment: Alignment::Center,
            margin: 0.0,
            gap: 0.0,
            grid: Grid::Fractional,
            arrow: None,
        }
    }
}

/// Result in the same coordinates as the inputs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Fitted panel rectangle.
    pub rect: Rect,
    /// Leading edge of the arrow relative to the panel's left or top edge.
    /// Absent if no arrow was requested or there is too little space for it.
    pub arrow_offset: Option<f64>,
}

/// Invalid geometry, including values incompatible with the chosen grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeometryError {
    /// Invalid anchor bounds.
    InvalidAnchor,
    /// Empty or invalid work area.
    InvalidWorkArea,
    /// Empty or invalid preferred size.
    InvalidSize,
    /// Invalid margin, gap, alignment distance, or arrow dimensions.
    InvalidOptions,
    /// The panel dimensions cannot be represented at the resulting origin.
    Unrepresentable,
}

impl fmt::Display for GeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidAnchor => "invalid anchor",
            Self::InvalidWorkArea => "invalid work area",
            Self::InvalidSize => "invalid preferred size",
            Self::InvalidOptions => "invalid placement options",
            Self::Unrepresentable => "panel bounds cannot be represented",
        })
    }
}

impl core::error::Error for GeometryError {}

// Subtraction can round upward. Move inward only if adding the other
// component back would put the far edge outside the bound.
fn remaining(end: f64, used: f64) -> f64 {
    let limit = end - used;
    if limit + used > end {
        limit.next_down()
    } else {
        limit
    }
}

/// Position a panel relative to an anchor, keeping it inside the work area.
///
/// Each axis first reduces excessive margins to leave at least one unit
/// (or the entire axis if shorter). The panel shrinks only to fit the inset
/// work area. Clamping takes precedence over the gap and can cause overlap
/// with the anchor. This function never switches sides automatically.
///
/// # Errors
///
/// Dimensions of the work area and preferred panel must be positive. Anchor
/// dimensions may be zero. Every coordinate, edge and distance must be finite,
/// have magnitude below 2^53, and satisfy [`Options::grid`]. A positive extent
/// must remain distinguishable from zero at its origin.
pub fn place(
    anchor: Rect,
    work_area: Rect,
    preferred_size: Size,
    options: Options,
) -> Result<Placement, GeometryError> {
    let Options {
        side,
        alignment,
        margin,
        gap,
        grid,
        arrow,
    } = options;
    if !anchor.valid(grid) {
        return Err(GeometryError::InvalidAnchor);
    }
    if !work_area.valid(grid) || work_area.width == 0.0 || work_area.height == 0.0 {
        return Err(GeometryError::InvalidWorkArea);
    }
    if ![preferred_size.width, preferred_size.height]
        .into_iter()
        .all(|n| n > 0.0 && grid.accepts(n))
    {
        return Err(GeometryError::InvalidSize);
    }
    if !grid.distance(margin)
        || !grid.distance(gap)
        || matches!(alignment, Alignment::FromEnd(d) if !grid.distance(d))
        || arrow.is_some_and(|a| !grid.distance(a.extent) || !grid.distance(a.inset))
    {
        return Err(GeometryError::InvalidOptions);
    }

    let fit = |start: f64, length: f64, preferred: f64| {
        let inset = margin.min(grid.half((length - 1.0).max(0.0)));
        let low = start + inset;
        let end = start + length - inset;
        let mut extent = preferred.min(length - 2.0 * inset);
        if low + extent > end {
            extent = remaining(end, low);
        }
        let high = remaining(end, extent).max(low);
        (low, high, extent)
    };
    let (left, right, width) = fit(work_area.x, work_area.width, preferred_size.width);
    let (top, bottom, height) = fit(work_area.y, work_area.height, preferred_size.height);

    let align = |start: f64, length: f64, extent: f64, limit: f64| match alignment {
        Alignment::Start => start,
        Alignment::Center => start + grid.half(length - extent),
        Alignment::End => start + length - extent,
        Alignment::WorkAreaEnd => limit,
        Alignment::FromEnd(d) => start + grid.half(length) - (extent - d.min(extent)),
    };
    let x = match side {
        Side::Left => anchor.x - width - gap,
        Side::Right => anchor.x + anchor.width + gap,
        _ => align(anchor.x, anchor.width, width, right),
    }
    .clamp(left, right);
    let y = match side {
        Side::Above => anchor.y - height - gap,
        Side::Below => anchor.y + anchor.height + gap,
        _ => align(anchor.y, anchor.height, height, bottom),
    }
    .clamp(top, bottom);
    let rect = Rect::new(x, y, width, height);
    if width <= 0.0 || height <= 0.0 || !rect.valid(grid) {
        return Err(GeometryError::Unrepresentable);
    }

    let arrow_offset = arrow.and_then(|Arrow { extent, inset }| {
        let (start, length, available) = match side {
            Side::Above | Side::Below => (anchor.x - x, anchor.width, width),
            Side::Left | Side::Right => (anchor.y - y, anchor.height, height),
        };
        let limit = remaining(available - inset, extent);
        (limit >= inset).then(|| (start + grid.half(length - extent)).clamp(inset, limit))
    });
    Ok(Placement { rect, arrow_offset })
}
