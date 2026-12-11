pub const MIN_SIZE: u16 = 3;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct GridSize {
    pub columns: u16,
    pub rows: u16,
}

impl GridSize {
    pub const fn new(columns: u16, rows: u16) -> Self {
        Self {
            columns: if columns < MIN_SIZE {
                MIN_SIZE
            } else {
                columns
            },
            rows: if rows < MIN_SIZE { MIN_SIZE } else { rows },
        }
    }

    pub fn capacity(self) -> usize {
        usize::from(self.columns) * usize::from(self.rows)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(self) -> i32 {
        self.y + self.h
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn intersects(self, other: Self) -> bool {
        self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }
    pub fn inset(self, gap: i32) -> Self {
        Self::new(
            self.x + gap,
            self.y + gap,
            (self.w - 2 * gap).max(0),
            (self.h - 2 * gap).max(0),
        )
    }
}

pub fn px(value: i32, dpi: u32) -> i32 {
    ((i64::from(value) * i64::from(dpi) + 48) / 96) as i32
}

pub const SEARCH_ROW_HEIGHT: i32 = 42;

pub fn preferred_size(size: GridSize, dpi: u32, search: bool) -> (i32, i32) {
    (
        px(42 + 114 * i32::from(size.columns), dpi),
        px(172 + 112 * i32::from(size.rows), dpi)
            + if search {
                px(SEARCH_ROW_HEIGHT, dpi)
            } else {
                0
            },
    )
}

fn scale(value: i32, numerator: i32, denominator: i32) -> i32 {
    let mapped = i64::from(value) * i64::from(numerator) / i64::from(denominator);
    mapped.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn cell_at(pixel: i32, length: i32, count: u16) -> usize {
    ((i64::from(pixel + 1) * i64::from(count) - 1) / i64::from(length)) as usize
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy)]
pub struct Bar {
    pub track: Rect,
    pub thumb: Rect,
    pub overflow: i32,
    pub axis: Axis,
}
impl Bar {
    pub fn new(
        track: Rect,
        axis: Axis,
        view: i32,
        content: i32,
        offset: i32,
        min_thumb: i32,
    ) -> Self {
        let length = match axis {
            Axis::Horizontal => track.w,
            Axis::Vertical => track.h,
        };
        let thumb_len = scale(length, view, content).clamp(min_thumb.min(length), length);
        let overflow = content - view;
        let start = scale(length - thumb_len, offset, overflow);
        let thumb = match axis {
            Axis::Horizontal => Rect::new(track.x + start, track.y, thumb_len, track.h),
            Axis::Vertical => Rect::new(track.x, track.y + start, track.w, thumb_len),
        };
        Self {
            track,
            thumb,
            overflow,
            axis,
        }
    }
    pub fn scroll_delta(self, pointer_delta: i32) -> i32 {
        let travel = match self.axis {
            Axis::Horizontal => self.track.w - self.thumb.w,
            Axis::Vertical => self.track.h - self.thumb.h,
        };
        scale(pointer_delta, self.overflow, travel.max(1))
    }
}

pub struct Layout {
    pub view: Rect,
    pub content_w: i32,
    pub content_h: i32,
    pub x: i32,
    pub y: i32,
    size: GridSize,
    pub dpi: u32,
    bar_size: i32,
}
impl Layout {
    pub fn new(
        width: i32,
        height: i32,
        dpi: u32,
        size: GridSize,
        x: i32,
        y: i32,
        search: bool,
    ) -> Self {
        let edge = px(16, dpi);
        let top = px(117, dpi)
            + if search {
                px(SEARCH_ROW_HEIGHT, dpi)
            } else {
                0
            };
        let bottom = px(54, dpi);
        let outer_w = (width - 2 * edge).max(1);
        let outer_h = (height - top - bottom).max(1);
        let bar_size = px(12, dpi);
        let min_w = px(102 * i32::from(size.columns), dpi);
        let min_h = px(108 * i32::from(size.rows), dpi);
        let vertical = min_h > outer_h || (min_w > outer_w && min_h > outer_h - bar_size);
        let horizontal = min_w > outer_w - if vertical { bar_size } else { 0 };
        let view = Rect::new(
            edge,
            top,
            (outer_w - if vertical { bar_size } else { 0 }).max(1),
            (outer_h - if horizontal { bar_size } else { 0 }).max(1),
        );
        let content_w = min_w.max(view.w);
        let content_h = min_h.max(view.h);
        Self {
            view,
            content_w,
            content_h,
            x: x.clamp(0, content_w - view.w),
            y: y.clamp(0, content_h - view.h),
            size,
            dpi,
            bar_size,
        }
    }
    pub fn bar(&self, axis: Axis) -> Option<Bar> {
        let view = self.view;
        let (track, viewport, content, offset) = match axis {
            Axis::Horizontal => (
                Rect::new(view.x, view.bottom(), view.w, self.bar_size),
                view.w,
                self.content_w,
                self.x,
            ),
            Axis::Vertical => (
                Rect::new(view.right(), view.y, self.bar_size, view.h),
                view.h,
                self.content_h,
                self.y,
            ),
        };
        (content > viewport)
            .then(|| Bar::new(track, axis, viewport, content, offset, px(24, self.dpi)))
    }
    pub fn cell(&self, index: usize) -> Rect {
        let columns = i32::from(self.size.columns);
        let rows = i32::from(self.size.rows);
        let row = (index / columns as usize) as i32;
        let col = (index % columns as usize) as i32;
        let x = scale(col, self.content_w, columns);
        let y = scale(row, self.content_h, rows);
        Rect::new(
            self.view.x + x - self.x,
            self.view.y + y - self.y,
            scale(col + 1, self.content_w, columns) - x,
            scale(row + 1, self.content_h, rows) - y,
        )
    }

    pub fn visible_cells(&self) -> impl Iterator<Item = usize> {
        let columns = usize::from(self.size.columns);
        let first_column = cell_at(self.x, self.content_w, self.size.columns);
        let last_column = cell_at(self.x + self.view.w - 1, self.content_w, self.size.columns);
        let first_row = cell_at(self.y, self.content_h, self.size.rows);
        let last_row = cell_at(self.y + self.view.h - 1, self.content_h, self.size.rows);
        (first_row..=last_row).flat_map(move |row| {
            (first_column..=last_column).map(move |column| row * columns + column)
        })
    }
    pub fn hit_cell(&self, x: i32, y: i32) -> Option<usize> {
        if !self.view.contains(x, y) {
            return None;
        }
        let column = cell_at(self.x + x - self.view.x, self.content_w, self.size.columns);
        let row = cell_at(self.y + y - self.view.y, self.content_h, self.size.rows);
        let index = row * usize::from(self.size.columns) + column;
        self.cell(index)
            .inset(px(4, self.dpi))
            .contains(x, y)
            .then_some(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smaller_grids_clear_offsets_and_scrollbars() {
        for dpi in [96, 120, 144, 192] {
            let big = Layout::new(
                px(1068, dpi),
                px(1050, dpi),
                dpi,
                GridSize::new(16, 16),
                300,
                400,
                false,
            );
            assert!(big.bar(Axis::Horizontal).is_some() && big.bar(Axis::Vertical).is_some());
            for size in [GridSize::new(3, 3), GridSize::new(6, 9)] {
                for search in [false, true] {
                    let (w, h) = preferred_size(size, dpi, search);
                    let small = Layout::new(w, h, dpi, size, big.x, big.y, search);
                    assert_eq!((small.x, small.y), (0, 0));
                    assert!(
                        small.bar(Axis::Horizontal).is_none()
                            && small.bar(Axis::Vertical).is_none()
                    );
                }
            }
        }
    }

    #[test]
    fn hit_testing_tracks_scrolling_and_tile_gaps() {
        let layout = Layout::new(620, 560, 96, GridSize::new(16, 12), 100, 200, false);
        let cell = layout.cell(3 * 16 + 3);
        assert_eq!(layout.hit_cell(cell.x + 10, cell.y + 10), Some(51));
        assert_eq!(layout.hit_cell(cell.x, cell.y), None);
        assert_eq!(layout.hit_cell(layout.view.right(), layout.view.y), None);
    }

    #[test]
    fn large_rectangles_visit_only_visible_cells() {
        let size = GridSize::new(u16::MAX, 1000);
        let layout = Layout::new(1100, 800, 144, size, i32::MAX, i32::MAX, false);
        let cells: Vec<_> = layout.visible_cells().collect();
        assert!(cells.len() < 100);
        assert_eq!(cells.last(), Some(&(size.capacity() - 1)));
        assert!(layout.bar(Axis::Horizontal).is_some());
        assert_eq!(GridSize::new(1, 2), GridSize::new(3, 3));
    }
}
