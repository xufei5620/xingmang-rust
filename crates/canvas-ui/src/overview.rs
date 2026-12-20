//! Software overview for the canvas. Coordinates are already in screen pixels.
//! BGRA on output, with no extra pass to convert or premultiply the image.
use super::groups::{DISABLED, GroupLayers, LOCK, Mark};
use xingmang_canvas_core::COLORS;
type Pixel = [u8; 4];

const fn color(rgb: u32) -> Pixel {
    [rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8, 255]
}

const BACKGROUND: Pixel = color(0x101620);
const GRID: Pixel = color(0x242f40);
const WIRE: Pixel = color(0x485e79);
const GOLD: Pixel = color(0xffcf65);
// The stress scene cycles through these four kinds.
const FILLS: [Pixel; 4] = [
    color(0x385b92),
    color(0x88633f),
    color(0x296e71),
    color(0x634f8c),
];
const SURFACES: [Pixel; 4] = [
    color(0x1c2c44),
    color(0x352c27),
    color(0x173337),
    color(0x2c2741),
];

// A small coverage ramp avoids blending every crossing repeatedly. Where two
// segments meet, retain the brighter sample to avoid seams and bright knots.
const INK: [Pixel; 17] = {
    let mut values = [BACKGROUND; 17];
    let mut i = 0;
    while i <= 16 {
        let mut ch = 0;
        while ch < 3 {
            values[i][ch] = BACKGROUND[ch] + ((WIRE[ch] - BACKGROUND[ch]) as usize * i / 16) as u8;
            ch += 1;
        }
        i += 1;
    }
    values
};

struct Image {
    width: usize,
    height: usize,
    pixels: Vec<Pixel>,
}

impl Image {
    fn rect(&mut self, x: i32, y: i32, right: i32, bottom: i32, ink: Pixel) {
        let left = x.max(0) as usize;
        let right = (right.max(0) as usize).min(self.width);
        if left >= right {
            return;
        }
        for row in y.max(0) as usize..(bottom.max(0) as usize).min(self.height) {
            let base = row * self.width;
            self.pixels[base + left..base + right].fill(ink);
        }
    }

    fn ink(&mut self, index: usize, coverage: usize) {
        let sample = INK[coverage];
        if sample[0] > self.pixels[index][0] {
            self.pixels[index] = sample;
        }
    }

    // Clip the major axis before stepping. The minor-axis sample and its
    // neighbour are bounds checked independently, even on vertical lines.
    fn stroke<const VERTICAL: bool>(&mut self, mut a: f32, mut b: f32, mut c: f32, mut d: f32) {
        if a > c {
            (a, b, c, d) = (c, d, a, b);
        }
        let (cols, rows, step, stride) = if VERTICAL {
            (self.height, self.width, self.width, 1)
        } else {
            (self.width, self.height, 1, self.width)
        };
        if b.max(d) < 0.0 || b.min(d) >= rows as f32 {
            return;
        }
        // Clip to the minor axis first. A link can brush a corner without
        // passing through the centre of any column in the viewport.
        let limit = (rows as f32).next_down();
        if b < 0.0 || b > limit {
            let clipped = b.clamp(0.0, limit);
            a += (c - a) * ((clipped - b) / (d - b));
            b = clipped;
        }
        if d < 0.0 || d > limit {
            let clipped = d.clamp(0.0, limit);
            c = a + (c - a) * ((clipped - b) / (d - b));
            d = clipped;
        }
        if c < 0.0 || a >= cols as f32 || !a.is_finite() || !c.is_finite() || c < a {
            return;
        }
        let first = a as usize;
        let last = (c as usize).min(cols - 1);
        if first == last {
            let row = ((b + d) * 0.5) as usize;
            self.pixels[first * step + row.min(rows - 1) * stride] = WIRE;
            return;
        }
        let slope = (d - b) / (c - a);
        for col in first..=last {
            let y = b + ((col as f32 + 0.5).clamp(a, c) - a) * slope;
            if !(0.0..rows as f32).contains(&y) {
                continue;
            }
            let row = y as usize;
            let index = col * step + row * stride;
            let offset = ((y - row as f32) * 16.0 + 0.5) as usize;
            self.ink(index, 16 - offset.abs_diff(8));
            if offset < 8 && row > 0 {
                self.ink(index - stride, 8 - offset);
            } else if offset > 8 && row + 1 < rows {
                self.ink(index + stride, offset - 8);
            }
        }
    }

    // On sub-card lengths one solid pixel keeps links readable. Both ends
    // are inside, so the whole monotone segment is inside as well.
    fn short_line(&mut self, a: [f32; 2], b: [f32; 2]) {
        let [x, y] = a.map(|v| v as i32);
        let [u, v] = b.map(|n| n as i32);
        let dx = (u - x).abs();
        let dy = -(v - y).abs();
        let sx = (u - x).signum() as isize;
        let sy = (v - y).signum() as isize * self.width as isize;
        let mut index = y as isize * self.width as isize + x as isize;
        let end = v as isize * self.width as isize + u as isize;
        let mut error = dx + dy;
        loop {
            self.pixels[index as usize] = color(0x384b64);
            if index == end {
                return;
            }
            let twice = error * 2;
            if twice >= dy {
                error += dy;
                index += sx;
            }
            if twice <= dx {
                error += dx;
                index += sy;
            }
        }
    }

    fn line(&mut self, [x, y]: [f32; 2], [u, v]: [f32; 2]) {
        if (u - x).abs() >= (v - y).abs() {
            self.stroke::<false>(x, y, u, v);
        } else {
            self.stroke::<true>(y, x, v, u);
        }
    }

    fn wire(&mut self, [x, y, u, v]: [f32; 4], zoom: f32) {
        if ![x, y, u, v].iter().all(|n| n.is_finite()) {
            return;
        }
        let (dx, dy) = (u - x, v - y);
        let bend = dx.abs().min(dy.abs());
        let short = zoom < 0.16
            && dx.abs().max(dy.abs()) < 34.0
            && x.min(u) >= 0.0
            && x.max(u) < self.width as f32
            && y.min(v) >= 0.0
            && y.max(v) < self.height as f32;
        if short {
            if bend < 5.0 {
                self.short_line([x, y], [u, v]);
            } else {
                // Cubic evaluated at one and two thirds, symmetric in the midpoint.
                let a = [x + dx * (10.0 / 27.0), y + dy * (7.0 / 27.0)];
                let b = [u - dx * (10.0 / 27.0), v - dy * (7.0 / 27.0)];
                self.short_line([x, y], a);
                self.short_line(a, b);
                self.short_line(b, [u, v]);
            }
            return;
        }
        // For midpoint control points the maximum deviation from the chord
        // is at most 0.145 times the shorter projected extent.
        if bend < 4.0 {
            self.line([x, y], [u, v]);
            return;
        }
        let count = (bend.sqrt().ceil() as usize).clamp(3, 48);
        let mut prev = [x, y];
        for i in 1..count {
            let t = i as f32 / count as f32;
            let sy = t * t * (3.0 - 2.0 * t);
            let sx = 1.5 * t - 0.5 * sy;
            let next = [x + dx * sx, y + dy * sy];
            self.line(prev, next);
            prev = next;
        }
        self.line(prev, [u, v]);
    }

    fn node(&mut self, [x, y, w, h]: [f32; 4], id: usize, selected: bool, zoom: f32, mark: Mark) {
        if ![x, y, w, h].iter().all(|n| n.is_finite())
            || w <= 0.0
            || h <= 0.0
            || x + w <= 0.0
            || y + h <= 0.0
            || x >= self.width as f32
            || y >= self.height as f32
        {
            return;
        }
        // Round before clipping so a partially visible card has no spurious
        // border at the viewport edge. Keep even a subpixel sliver visible.
        let snap = |v: f32| (v.round() as i32).clamp(-0x1000_0000, 0x1000_0000);
        let left = snap(x).min(self.width as i32 - 1);
        let top = snap(y).min(self.height as i32 - 1);
        let right = snap(x + w).max(left + 1).max(1);
        let bottom = snap(y + h).max(top + 1).max(1);
        let (width, height) = (right - left, bottom - top);
        let group = id % 4;
        let accent = color(mark.accent(COLORS[group]));
        let (fill, surface) = (FILLS[group], SURFACES[group]);
        if selected {
            self.rect(left - 2, top - 2, right + 2, bottom + 2, GOLD);
            self.rect(left - 1, top - 1, right + 1, bottom + 1, BACKGROUND);
        }
        if h < 2.0 || w < 4.0 {
            self.rect(left, top, right, bottom, accent);
        } else if mark.title {
            self.rect(left, top, right, bottom, color(0x20434c));
            self.rect(left, top, right, top + 1, accent);
            if height >= 6 {
                let y = top + height / 2;
                self.rect(left + 2, y, left + width / 2, y + 1, accent);
            }
        } else if h < 10.0 || w < 17.0 {
            self.rect(left, top + 1, right, bottom, fill);
            self.rect(left, top, right, top + 1, accent);
        } else {
            self.rect(left, top + 1, right, bottom - 1, fill);
            self.rect(left + 1, top, right - 1, bottom, fill);
            self.rect(left + 1, top + 1, right - 1, bottom - 1, surface);
            let pad = (height / 6).clamp(2, 5);
            let size = (height / 5).clamp(2, 6);
            let icon = left + pad;
            let title = top + pad;
            let middle = title + size / 2;
            self.rect(icon, title, icon + size, title + size, accent);
            self.rect(
                icon + size + 2,
                middle,
                left + width * 2 / 3,
                middle + 1,
                accent,
            );
            let body = top + height * 3 / 5;
            self.rect(icon, body, right - pad, body + 1, fill);
            if zoom >= 0.2 && height >= 15 {
                self.rect(icon, body + 3, left + width / 2, body + 4, fill);
            }
        }
        if width >= 5 && height >= 3 {
            if mark.locked {
                self.rect(right - 2, top, right, bottom, color(LOCK));
            }
            if mark.disabled {
                self.rect(left, top, left + 2, bottom, color(DISABLED));
            }
        }
    }
}

/// Only grouped boards need a clear background for live quads underneath.
/// The flat overview stays a single opaque texture.
pub(super) fn render(
    [width, height]: [u32; 2],
    zoom: f32,
    boxes: &[[f32; 4]],
    ids: &[usize],
    wires: &[[f32; 4]],
    selected: Option<usize>,
    groups: &GroupLayers,
) -> Vec<u8> {
    let (width, height) = (width as usize, height as usize);
    if width == 0 || height == 0 || width > i32::MAX as usize || height > i32::MAX as usize {
        return Vec::new();
    }
    let Some(size) = width.checked_mul(height) else {
        return Vec::new();
    };
    let mut pixels = Vec::new();
    if pixels.try_reserve_exact(size).is_err() {
        return Vec::new();
    }
    pixels.resize(
        size,
        if groups.has_frames() {
            [0; 4]
        } else {
            BACKGROUND
        },
    );
    let mut image = Image {
        width,
        height,
        pixels,
    };
    for y in (12..height).step_by(24) {
        for x in (12..width).step_by(24) {
            image.pixels[y * width + x] = GRID;
        }
    }
    for &wire in wires {
        image.wire(wire, zoom);
    }
    let mut active = None;
    for (&bounds, &id) in boxes.iter().zip(ids) {
        if selected == Some(id) {
            active = Some((bounds, id));
        } else {
            image.node(bounds, id, false, zoom, groups.mark(id));
        }
    }
    if let Some((bounds, id)) = active {
        image.node(bounds, id, true, zoom, groups.mark(id));
    }
    image.pixels.into_flattened()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raster(
        width: u32,
        height: u32,
        zoom: f32,
        boxes: &[[f32; 4]],
        ids: &[usize],
        wires: &[[f32; 4]],
        selected: Option<usize>,
    ) -> Vec<u8> {
        render(
            [width, height],
            zoom,
            boxes,
            ids,
            wires,
            selected,
            &GroupLayers::default(),
        )
    }

    fn pixel(frame: &[u8], width: usize, x: usize, y: usize) -> Pixel {
        let at = (y * width + x) * 4;
        frame[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn frame_is_tight_opaque_bgra_with_faint_grid() {
        let frame = raster(32, 20, 0.01, &[], &[], &[], None);
        assert_eq!(frame.len(), 32 * 20 * 4);
        assert!(frame.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        assert_eq!(pixel(&frame, 32, 0, 0), [0x20, 0x16, 0x10, 255]);
        assert_eq!(pixel(&frame, 32, 12, 12), GRID);
        assert!(raster(0, 20, 0.01, &[], &[], &[], None).is_empty());
        assert!(raster(15, 0, 0.1, &[], &[], &[], None).is_empty());
    }

    #[test]
    fn wires_cross_opposite_edges_and_keep_points_without_wraparound() {
        let wires = [
            [12.0, 1.5, -5.0, 1.5],
            [2.5, -9.0, 2.5, 24.0],
            [4.2, 4.8, 4.2, 4.8],
            [7.9, 6.1, 7.9, 7.9],
            [8.0, -1.0, 8.0, 8.0],
            [-1.0, 8.0, 8.0, 8.0],
        ];
        let frame = raster(8, 8, 0.1, &[], &[], &wires, None);
        for y in 0..8 {
            for x in 0..8 {
                let hit = x == 2 || y == 1 || (x == 4 && y == 4) || (x == 7 && y >= 6);
                assert_eq!(pixel(&frame, 8, x, y) != BACKGROUND, hit, "{x}, {y}");
            }
        }
        let point = raster(1, 1, 0.4, &[], &[], &[[0.1, 0.3, 0.1, 0.3]], None);
        assert_eq!(point, WIRE);
    }

    #[test]
    fn corner_slivers_are_not_confused_with_near_misses() {
        let hit = raster(8, 8, 0.2, &[], &[], &[[-1.0, 1.25, 2.0, -1.75]], None);
        let miss = raster(8, 8, 0.2, &[], &[], &[[-2.0, 1.2, 0.2, -1.0]], None);
        assert_ne!(pixel(&hit, 8, 0, 0), BACKGROUND);
        assert!(miss.as_chunks::<4>().0.iter().all(|p| *p == BACKGROUND));
    }

    #[test]
    fn horizontal_handles_survive_zoom_and_clipping() {
        // At t = 1/4 this curve is at (23.75, 12.5), well off its chord.
        let wire = [0.0, 0.0, 80.0, 80.0];
        let frame = raster(32, 32, 0.4, &[], &[], &[wire], None);
        assert_ne!(pixel(&frame, 32, 23, 12), BACKGROUND);
        assert_eq!(pixel(&frame, 32, 23, 23), BACKGROUND);
    }

    #[test]
    fn group_colors_match_ids_and_selected_node_paints_last() {
        let boxes = [[3.0, 3.0, 3.0, 2.0], [0.0, 0.0, 8.0, 8.0]];
        let frame = raster(8, 8, 0.1, &boxes, &[7, 1], &[[0.0, 3.5, 8.0, 3.5]], Some(7));
        assert_eq!(pixel(&frame, 8, 3, 3), color(COLORS[3]));
        assert_eq!(pixel(&frame, 8, 1, 3), GOLD);
        assert_eq!(pixel(&frame, 8, 0, 0), color(COLORS[1]));
        let bounds = [[-0.9, -0.9, 1.0, 1.0], [7.9, 7.9, 1.0, 1.0]];
        let frame = raster(8, 8, 0.1, &bounds, &[4, 2], &[], None);
        assert_eq!(pixel(&frame, 8, 0, 0), color(COLORS[0]));
        assert_eq!(pixel(&frame, 8, 7, 7), color(COLORS[2]));
    }

    #[test]
    fn grouped_backdrop_reveals_live_frames_and_keeps_inherited_marks() {
        use crate::groups::GROUP;
        use xingmang_canvas_core::{Board, Kind, Node};

        let mut board = Board::blank();
        let mut title = Node::new(0., 0., 224., 48., "组", Kind::Prompt, 0);
        title.group_id = Some(7);
        let mut card = Node::new(0., 64., 224., 148., "卡片", Kind::Prompt, 0);
        card.parent_group = Some(7);
        board.nodes = vec![title, card];
        let mut groups = GroupLayers::default();
        let boxes = [[4., 4., 30., 8.], [4., 18., 30., 12.]];
        let draw = |layers: &GroupLayers| render([48, 48], 0.1, &boxes, &[0, 1], &[], None, layers);
        groups.update(&board);
        let frame = draw(&groups);
        assert_eq!(pixel(&frame, 48, 0, 0), [0; 4]);
        assert_eq!(pixel(&frame, 48, 12, 36), GRID);
        assert_eq!(pixel(&frame, 48, 10, 4), color(GROUP));
        assert_eq!(pixel(&frame, 48, 10, 6), color(0x20434c));
        board.nodes[0].locked = true;
        board.nodes[1].disabled = true;
        board.changed();
        groups.update(&board);
        let frame = draw(&groups);
        assert_eq!(pixel(&frame, 48, 33, 24), color(LOCK));
        assert_eq!(pixel(&frame, 48, 4, 24), color(DISABLED));
    }

    #[test]
    fn invalid_geometry_is_ignored() {
        let invalid = [[f32::NAN, 0.0, 2.0, 2.0], [1.0, f32::INFINITY, 3.0, 4.0]];
        let frame = raster(7, 5, 0.1, &invalid, &[0, 1], &invalid, Some(1));
        assert_eq!(frame, raster(7, 5, 0.1, &[], &[], &[], None));
    }
}
