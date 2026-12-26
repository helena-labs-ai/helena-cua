#![forbid(unsafe_code)]

/// Tile size in pixels.
pub const TILE: u32 = 32;

/// Maximum window side length in pixels. Windows larger than this are clamped to
/// this size for tile-grid purposes to prevent excessive allocation.
pub const MAX_WINDOW_SIDE: u32 = 32768;

const TILE_I64: i64 = TILE as i64;
const MAX_SIDE_I64: i64 = MAX_WINDOW_SIDE as i64;

/// A rectangle in screen coordinates, half-open like Win32 `RECT`:
/// `right` and `bottom` are excluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    /// Returns true if the rectangle has no area (empty or inverted).
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    #[inline]
    fn width_i64(self) -> i64 {
        i64::from(self.right) - i64::from(self.left)
    }

    #[inline]
    fn height_i64(self) -> i64 {
        i64::from(self.bottom) - i64::from(self.top)
    }
}

/// A move operation: content moved from (`src_x`, `src_y`) to `dst`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MoveRect {
    pub src_x: i32,
    pub src_y: i32,
    pub dst: Rect,
}

/// A set of changed tiles for one window.
///
/// The tile grid origin is the window's top-left corner. The window rectangle is
/// given in screen coordinates and may have negative coordinates (multi-monitor).
///
/// The grid is capped to `MAX_WINDOW_SIDE` (32768 px) on each side so that an
/// absurd window (e.g. `i32::MIN..i32::MAX`) cannot allocate gigabytes; only the
/// top-left 32768x32768 region of such a window is considered.
#[derive(Clone, Debug)]
pub struct TileSet {
    window: Rect,
    // Effective (possibly clamped) window bounds used for the grid.
    eff_left: i64,
    eff_top: i64,
    eff_right: i64,
    eff_bottom: i64,
    cols: u32,
    rows: u32,
    bits: Vec<u64>,
    marked: usize,
}

impl TileSet {
    /// Creates a new tile set for `window` (screen coordinates).
    ///
    /// A zero or negative sized window yields an empty set.
    pub fn new(window: Rect) -> Self {
        let mut ts = TileSet {
            window,
            eff_left: i64::from(window.left),
            eff_top: i64::from(window.top),
            eff_right: i64::from(window.left),
            eff_bottom: i64::from(window.top),
            cols: 0,
            rows: 0,
            bits: Vec::new(),
            marked: 0,
        };
        if window.is_empty() {
            return ts;
        }
        let w = window.width_i64().min(MAX_SIDE_I64);
        let h = window.height_i64().min(MAX_SIDE_I64);
        let cols = ((w + TILE_I64 - 1) / TILE_I64) as u32;
        let rows = ((h + TILE_I64 - 1) / TILE_I64) as u32;
        // Defensive cap: ensure cols*rows doesn't overflow usize in absurd cases.
        // With MAX_SIDE 32768 this is at most 1024*1024 = 1_048_576 tiles.
        let total = (cols as u64).saturating_mul(rows as u64);
        let max_tiles = ((MAX_SIDE_I64 + TILE_I64 - 1) / TILE_I64) as u64
            * ((MAX_SIDE_I64 + TILE_I64 - 1) / TILE_I64) as u64;
        let (cols, rows, total) = if total > max_tiles {
            let side = ((MAX_SIDE_I64 + TILE_I64 - 1) / TILE_I64) as u32;
            (side, side, (side as u64) * (side as u64))
        } else {
            (cols, rows, total)
        };
        let words = total.div_ceil(64) as usize;
        ts.eff_left = i64::from(window.left);
        ts.eff_top = i64::from(window.top);
        ts.eff_right = i64::from(window.left) + i64::from(cols) * TILE_I64;
        // Clamp eff_right/bottom to not exceed window.right/bottom? No - grid covers
        // the clamped window area. But tile_rect clips to window anyway.
        // Keep eff bounds as the grid extent (may be slightly larger than window on last tile).
        // Actually better to use window-clamped extent for intersection but grid sized by cols/rows.
        ts.eff_right = i64::from(window.left) + w;
        ts.eff_bottom = i64::from(window.top) + h;
        ts.cols = cols;
        ts.rows = rows;
        ts.bits = vec![0u64; words];
        ts
    }



    #[inline]
    fn index(&self, col: u32, row: u32) -> usize {
        (row as usize) * (self.cols as usize) + (col as usize)
    }

    fn mark(&mut self, col: u32, row: u32) {
        if col >= self.cols || row >= self.rows {
            return;
        }
        let idx = self.index(col, row);
        let word = idx / 64;
        let bit = idx % 64;
        let mask = 1u64 << bit;
        if self.bits[word] & mask == 0 {
            self.bits[word] |= mask;
            self.marked += 1;
        }
    }

    fn is_marked(&self, col: u32, row: u32) -> bool {
        if col >= self.cols || row >= self.rows {
            return false;
        }
        let idx = self.index(col, row);
        let word = idx / 64;
        let bit = idx % 64;
        (self.bits[word] & (1u64 << bit)) != 0
    }

    /// Marks tiles intersecting `r` (screen coordinates). Empty, inverted, or
    /// fully-outside rectangles are ignored.
    pub fn add_dirty(&mut self, r: Rect) {
        if r.is_empty() || self.cols == 0 || self.rows == 0 {
            return;
        }
        // Intersect with effective window bounds.
        let left = i64::from(r.left).max(self.eff_left);
        let top = i64::from(r.top).max(self.eff_top);
        let right = i64::from(r.right).min(self.eff_right);
        let bottom = i64::from(r.bottom).min(self.eff_bottom);
        if right <= left || bottom <= top {
            return;
        }
        // Convert to tile coordinates relative to window origin.
        let col_start = ((left - self.eff_left) / TILE_I64) as u32;
        let row_start = ((top - self.eff_top) / TILE_I64) as u32;
        // right/bottom are exclusive; the last pixel is right-1/bottom-1.
        let col_end = (((right - 1 - self.eff_left) / TILE_I64) as u32).min(self.cols - 1);
        let row_end = (((bottom - 1 - self.eff_top) / TILE_I64) as u32).min(self.rows - 1);

        for row in row_start..=row_end {
            for col in col_start..=col_end {
                self.mark(col, row);
            }
        }
    }

    /// Marks both the destination and the source area of a move. The source area
    /// has the same size as `dst` and starts at (`src_x`, `src_y`).
    pub fn add_move(&mut self, m: MoveRect) {
        if m.dst.is_empty() {
            return;
        }
        self.add_dirty(m.dst);
        let w = m.dst.width_i64();
        let h = m.dst.height_i64();
        let src_left = i64::from(m.src_x);
        let src_top = i64::from(m.src_y);
        let src_right = src_left + w;
        let src_bottom = src_top + h;
        // Clamp to i32 range for Rect construction; if out of range it's outside any window.
        let src = rect_from_i64(src_left, src_top, src_right, src_bottom);
        if let Some(src) = src {
            self.add_dirty(src);
        }
    }

    /// Number of marked tiles.
    pub fn len(&self) -> usize {
        self.marked
    }

    /// Returns true if no tiles are marked.
    pub fn is_empty(&self) -> bool {
        self.marked == 0
    }

    /// Clears all marked tiles.
    pub fn clear(&mut self) {
        self.bits.fill(0);
        self.marked = 0;
    }

    /// Iterates over marked tiles as `(col, row)` in row-major order, without duplicates.
    pub fn iter(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        let cols = self.cols;
        let rows = self.rows;
        (0..rows).flat_map(move |row| {
            (0..cols).filter_map(move |col| {
                if self.is_marked(col, row) {
                    Some((col, row))
                } else {
                    None
                }
            })
        })
    }

    /// Returns the screen-coordinate rectangle for tile `(col, row)`, clipped to the window.
    /// The last column/row may be partial. Returns an empty rect if out of bounds.
    pub fn tile_rect(&self, col: u32, row: u32) -> Rect {
        if col >= self.cols || row >= self.rows {
            return Rect {
                left: self.window.left,
                top: self.window.top,
                right: self.window.left,
                bottom: self.window.top,
            };
        }
        let left = self.eff_left + i64::from(col) * TILE_I64;
        let top = self.eff_top + i64::from(row) * TILE_I64;
        let right = (left + TILE_I64).min(i64::from(self.window.right));
        let bottom = (top + TILE_I64).min(i64::from(self.window.bottom));
        // Also clamp to eff bounds (in case window is smaller than grid extent - shouldn't happen)
        let right = right.min(self.eff_right).max(left);
        let bottom = bottom.min(self.eff_bottom).max(top);
        Rect {
            left: clamp_i32(left),
            top: clamp_i32(top),
            right: clamp_i32(right),
            bottom: clamp_i32(bottom),
        }
    }

    /// Merges changed tiles into non-overlapping rectangles covering exactly the
    /// changed tiles. Produces horizontal runs per row, then vertically merges
    /// runs with identical column span. Returned rects are in screen coordinates
    /// and clipped to the window.
    pub fn regions(&self) -> Vec<Rect> {
        let mut runs: Vec<Run> = Vec::new();
        // Collect horizontal runs per row.
        for row in 0..self.rows {
            let mut col = 0u32;
            while col < self.cols {
                if !self.is_marked(col, row) {
                    col += 1;
                    continue;
                }
                let start = col;
                while col < self.cols && self.is_marked(col, row) {
                    col += 1;
                }
                let end = col; // exclusive
                runs.push(Run {
                    row_start: row,
                    row_end: row + 1,
                    col_start: start,
                    col_end: end,
                });
            }
        }
        // Vertical merge: merge adjacent (in row order) runs with identical col span.
        if runs.is_empty() {
            return Vec::new();
        }
        let mut merged: Vec<Run> = Vec::with_capacity(runs.len());
        for run in runs {
            if let Some(last) = merged.last_mut() {
                if last.col_start == run.col_start
                    && last.col_end == run.col_end
                    && last.row_end == run.row_start
                {
                    last.row_end = run.row_end;
                    continue;
                }
            }
            merged.push(run);
        }
        merged
            .into_iter()
            .map(|run| self.run_rect(&run))
            .collect()
    }

    fn run_rect(&self, run: &Run) -> Rect {
        let left = self.eff_left + i64::from(run.col_start) * TILE_I64;
        let top = self.eff_top + i64::from(run.row_start) * TILE_I64;
        let right = (self.eff_left + i64::from(run.col_end) * TILE_I64)
            .min(i64::from(self.window.right))
            .min(self.eff_right);
        let bottom = (self.eff_top + i64::from(run.row_end) * TILE_I64)
            .min(i64::from(self.window.bottom))
            .min(self.eff_bottom);
        Rect {
            left: clamp_i32(left),
            top: clamp_i32(top),
            right: clamp_i32(right.max(left)),
            bottom: clamp_i32(bottom.max(top)),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Run {
    row_start: u32,
    row_end: u32, // exclusive
    col_start: u32,
    col_end: u32, // exclusive
}

fn clamp_i32(v: i64) -> i32 {
    if v > i64::from(i32::MAX) {
        i32::MAX
    } else if v < i64::from(i32::MIN) {
        i32::MIN
    } else {
        v as i32
    }
}

fn rect_from_i64(left: i64, top: i64, right: i64, bottom: i64) -> Option<Rect> {
    // If the rect is entirely outside i32 representable space in a way that can't map,
    // clamp conservatively. But we need to be careful not to create an inverted rect.
    // A rect that extends beyond i32 is possible in theory but src coords come from i32.
    // src_left/src_top are i32-derived; right/bottom are src + w/h which can overflow i32.
    // We clamp to i32 range.
    let left = clamp_i64_to_i32_range(left);
    let top = clamp_i64_to_i32_range(top);
    let right = clamp_i64_to_i32_range(right);
    let bottom = clamp_i64_to_i32_range(bottom);
    if right <= left || bottom <= top {
        return None;
    }
    Some(Rect {
        left: left as i32,
        top: top as i32,
        right: right as i32,
        bottom: bottom as i32,
    })
}

fn clamp_i64_to_i32_range(v: i64) -> i64 {
    v.max(i64::from(i32::MIN)).min(i64::from(i32::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect { left, top, right, bottom }
    }

    #[test]
    fn empty_inverted_outside_ignored() {
        let mut ts = TileSet::new(r(0, 0, 100, 100));
        ts.add_dirty(r(0, 0, 0, 0)); // empty
        ts.add_dirty(r(10, 10, 5, 20)); // inverted
        ts.add_dirty(r(-50, -50, 0, 0)); // touches outside only (touches edge but half-open excludes)
        ts.add_dirty(r(200, 200, 300, 300)); // fully outside
        assert!(ts.is_empty());
        assert_eq!(ts.len(), 0);
        assert_eq!(ts.iter().count(), 0);
        assert!(ts.regions().is_empty());
    }

    #[test]
    fn zero_negative_window() {
        let mut ts = TileSet::new(r(10, 10, 10, 10));
        assert!(ts.is_empty());
        ts.add_dirty(r(0, 0, 100, 100));
        assert!(ts.is_empty());

        let mut ts2 = TileSet::new(r(10, 10, 5, 20));
        ts2.add_dirty(r(0, 0, 100, 100));
        assert!(ts2.is_empty());
        assert!(ts2.regions().is_empty());
    }

    #[test]
    fn single_pixel_marks_one_tile() {
        let mut ts = TileSet::new(r(0, 0, 64, 64));
        ts.add_dirty(r(10, 10, 11, 11));
        assert_eq!(ts.len(), 1);
        let tiles: Vec<_> = ts.iter().collect();
        assert_eq!(tiles, vec![(0, 0)]);
        assert_eq!(ts.tile_rect(0, 0), r(0, 0, 32, 32));
    }

    #[test]
    fn dirty_spans_multiple_tiles() {
        let mut ts = TileSet::new(r(0, 0, 64, 64));
        // covers tile (0,0),(1,0),(0,1),(1,1)
        ts.add_dirty(r(10, 10, 40, 40));
        assert_eq!(ts.len(), 4);
        let tiles: Vec<_> = ts.iter().collect();
        assert_eq!(tiles, vec![(0, 0), (1, 0), (0, 1), (1, 1)]);
    }

    #[test]
    fn negative_window_coords() {
        // Window on a monitor to the left/above primary
        let win = r(-100, -200, -36, -136); // 64x64 window
        let mut ts = TileSet::new(win);
        ts.add_dirty(r(-90, -190, -89, -189)); // top-left pixel of window
        assert_eq!(ts.len(), 1);
        assert_eq!(ts.iter().next(), Some((0, 0)));
        assert_eq!(ts.tile_rect(0, 0), r(-100, -200, -68, -168));

        // Dirty rect partially outside window
        ts.clear();
        ts.add_dirty(r(-200, -300, -80, -180)); // overlaps top-left area
        let tiles: Vec<_> = ts.iter().collect();
        assert!(tiles.contains(&(0, 0)));
        // Should not include tiles outside window
        for (c, row) in &tiles {
            let tr = ts.tile_rect(*c, *row);
            assert!(!tr.is_empty());
        }
    }

    #[test]
    fn partial_edge_tiles() {
        // Window 50x50 => tiles are 2x2 grid but last col/row partial (18px)
        let win = r(0, 0, 50, 50);
        let mut ts = TileSet::new(win);
        ts.add_dirty(r(40, 40, 50, 50)); // bottom-right corner
        assert_eq!(ts.len(), 1);
        assert_eq!(ts.iter().next(), Some((1, 1)));
        assert_eq!(ts.tile_rect(1, 1), r(32, 32, 50, 50));
        assert_eq!(ts.tile_rect(0, 0), r(0, 0, 32, 32));
        assert_eq!(ts.tile_rect(1, 0), r(32, 0, 50, 32));
        assert_eq!(ts.tile_rect(0, 1), r(0, 32, 32, 50));
    }

    #[test]
    fn add_move_marks_src_and_dst() {
        let win = r(0, 0, 200, 200);
        let mut ts = TileSet::new(win);
        // Move a 32x32 block from (0,0) to (64,64)
        ts.add_move(MoveRect {
            src_x: 0,
            src_y: 0,
            dst: r(64, 64, 96, 96),
        });
        let tiles: Vec<_> = ts.iter().collect();
        assert!(tiles.contains(&(0, 0))); // src
        assert!(tiles.contains(&(2, 2))); // dst
        assert_eq!(ts.len(), 2);
    }

    #[test]
    fn add_move_empty_dst_ignored() {
        let mut ts = TileSet::new(r(0, 0, 100, 100));
        ts.add_move(MoveRect {
            src_x: 0,
            src_y: 0,
            dst: r(10, 10, 10, 10),
        });
        assert!(ts.is_empty());
    }

    #[test]
    fn regions_merge_horizontal_and_vertical() {
        let win = r(0, 0, 128, 128); // 4x4 tiles
        let mut ts = TileSet::new(win);
        // Mark a 2x2 block of tiles at (1,1),(2,1),(1,2),(2,2)
        ts.add_dirty(r(32, 32, 96, 96));
        let regions = ts.regions();
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0], r(32, 32, 96, 96));
    }

    #[test]
    fn regions_disjoint() {
        let win = r(0, 0, 128, 64); // 4x2 tiles
        let mut ts = TileSet::new(win);
        ts.add_dirty(r(0, 0, 32, 32)); // (0,0)
        ts.add_dirty(r(96, 0, 128, 32)); // (3,0)
        let regions = ts.regions();
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0], r(0, 0, 32, 32));
        assert_eq!(regions[1], r(96, 0, 128, 32));
    }

    #[test]
    fn regions_no_overlap_and_cover_exactly() {
        let win = r(0, 0, 160, 96); // 5x3 tiles
        let mut ts = TileSet::new(win);
        // Mark some pattern
        for &(c, row) in &[(0, 0), (1, 0), (2, 0), (1, 1), (2, 1), (4, 2)] {
            ts.add_dirty(tile_pixel(win, c, row));
        }
        let regions = ts.regions();
        assert_regions_cover_exactly(&ts, &regions);
    }

    #[test]
    fn clear_resets() {
        let mut ts = TileSet::new(r(0, 0, 64, 64));
        ts.add_dirty(r(0, 0, 64, 64));
        assert!(!ts.is_empty());
        ts.clear();
        assert!(ts.is_empty());
        assert_eq!(ts.len(), 0);
        assert_eq!(ts.iter().count(), 0);
    }

    #[test]
    fn extreme_i32_no_panic() {
        // Absurd window - should not allocate gigabytes
        let win = r(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
        let mut ts = TileSet::new(win);
        // Just exercise it; grid is capped
        ts.add_dirty(r(i32::MIN, i32::MIN, i32::MIN + 100, i32::MIN + 100));
        assert!(!ts.is_empty());
        let _ = ts.len();
        let _ = ts.regions();
        let _ = ts.iter().take(10).collect::<Vec<_>>();

        let win2 = r(i32::MAX - 10, i32::MAX - 10, i32::MAX, i32::MAX);
        let mut ts2 = TileSet::new(win2);
        ts2.add_dirty(r(i32::MAX - 5, i32::MAX - 5, i32::MAX, i32::MAX));
        let _ = ts2.regions();

        // Move with extreme coords
        let mut ts3 = TileSet::new(r(0, 0, 100, 100));
        ts3.add_move(MoveRect {
            src_x: i32::MAX,
            src_y: i32::MAX,
            dst: r(0, 0, 32, 32),
        });
        assert!(!ts3.is_empty());
    }

    #[test]
    fn out_of_bounds_tile_rect() {
        let ts = TileSet::new(r(0, 0, 32, 32));
        let tr = ts.tile_rect(5, 5);
        assert!(tr.is_empty());
    }

    // --- helpers for property/randomized tests ---

    fn tile_pixel(win: Rect, col: u32, row: u32) -> Rect {
        let left = win.left + (col as i32) * (TILE as i32);
        let top = win.top + (row as i32) * (TILE as i32);
        r(left, top, left + 1, top + 1)
    }

    fn assert_regions_cover_exactly(ts: &TileSet, regions: &[Rect]) {
        // Collect tiles covered by regions
        let mut covered: Vec<(u32, u32)> = Vec::new();
        for (ri, reg) in regions.iter().enumerate() {
            assert!(!reg.is_empty(), "region {} is empty", ri);
            // Region must be tile-aligned to grid in this implementation's terms?
            // Actually regions are merged tile rects; they should cover whole tiles exactly.
            // Check each tile in the tileset: it's inside some region iff marked.
            let _ = reg;
        }
        // Check no overlap between regions and that they cover exactly marked tiles.
        for row in 0..ts.rows {
            for col in 0..ts.cols {
                let tr = ts.tile_rect(col, row);
                if tr.is_empty() {
                    continue;
                }
                let center_x = tr.left;
                let center_y = tr.top;
                let mut count = 0usize;
                for reg in regions {
                    if center_x >= reg.left && center_x < reg.right && center_y >= reg.top && center_y < reg.bottom {
                        // Ensure the whole tile is inside this region
                        assert!(tr.left >= reg.left && tr.top >= reg.top && tr.right <= reg.right && tr.bottom <= reg.bottom,
                            "tile ({},{}) partially in region {:?}", col, row, reg);
                        count += 1;
                        covered.push((col, row));
                    }
                }
                if ts.is_marked(col, row) {
                    assert_eq!(count, 1, "marked tile ({},{}) covered {} times", col, row, count);
                } else {
                    assert_eq!(count, 0, "unmarked tile ({},{}) covered {} times", col, row, count);
                }
            }
        }
        // Also ensure regions don't cover anything outside marked tiles (covered list length matches)
        let marked: Vec<_> = ts.iter().collect();
        assert_eq!(covered.len(), marked.len(), "covered count mismatch");
        // No overlap: covered has no duplicates
        let mut cov2 = covered.clone();
        cov2.sort();
        cov2.dedup();
        assert_eq!(cov2.len(), covered.len(), "overlapping coverage");
    }

    // Tiny xorshift64 PRNG (no crates)
    struct Rng(u64);
    impl Rng {
        fn new(seed: u64) -> Self {
            Self(if seed == 0 { 0x9e3779b97f4a7c15 } else { seed })
        }
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn next_u32(&mut self) -> u32 {
            self.next_u64() as u32
        }
        fn gen_range_i32(&mut self, lo: i32, hi: i32) -> i32 {
            // inclusive lo, inclusive hi
            if lo >= hi {
                return lo;
            }
            let span = (hi as i64 - lo as i64 + 1) as u64;
            let v = self.next_u64() % span;
            (lo as i64 + v as i64) as i32
        }
        fn gen_bool(&mut self) -> bool {
            self.next_u32() & 1 == 0
        }
    }

    fn brute_force_dirty(window: Rect, dirty: &[Rect]) -> Vec<(u32, u32)> {
        if window.is_empty() {
            return Vec::new();
        }
        let w = (i64::from(window.right) - i64::from(window.left)).min(MAX_SIDE_I64);
        let h = (i64::from(window.bottom) - i64::from(window.top)).min(MAX_SIDE_I64);
        if w <= 0 || h <= 0 {
            return Vec::new();
        }
        let cols = ((w + TILE_I64 - 1) / TILE_I64) as u32;
        let rows = ((h + TILE_I64 - 1) / TILE_I64) as u32;
        let eff_win = window_clamped(window, w, h);
        let mut out = Vec::new();
        for row in 0..rows {
            for col in 0..cols {
                let tl = i64::from(window.left) + i64::from(col) * TILE_I64;
                let tt = i64::from(window.top) + i64::from(row) * TILE_I64;
                let tr = (tl + TILE_I64)
                    .min(i64::from(window.left) + w)
                    .min(i64::from(window.right));
                let tb = (tt + TILE_I64)
                    .min(i64::from(window.top) + h)
                    .min(i64::from(window.bottom));
                if tr <= tl || tb <= tt {
                    continue;
                }
                let tile = Rect {
                    left: tl as i32,
                    top: tt as i32,
                    right: tr as i32,
                    bottom: tb as i32,
                };
                let mut hit = false;
                for &d in dirty {
                    if let Some(id) = intersect_rects(d, eff_win) {
                        if intersects(tile, id) {
                            hit = true;
                            break;
                        }
                    }
                }
                if hit {
                    out.push((col, row));
                }
            }
        }
        out
    }

    fn window_clamped(window: Rect, w: i64, h: i64) -> Rect {
        Rect {
            left: window.left,
            top: window.top,
            right: clamp_i32(i64::from(window.left) + w),
            bottom: clamp_i32(i64::from(window.top) + h),
        }
    }

    fn intersect_rects(a: Rect, b: Rect) -> Option<Rect> {
        let left = a.left.max(b.left);
        let top = a.top.max(b.top);
        let right = a.right.min(b.right);
        let bottom = a.bottom.min(b.bottom);
        if right <= left || bottom <= top {
            None
        } else {
            Some(Rect { left, top, right, bottom })
        }
    }

    fn intersects(a: Rect, b: Rect) -> bool {
        intersect_rects(a, b).is_some()
    }

    #[test]
    fn randomized_property_vs_bruteforce() {
        let mut rng = Rng::new(0xC0FFEE);
        for case in 0..200 {
            // Generate a window
            let (win_left, win_top, win_w, win_h) = if case % 10 == 0 {
                // negative coords sometimes
                (
                    rng.gen_range_i32(-500, 500),
                    rng.gen_range_i32(-500, 500),
                    rng.gen_range_i32(0, 200),
                    rng.gen_range_i32(0, 200),
                )
            } else {
                (
                    rng.gen_range_i32(-100, 100),
                    rng.gen_range_i32(-100, 100),
                    rng.gen_range_i32(1, 200),
                    rng.gen_range_i32(1, 200),
                )
            };
            let win = r(win_left, win_top, win_left + win_w, win_top + win_h);
            let mut ts = TileSet::new(win);
            let mut dirty_rects: Vec<Rect> = Vec::new();

            let nops = rng.gen_range_i32(0, 30) as usize;
            for _ in 0..nops {
                if rng.gen_bool() {
                    // dirty rect
                    let x1 = rng.gen_range_i32(win_left - 50, win_left + win_w + 50);
                    let y1 = rng.gen_range_i32(win_top - 50, win_top + win_h + 50);
                    let x2 = x1 + rng.gen_range_i32(-20, 120);
                    let y2 = y1 + rng.gen_range_i32(-20, 120);
                    let dr = r(x1, y1, x2, y2);
                    ts.add_dirty(dr);
                    dirty_rects.push(dr);
                } else {
                    // move
                    let dx1 = rng.gen_range_i32(win_left - 50, win_left + win_w + 50);
                    let dy1 = rng.gen_range_i32(win_top - 50, win_top + win_h + 50);
                    let dx2 = dx1 + rng.gen_range_i32(0, 80);
                    let dy2 = dy1 + rng.gen_range_i32(0, 80);
                    let dst = r(dx1, dy1, dx2, dy2);
                    let sx = rng.gen_range_i32(win_left - 50, win_left + win_w + 50);
                    let sy = rng.gen_range_i32(win_top - 50, win_top + win_h + 50);
                    ts.add_move(MoveRect { src_x: sx, src_y: sy, dst });
                    if !dst.is_empty() {
                        dirty_rects.push(dst);
                        let w = dst.right as i64 - dst.left as i64;
                        let h = dst.bottom as i64 - dst.top as i64;
                        // source rect
                        let src_left = sx as i64;
                        let src_top = sy as i64;
                        let src_right = src_left + w;
                        let src_bottom = src_top + h;
                        // clamp to i32 like implementation
                        let sl = src_left.max(i32::MIN as i64).min(i32::MAX as i64) as i32;
                        let st = src_top.max(i32::MIN as i64).min(i32::MAX as i64) as i32;
                        let sr = src_right.max(i32::MIN as i64).min(i32::MAX as i64) as i32;
                        let sb = src_bottom.max(i32::MIN as i64).min(i32::MAX as i64) as i32;
                        let src = r(sl, st, sr, sb);
                        if !src.is_empty() {
                            dirty_rects.push(src);
                        }
                    }
                }
            }

            let expected = brute_force_dirty(win, &dirty_rects);
            let got: Vec<_> = ts.iter().collect();
            assert_eq!(got, expected, "case {} window={:?} dirty={:?}", case, win, dirty_rects);

            // regions property
            let regions = ts.regions();
            assert_regions_cover_exactly(&ts, &regions);
        }
    }

    #[test]
    fn randomized_regions_only() {
        // More focused random test for regions merging
        let mut rng = Rng::new(0xDEADBEEF);
        for _ in 0..100 {
            let w = rng.gen_range_i32(1, 256);
            let h = rng.gen_range_i32(1, 256);
            let ox = rng.gen_range_i32(-100, 100);
            let oy = rng.gen_range_i32(-100, 100);
            let win = r(ox, oy, ox + w, oy + h);
            let mut ts = TileSet::new(win);
            let n = rng.gen_range_i32(0, 40) as usize;
            for _ in 0..n {
                let x1 = rng.gen_range_i32(ox - 20, ox + w + 20);
                let y1 = rng.gen_range_i32(oy - 20, oy + h + 20);
                let x2 = x1 + rng.gen_range_i32(-10, 80);
                let y2 = y1 + rng.gen_range_i32(-10, 80);
                ts.add_dirty(r(x1, y1, x2, y2));
            }
            let regions = ts.regions();
            assert_regions_cover_exactly(&ts, &regions);
            // Also verify regions are non-overlapping by checking pairwise
            for i in 0..regions.len() {
                for j in (i + 1)..regions.len() {
                    assert!(intersect_rects(regions[i], regions[j]).is_none(),
                        "regions overlap: {:?} {:?}", regions[i], regions[j]);
                }
            }
        }
    }

    #[test]
    fn regions_empty() {
        let ts = TileSet::new(r(0, 0, 100, 100));
        assert!(ts.regions().is_empty());
    }

    #[test]
    fn tile_rect_clipped_to_window() {
        let win = r(10, 20, 45, 55); // 35x35
        let ts = TileSet::new(win);
        // 2x2 tiles
        assert_eq!(ts.tile_rect(0, 0), r(10, 20, 42, 52));
        assert_eq!(ts.tile_rect(1, 0), r(42, 20, 45, 52));
        assert_eq!(ts.tile_rect(0, 1), r(10, 52, 42, 55));
        assert_eq!(ts.tile_rect(1, 1), r(42, 52, 45, 55));
    }
}
