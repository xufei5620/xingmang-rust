//! A crop is a half-open rectangle in display-oriented source pixels.
//! All gestures derive from their own starting rectangle, never a previous
//! rounded preview. Finishing a gesture has no effect on document history.
use xingmang_media::{CropRect, GridSplit, MAX_EDIT_EDGE, MediaError};

pub(crate) type Size = (u32, u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Aspect {
    Free,
    Original,
    Square,
    Wide,
    Tall,
    Custom(Size),
}
impl Aspect {
    fn ratio(self, source: Size) -> Option<Size> {
        match self {
            Self::Free => None,
            Self::Original => Some(source),
            Self::Square => Some((1, 1)),
            Self::Wide => Some((16, 9)),
            Self::Tall => Some((9, 16)),
            Self::Custom(size) => Some(size),
        }
    }
}
#[derive(Clone, Copy)]
enum Gesture {
    Move { start: [i32; 2], rect: CropRect },
    Resize { fixed: [i32; 2], side: [i32; 2] },
}

/// An entered output size is independent from the current source crop.
#[derive(Clone, Copy)]
pub(crate) enum Edit {
    Crop(CropRect, Size),
    Cell(GridSplit, usize),
}
impl Edit {
    pub(crate) fn apply(
        self,
        picture: &xingmang_media::Picture,
    ) -> Result<xingmang_media::Picture, MediaError> {
        match self {
            Self::Crop(rect, out) => picture.crop(rect, out),
            Self::Cell(grid, index) => picture
                .split_grid(grid, Some(index))?
                .pop()
                .ok_or(MediaError::InvalidGridCell),
        }
    }
}

pub(crate) struct Frame {
    pub source: Size,
    pub aspect: Aspect,
    pub rect: CropRect,
    pub grid: GridSplit,
    pub tile: Option<usize>,
    gesture: Option<Gesture>,
}

fn scaled(axis: u32, part: u32, total: u32) -> u32 {
    ((u64::from(axis) * u64::from(part) + u64::from(total) / 2) / u64::from(total))
        .clamp(1, u64::from(u32::MAX)) as u32
}

pub(crate) fn target(axis: usize, value: u32, ratio: Size) -> Size {
    if axis == 0 {
        (value, scaled(value, ratio.1, ratio.0))
    } else {
        (scaled(value, ratio.0, ratio.1), value)
    }
}

fn fit((w, h): Size, ratio: Size) -> Size {
    if u64::from(w) * u64::from(ratio.1) <= u64::from(h) * u64::from(ratio.0) {
        target(0, w, ratio)
    } else {
        target(1, h, ratio)
    }
}

fn near(value: i32, stops: [i32; 3], threshold: i32) -> i32 {
    let best = stops.into_iter().min_by_key(|n| (n - value).abs()).unwrap();
    if (best - value).abs() <= threshold {
        best
    } else {
        value
    }
}

impl Frame {
    pub fn new((width, height): Size) -> Self {
        Self {
            source: (width, height),
            aspect: Aspect::Free,
            rect: CropRect {
                x: 0,
                y: 0,
                width,
                height,
            },
            grid: GridSplit {
                rows: 2,
                columns: 2,
                padding: 0,
                gap: 0,
            },
            tile: None,
            gesture: None,
        }
    }

    pub fn set_aspect(&mut self, aspect: Aspect) -> bool {
        self.gesture = None;
        let Some(ratio) = aspect.ratio(self.source) else {
            self.aspect = aspect;
            return true;
        };
        if !(1..=MAX_EDIT_EDGE.max(self.source.0)).contains(&ratio.0)
            || !(1..=MAX_EDIT_EDGE.max(self.source.1)).contains(&ratio.1)
        {
            return false;
        }
        let (width, height) = fit(self.source, ratio);
        self.rect = CropRect {
            x: (self.source.0 - width) / 2,
            y: (self.source.1 - height) / 2,
            width,
            height,
        };
        self.aspect = aspect;
        true
    }

    pub fn output(&self) -> Size {
        let size = (self.rect.width, self.rect.height);
        if size.0.max(size.1) <= MAX_EDIT_EDGE {
            size
        } else {
            fit((MAX_EDIT_EDGE, MAX_EDIT_EDGE), size)
        }
    }

    pub fn current_tile(&self) -> Result<CropRect, MediaError> {
        let idx = self.tile.ok_or(MediaError::InvalidGridCell)?;
        self.grid
            .cells(self.source)?
            .get(idx)
            .copied()
            .ok_or(MediaError::InvalidGridCell)
    }

    pub fn stop(&mut self) {
        self.gesture = None;
    }

    /// Start on a corner, anywhere inside the crop, or start a fresh
    /// rectangle in the shaded area. Pressing a grid gutter selects nothing.
    pub fn begin(&mut self, at: [i32; 2], threshold: i32) {
        self.stop();
        let [x, y] = at;
        if self.tile.is_some() {
            if let Ok(boxes) = self.grid.cells(self.source)
                && let Some(i) = boxes.iter().position(|r| {
                    x >= r.x as i32
                        && y >= r.y as i32
                        && x < (r.x + r.width) as i32
                        && y < (r.y + r.height) as i32
                })
            {
                self.tile = Some(i);
            }
            return;
        }
        let r = self.rect;
        let (l, t, b, h) = (
            r.x as i32,
            r.y as i32,
            (r.x + r.width) as i32,
            (r.y + r.height) as i32,
        );
        let edge = |v: i32, start: i32, end: i32| {
            if (v - start).abs() <= threshold && (v - start).abs() <= (v - end).abs() {
                -1
            } else if (v - end).abs() <= threshold {
                1
            } else {
                0
            }
        };
        let side = [edge(x, l, b), edge(y, t, h)];
        self.gesture = Some(if side[0] != 0 && side[1] != 0 {
            Gesture::Resize {
                fixed: [
                    if side[0] < 0 { b } else { l },
                    if side[1] < 0 { h } else { t },
                ],
                side,
            }
        } else if x >= l && x <= b && y >= t && y <= h {
            Gesture::Move { start: at, rect: r }
        } else {
            Gesture::Resize {
                fixed: at,
                side: [0, 0],
            }
        });
    }

    pub fn drag_to(&mut self, at: [i32; 2], threshold: i32) -> bool {
        let Some(gesture) = self.gesture else {
            return false;
        };
        let (sw, sh) = (self.source.0 as i32, self.source.1 as i32);
        let p = [at[0].clamp(0, sw), at[1].clamp(0, sh)];
        let next = match gesture {
            Gesture::Move { start, rect } => {
                let step = |v: i32, span: i32| {
                    near(
                        v.clamp(0, span),
                        [0, span / 2, span],
                        threshold.min(span / 4),
                    ) as u32
                };
                CropRect {
                    x: step(rect.x as i32 + p[0] - start[0], sw - rect.width as i32),
                    y: step(rect.y as i32 + p[1] - start[1], sh - rect.height as i32),
                    ..rect
                }
            }
            Gesture::Resize { fixed, side } => {
                let endpoint = |max: i32, axis: usize| {
                    let base = fixed[axis];
                    let dir = if side[axis] != 0 {
                        side[axis]
                    } else if p[axis] < base || base == max {
                        -1
                    } else {
                        1
                    };
                    let available = if dir < 0 { base } else { max - base };
                    let v = near(p[axis], [0, max / 2, max], threshold.min(max / 8));
                    let extent = ((v - base) * dir).clamp(1, available.max(1));
                    (dir, extent as u32, available as u32)
                };
                let (dx, w, max_w) = endpoint(sw, 0);
                let (dy, h, max_h) = endpoint(sh, 1);
                if max_w == 0 || max_h == 0 {
                    return false;
                }
                let (width, height) = if let Some(ratio) = self.aspect.ratio(self.source) {
                    // Use the larger pointer component and then clip both
                    // dimensions together against the two available edges.
                    let proposed = if w * ratio.1 >= h * ratio.0 {
                        target(0, w, ratio)
                    } else {
                        target(1, h, ratio)
                    };
                    if proposed.0 > max_w || proposed.1 > max_h {
                        fit((max_w, max_h), ratio)
                    } else {
                        proposed
                    }
                } else {
                    (w, h)
                };
                CropRect {
                    x: fixed[0] as u32 - if dx < 0 { width } else { 0 },
                    y: fixed[1] as u32 - if dy < 0 { height } else { 0 },
                    width,
                    height,
                }
            }
        };
        if self.rect == next {
            return false;
        }
        self.rect = next;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crop_geometry_is_bounded_in_every_direction() {
        for size in [(1, 1), (2, 10), (127, 41), (8192, 1801)] {
            for aspect in [
                Aspect::Free,
                Aspect::Original,
                Aspect::Square,
                Aspect::Wide,
                Aspect::Tall,
            ] {
                for (x, y) in [
                    (0, 0),
                    (size.0, 0),
                    (size.0, size.1),
                    (0, size.1),
                    (size.0 / 2, size.1 / 2),
                ] {
                    let mut state = Frame::new(size);
                    assert!(state.set_aspect(aspect));
                    state.begin([x as i32, y as i32], 2);
                    for end in [[-10, -20], [0, 0], [120, 50], [25000, 25000], [2, 3]] {
                        state.drag_to(end, 5);
                        let r = state.rect;
                        assert!(r.width > 0 && r.height > 0);
                        assert!(r.x + r.width <= size.0 && r.y + r.height <= size.1);
                        let (w, h) = state.output();
                        assert!(
                            (1..=MAX_EDIT_EDGE).contains(&w) && (1..=MAX_EDIT_EDGE).contains(&h)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn corner_locks_and_center_snaps_are_based_on_initial_pixels() {
        let mut f = Frame::new((800, 600));
        f.set_aspect(Aspect::Custom((5, 3)));
        let saved = f.rect;
        assert!(!f.set_aspect(Aspect::Custom((0, 1))));
        assert_eq!(saved, f.rect);
        f.begin([0, 60], 5);
        f.drag_to([400, 300], 4);
        assert_eq!((f.rect.width, f.rect.height), (400, 240));
        let before = f.rect;
        f.drag_to([401, 299], 4);
        assert_eq!(before, f.rect);
        f.stop();
        f.begin([600, 420], 5);
        f.drag_to([402, 300], 4);
        assert_eq!((f.rect.x, f.rect.y), (200, 180));
        f.drag_to([0, 0], 4);
        assert_eq!((f.rect.x, f.rect.y), (0, 0));
        f.drag_to([600, 420], 4);
        assert_eq!(before, f.rect);
    }

    #[test]
    fn odd_grid_gutter_has_no_effect_on_selection() {
        let mut f = Frame::new((301, 203));
        f.tile = Some(0);
        f.grid.gap = 1;
        f.begin([258, 197], 2);
        assert_eq!(f.tile, Some(3));
        f.begin([150, 101], 2);
        assert_eq!(f.tile, Some(3));
        assert_eq!(f.current_tile().unwrap().x, 151);
    }
}
