use std::num::{NonZeroU16, NonZeroU32};

/// Terminal grid dimensions in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GridSize {
    columns: NonZeroU16,
    rows: NonZeroU16,
}

impl GridSize {
    #[must_use]
    pub const fn new(columns: NonZeroU16, rows: NonZeroU16) -> Self {
        Self { columns, rows }
    }

    #[must_use]
    pub const fn columns(self) -> u16 {
        self.columns.get()
    }

    #[must_use]
    pub const fn rows(self) -> u16 {
        self.rows.get()
    }

    pub(crate) fn contains(self, position: ViewportPosition) -> bool {
        position.column < self.columns() && position.row < self.rows()
    }
}

/// Size of one rendered cell in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CellPixelSize {
    width: NonZeroU32,
    height: NonZeroU32,
}

impl CellPixelSize {
    #[must_use]
    pub const fn new(width: NonZeroU32, height: NonZeroU32) -> Self {
        Self { width, height }
    }

    #[must_use]
    pub const fn width(self) -> u32 {
        self.width.get()
    }

    #[must_use]
    pub const fn height(self) -> u32 {
        self.height.get()
    }
}

/// Space between the surface edges and the cell grid, in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Padding {
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub left: u32,
}

/// How a terminal surface lays out its grid: cell counts, cell size, and padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SurfaceLayout {
    pub grid: GridSize,
    pub cell: CellPixelSize,
    pub padding: Padding,
}

impl SurfaceLayout {
    pub(crate) fn surface_width_px(self) -> u32 {
        u32::from(self.grid.columns())
            .saturating_mul(self.cell.width())
            .saturating_add(self.padding.left)
            .saturating_add(self.padding.right)
    }

    pub(crate) fn surface_height_px(self) -> u32 {
        u32::from(self.grid.rows())
            .saturating_mul(self.cell.height())
            .saturating_add(self.padding.top)
            .saturating_add(self.padding.bottom)
    }
}

/// A cell in the visible viewport, counted from its top-left cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ViewportPosition {
    pub column: u16,
    pub row: u16,
}

/// A cell anywhere on the active screen, where row 0 is the oldest retained scrollback row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScreenPosition {
    pub row: u32,
    pub column: u16,
}

/// A pointer position on the terminal surface in physical pixels, including padding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfacePoint {
    pub x: f32,
    pub y: f32,
}
