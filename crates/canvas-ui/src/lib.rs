//! Native GPUI paint pass. The overview is a single BGRA image rasterized
//! in Rust. The selected card and its links stay live above the cached backdrop.
use xingmang_canvas_core::{Board, Kind, Node, PALETTES, Projection, View};
mod art;
mod groups;
mod overview;
use gpui::*;
use groups::{GroupLayers, Mark};
use std::{collections::HashMap, sync::Arc};

#[cfg(target_os = "windows")]
pub const FONT: &str = "Microsoft YaHei UI";
#[cfg(target_os = "macos")]
pub const FONT: &str = "PingFang SC";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const FONT: &str = "Noto Sans CJK SC";
pub const NIGHT: u32 = 0x101620;
pub const RAIL: u32 = 0x151c28;
pub const CARD: u32 = 0x1d2635;
pub const BORDER: u32 = 0x2d384a;
pub const GREY: u32 = 0x9daec4;
pub const TEXT: u32 = 0xe9eef5;
pub const GOLD: u32 = 0xeac17d;

fn bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}
fn contain(x: f32, y: f32, w: f32, h: f32, ratio: f32) -> Bounds<Pixels> {
    let w2 = w.min(h * ratio);
    let h2 = (w / ratio).min(h);
    bounds(x + (w - w2) * 0.5, y + (h - h2) * 0.5, w2, h2)
}

fn rect(win: &mut Window, x: f32, y: f32, w: f32, h: f32, r: f32, c: u32) {
    if w <= 0. || h <= 0. {
        return;
    }
    win.paint_quad(fill(bounds(x, y, w, h), rgb(c)).corner_radii(px(r.min(w * 0.5).min(h * 0.5))));
}
fn line(win: &mut Window, cx: &mut App, p: [f32; 2], text: &str, sz: f32, color: u32, bold: bool) {
    if text.is_empty() {
        return;
    }
    let sz = sz.max(8.);
    let mut face = font(FONT);
    if bold {
        face.weight = FontWeight::SEMIBOLD
    }
    let mut txt = SharedString::from(text.to_owned());
    if text.contains(['\n', '\r']) {
        txt = text.replace(['\n', '\r'], " ").into();
    }
    let run = TextRun {
        len: txt.len(),
        font: face,
        color: rgb(color).into(),
        ..Default::default()
    };
    let shaped = win.text_system().shape_line(txt, px(sz), &[run], None);
    let _ = shaped.paint(
        point(px(p[0]), px(p[1])),
        px(sz * 1.45),
        TextAlign::Left,
        None,
        win,
        cx,
    );
}
fn image_from_bgra(buf: Vec<u8>, width: u32, height: u32) -> Arc<RenderImage> {
    let frame = ::image::Frame::new(
        ::image::RgbaImage::from_raw(width, height, buf).expect("invalid BGRA length"),
    );
    Arc::new(RenderImage::new(vec![frame]))
}
/// Redraw at the working resolution instead of enlarging a thumbnail.
pub fn example_png(index: usize) -> ::image::ImageResult<Vec<u8>> {
    use ::image::ImageEncoder;
    let rgba = art::landscape(index, 1280, 720);
    if rgba.len() != 1280 * 720 * 4 {
        return Err(::image::ImageError::IoError(std::io::Error::other(
            "无法分配示例图片",
        )));
    }
    let mut bytes = Vec::new();
    ::image::codecs::png::PngEncoder::new(&mut bytes).write_image(
        &rgba,
        1280,
        720,
        ::image::ExtendedColorType::Rgba8,
    )?;
    Ok(bytes)
}
/// Draw the workbench header just once. Crossfade in the image buffer so
/// resizing the view only changes placement, never re-rasterizes the scene.
pub fn panorama(idx: usize, base: u32) -> Arc<RenderImage> {
    const W: u32 = 832;
    const H: u32 = 384;
    let mut bytes = art::landscape(idx, W, H);
    let [_, r, g, b] = base.to_be_bytes();
    for row in bytes.as_chunks_mut::<{ 4 * W as usize }>().0 {
        for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let t = (x as f32 / (W as f32 * 0.58)).min(1.);
            let blend = t * t * (3. - 2. * t);
            for (dst, bg) in p.iter_mut().zip([r, g, b]) {
                *dst = (*dst as f32 * blend + bg as f32 * (1. - blend)).round() as u8;
            }
            p.swap(0, 2);
        }
    }
    image_from_bgra(bytes, W, H)
}

pub fn landscape(idx: usize) -> Arc<RenderImage> {
    let mut bytes = art::landscape(idx, 512, 288);
    for p in bytes.as_chunks_mut::<4>().0 {
        p.swap(0, 2)
    }
    image_from_bgra(bytes, 512, 288)
}

#[derive(Default)]
pub struct Metrics {
    pub nodes: usize,
    pub edges: usize,
    pub elapsed_us: u64,
    pub texture_reused: bool,
}
#[derive(PartialEq)]
struct MapKey {
    scale: usize,
    rev: u64,
    sel: Option<usize>,
    view: View,
}
impl MapKey {
    fn for_scene(b: &Board, extended: bool) -> Self {
        let mut view = b.view;
        // Keep the exact centre pixel-aligned on the first frame. A small apron
        // lets normal panning and small zooms move a single resident GPUI texture.
        if extended {
            view.width += 2. * (view.width * 0.125).ceil();
            view.height += 2. * (view.height * 0.125).ceil();
        }
        Self {
            scale: b.scale,
            rev: b.revision,
            sel: b.selection,
            view,
        }
    }
    fn region(&self, b: &Board, extended: bool) -> Option<[f32; 4]> {
        if b.scale != self.scale || b.revision != self.rev || b.selection != self.sel {
            return None;
        }
        let now = b.view;
        if !extended && self.view != now {
            return None;
        }
        let factor = now.z / self.view.z;
        if !(0.84..=1.18).contains(&factor) {
            return None;
        }
        let w = self.view.width * factor;
        let h = self.view.height * factor;
        let x = (self.view.x - now.x) * now.z + (now.width - w) * 0.5;
        let y = (self.view.y - now.y) * now.z + (now.height - h) * 0.5;
        if x > 0. || y > 0. || x + w < now.width || y + h < now.height {
            return None;
        }
        Some([x as f32, y as f32, w as f32, h as f32])
    }
}
pub struct Brush {
    pub extended: bool,
    pub images: [Arc<RenderImage>; 3],
    pictures: HashMap<String, (Arc<RenderImage>, f32)>,
    pub last: Metrics,
    projection: Projection,
    groups: GroupLayers,
    map: Option<(MapKey, Arc<RenderImage>)>,
    pub errors: usize,
}
impl Default for Brush {
    fn default() -> Self {
        Self::new()
    }
}
impl Brush {
    pub fn new() -> Self {
        Self {
            images: std::array::from_fn(landscape),
            pictures: HashMap::new(),
            last: Metrics::default(),
            extended: true,
            projection: Projection::default(),
            groups: GroupLayers::default(),
            map: None,
            errors: 0,
        }
    }
    /// Keep one preview per active picture. The inspector and the canvas
    /// share the same texture. No full-resolution image is uploaded to the GPU.
    pub fn sync_pictures(&mut self, b: &Board, win: &mut Window) {
        self.pictures.retain(|id, (texture, _)| {
            if b.picture(id).is_some() {
                return true;
            }
            if win.drop_image(texture.clone()).is_err() {
                self.errors += 1;
            }
            false
        });
        for pic in b.pictures() {
            if self.pictures.contains_key(pic.id()) {
                continue;
            }
            let (rgba, w, h) = pic.preview();
            let mut bytes = rgba.to_vec();
            for px in bytes.as_chunks_mut::<4>().0 {
                px.swap(0, 2)
            }
            self.pictures.insert(
                pic.id().to_owned(),
                (image_from_bgra(bytes, w, h), w as f32 / h as f32),
            );
        }
    }

    fn source(&self, n: &Node) -> Option<(&Arc<RenderImage>, f32)> {
        if n.missing_media {
            return None;
        }
        if let Some(id) = n.media_id.as_deref() {
            return self.pictures.get(id).map(|(image, ratio)| (image, *ratio));
        }
        Some((&self.images[n.art], 16. / 9.))
    }
    pub fn preview(&self, n: &Node) -> Option<Arc<RenderImage>> {
        self.source(n).map(|(img, _)| img.clone())
    }

    pub fn clear_map(&mut self, win: &mut Window) {
        // Different documents can share the same revision and node count.
        self.groups = GroupLayers::default();
        self.drop_texture(win);
    }
    fn drop_texture(&mut self, win: &mut Window) {
        if let Some((_, old)) = self.map.take()
            && win.drop_image(old).is_err()
        {
            self.errors += 1;
        }
    }
    pub fn paint(
        &mut self,
        b: &Board,
        area: Bounds<Pixels>,
        wire: Option<(usize, [f32; 2])>,
        win: &mut Window,
        cx: &mut App,
    ) {
        let start = std::time::Instant::now();
        let x = f32::from(area.origin.x);
        let y = f32::from(area.origin.y);
        let w = f32::from(area.size.width);
        let h = f32::from(area.size.height);
        if w < 1. || h < 1. {
            return;
        }
        let mut reused = false;
        self.groups.update(b);
        win.with_content_mask(Some(ContentMask { bounds: area }), |win| {
            let z = b.view.z as f32;
            if !b.view.overview() || self.groups.has_frames() {
                rect(win, x, y, w, h, 0., NIGHT);
                self.groups.paint(b, x, y, win);
            }
            if b.view.overview() {
                let scene = MapKey::for_scene(b, self.extended);
                let mut display = self
                    .map
                    .as_ref()
                    .and_then(|(key, _)| key.region(b, self.extended));
                if display.is_none() {
                    self.drop_texture(win);
                    let mut camera = scene.view;
                    let shrink = (2560. / camera.width).min(1600. / camera.height).min(1.);
                    let tw = (camera.width * shrink).round().max(1.) as u32;
                    let th = (camera.height * shrink).round().max(1.) as u32;
                    camera.width = tw as f64;
                    camera.height = th as f64;
                    camera.z *= shrink;
                    self.projection.backdrop(b, camera);
                    let p = &self.projection;
                    let data = overview::render(
                        [tw, th],
                        camera.z as f32,
                        &p.boxes,
                        &p.ids,
                        &p.wires,
                        None,
                        &self.groups,
                    );
                    display = scene.region(b, self.extended);
                    self.map = Some((scene, image_from_bgra(data, tw, th)));
                } else {
                    reused = true;
                }
                // Keep visibility reporting and hit tests in the current coordinate system.
                // Never count the extra border included in the cached texture as visible.
                self.projection.update(b);
                if let (Some((_, image)), Some([dx, dy, dw, dh])) = (&self.map, display) {
                    let dest = bounds(x + dx, y + dy, dw, dh);
                    if win
                        .paint_image(dest, dest, px(0.).into(), image.clone(), 0, false)
                        .is_err()
                    {
                        self.errors += 1;
                    }
                    draw_overview_focus(win, b, &self.projection, &self.groups, x, y);
                } else {
                    self.errors += 1;
                }
            } else {
                self.drop_texture(win);
                self.projection.update(b);
                let p = &self.projection;
                let mut pitch = 28. * z;
                while pitch < 19. {
                    pitch *= 2.
                }
                while pitch > 43. {
                    pitch *= 0.5
                }
                let mut u =
                    x + ((w * 0.5) as f64 - b.view.x * b.view.z).rem_euclid(pitch as f64) as f32;
                let v0 =
                    y + ((h * 0.5) as f64 - b.view.y * b.view.z).rem_euclid(pitch as f64) as f32;
                while u < x + w {
                    let mut v = v0;
                    while v < y + h {
                        rect(win, u.round(), v.round(), 1.6, 1.6, 0.8, 0x293444);
                        v += pitch
                    }
                    u += pitch;
                }
                for lit in [false, true] {
                    let mut builder = PathBuilder::stroke(px(if lit { 2.1 } else { 1.6 }));
                    let mut any = false;
                    for (&q, &focus) in p.wires.iter().zip(&p.near) {
                        if focus != lit {
                            continue;
                        }
                        curve(&mut builder, x, y, q);
                        any = true;
                    }
                    if let Some((from, end)) = wire.filter(|_| lit) {
                        let [sx, sy, sw, sh] = b.view.rect(&b.nodes[from]);
                        curve(&mut builder, x, y, [sx + sw, sy + sh * 0.5, end[0], end[1]]);
                        any = true;
                    }
                    if any && let Ok(path) = builder.build() {
                        win.paint_path(path, rgb(if lit { 0xccaa72 } else { 0x546d90 }));
                    }
                }
                for (&i, q) in p.ids.iter().zip(&p.boxes) {
                    let n = &b.nodes[i];
                    let [a, t, nw, nh] = *q;
                    if !node(
                        win,
                        cx,
                        self.source(n),
                        n,
                        [a + x, t + y, nw, nh],
                        CardStyle {
                            z,
                            chosen: b.selection == Some(i),
                            detailed: b.scale == 0 && b.nodes.len() <= 500,
                            mark: self.groups.mark(i),
                        },
                    ) {
                        self.errors += 1;
                    }
                }
            }
        });
        self.last = Metrics {
            nodes: self.projection.ids.len(),
            edges: self.projection.wires.len(),
            elapsed_us: start.elapsed().as_micros() as u64,
            texture_reused: reused,
        };
    }
}
/// The overlay is recomputed from this frame's projection. No bitmap upload
/// or background invalidation is needed while dragging the selected node.
fn draw_overview_focus(
    w: &mut Window,
    b: &Board,
    p: &Projection,
    groups: &GroupLayers,
    x: f32,
    y: f32,
) {
    let Some(id) = b.selection else { return };
    let mut lines = PathBuilder::stroke(px(1.15));
    let mut found = false;
    for (&q, &active) in p.wires.iter().zip(&p.near) {
        if active {
            curve(&mut lines, x, y, q);
            found = true;
        }
    }
    if found && let Ok(path) = lines.build() {
        w.paint_path(path, rgb(0xd0ae70));
    }
    if p.ids.last() != Some(&id) {
        return;
    }
    if let Some(&[u, v, width, height]) = p.boxes.last() {
        let a = x + u;
        let t = y + v;
        let width = width.max(2.);
        let height = height.max(2.);
        rect(w, a - 1.5, t - 1.5, width + 3., height + 3., 2., 0xffcf65);
        let mark = groups.mark(id);
        rect(
            w,
            a,
            t,
            width,
            height,
            1.25,
            if mark.title { 0x20434c } else { 0x2b303d },
        );
        rect(
            w,
            a,
            t,
            width,
            (height * 0.24).clamp(1., 4.),
            0.4,
            mark.accent(b.nodes[id].kind.color()),
        );
    }
}
fn curve(b: &mut PathBuilder, x: f32, y: f32, coords: [f32; 4]) {
    let [u, v, s, t] = coords.map(|f| f.clamp(-12000., 12000.));
    let mid = (u + s) * 0.5;
    b.move_to(point(px(x + u), px(y + v)));
    b.cubic_bezier_to(
        point(px(x + s), px(y + t)),
        point(px(x + mid), px(y + v)),
        point(px(x + mid), px(y + t)),
    );
}
struct CardStyle {
    z: f32,
    chosen: bool,
    detailed: bool,
    mark: Mark,
}

/// Reserve the status labels first. Approximate character widths alone are
/// insufficient for wide Latin glyphs, so clip the title to the space left.
fn marked_heading(
    win: &mut Window,
    cx: &mut App,
    name: &str,
    mark: Mark,
    [left, cy, mut right, size]: [f32; 4],
) {
    let small = (size * 0.8).max(8.);
    for (show, label, ink) in [
        (mark.disabled, "禁用", groups::DISABLED),
        (mark.locked, "锁定", groups::LOCK),
    ] {
        if show && right - left >= 2.1 * small {
            right -= 2.1 * small;
            line(
                win,
                cx,
                [right, cy - small * 0.725],
                label,
                small,
                ink,
                false,
            );
            right -= small * 0.7;
        }
    }
    let room = right - left;
    if room < size {
        return;
    }
    let text = text_fit(name, (room / size).floor() as usize);
    let top = cy - size * 0.725;
    let mask = ContentMask {
        bounds: bounds(left, top - 1., room, size * 1.45 + 2.),
    };
    win.with_content_mask(Some(mask), |win| {
        line(
            win,
            cx,
            [left, top],
            &text,
            size,
            if mark.disabled { 0xbabec9 } else { TEXT },
            true,
        )
    });
}

fn group_title(
    win: &mut Window,
    cx: &mut App,
    n: &Node,
    mark: Mark,
    [x, y, w, h]: [f32; 4],
    z: f32,
) {
    let unit = (6. * z).max(3.);
    let gap = (2. * z).max(1.);
    let left = x + 14. * z;
    let cy = y + h * 0.5;
    // Four tiles distinguish a group from a prompt even without its label.
    for i in 0..4 {
        let dx = (i % 2) as f32 * (unit + gap);
        let dy = (i / 2) as f32 * (unit + gap) - unit - gap * 0.5;
        let color = if i == 1 { 0x54787c } else { groups::GROUP };
        rect(win, left + dx, cy + dy, unit, unit, unit * 0.24, color);
    }
    let name = if n.name.trim().is_empty() {
        "未命名分组"
    } else {
        &n.name
    };
    marked_heading(
        win,
        cx,
        name,
        mark,
        [
            left + unit * 2. + gap + 10. * z,
            cy,
            x + w - 14. * z,
            (14. * z).max(9.),
        ],
    );
}

fn node(
    win: &mut Window,
    cx: &mut App,
    art: Option<(&Arc<RenderImage>, f32)>,
    n: &Node,
    q: [f32; 4],
    style: CardStyle,
) -> bool {
    let CardStyle {
        z,
        chosen,
        detailed: demo,
        mark,
    } = style;
    let [x, y, w, h] = q;
    if w < 36. * z || h < 36. * z {
        rect(
            win,
            x,
            y,
            w,
            h,
            2.,
            if chosen {
                GOLD
            } else {
                mark.accent(n.kind.color())
            },
        );
        return true;
    }
    let c = mark.accent(n.kind.color());
    let rad = (12. * z).max(3.);
    let mut ok = true;
    if demo || chosen {
        rect(win, x + 1., y + 5., w, h, rad, 0x0c1019);
    }
    if chosen {
        rect(win, x - 4., y - 4., w + 8., h + 8., rad + 4., 0x4b4034);
    }
    let linec = if chosen {
        GOLD
    } else if mark.disabled {
        0x79535b
    } else if mark.locked {
        0x827151
    } else if mark.title {
        0x477887
    } else {
        0x354459
    };
    let surface = if mark.title {
        0x203944
    } else if mark.disabled {
        0x1b212e
    } else {
        CARD
    };
    win.paint_quad(
        fill(bounds(x, y, w, h), rgb(surface))
            .corner_radii(px(rad))
            .border_widths(px(if chosen { 1.8 } else { 1. }))
            .border_color(rgb(linec)),
    );
    if mark.title {
        group_title(win, cx, n, mark, q, z);
        return true;
    }
    let inner = if demo { 12. * z } else { 9. * z };
    if z < 0.66 && !demo {
        rect(win, x + inner, y + inner, 7. * z, 7. * z, 3. * z, c);
        rect(
            win,
            x + inner + 12. * z,
            y + inner + z,
            0.46 * w,
            5. * z,
            2. * z,
            0x7b8ea3,
        );
        if mark.locked {
            rect(
                win,
                x + w - inner - 7. * z,
                y + inner,
                7. * z,
                7. * z,
                z,
                groups::LOCK,
            );
        }
        if mark.disabled {
            rect(
                win,
                x + w - inner - 17. * z,
                y + inner + z,
                6. * z,
                5. * z,
                z,
                groups::DISABLED,
            );
        }
        if matches!(n.kind, Kind::Image | Kind::Preview)
            && let Some((art, ratio)) = art
        {
            let r = contain(x + inner, y + 24. * z, w - inner * 2., h - 32. * z, ratio);
            ok = win
                .paint_image(r, r, px(4. * z).into(), art.clone(), 0, false)
                .is_ok()
        } else {
            for i in 0..3 {
                rect(
                    win,
                    x + inner,
                    y + (38. + i as f32 * 15.) * z,
                    w * (0.78 - i as f32 * 0.12),
                    5. * z,
                    1. * z,
                    0x40546d,
                )
            }
        }
    } else {
        let title = if demo { 14. } else { 12. };
        let ts = (title * z).max(9.);
        let icon = if demo { 19. } else { 15. };
        let top = if demo { 12. } else { 8. };
        let ix = x + inner;
        let iy = y + top * z;
        rect(
            win,
            ix,
            iy,
            icon * z,
            icon * z,
            5. * z,
            match n.kind {
                Kind::Prompt => 0x2a4166,
                Kind::Image => 0x473b2c,
                Kind::Preview => 0x403459,
                Kind::Palette => 0x204142,
            },
        );
        let a = ix + icon * z / 2.;
        let b = iy + icon * z / 2.;
        match n.kind {
            Kind::Prompt => {
                rect(win, a - 4. * z, b - 4. * z, 8. * z, 1.6 * z, z, c);
                rect(win, a - 0.8 * z, b - 4. * z, 1.6 * z, 9. * z, z, c);
            }
            Kind::Palette => {
                for i in 0..3 {
                    rect(
                        win,
                        a + (i as f32 * 3.6 - 5.) * z,
                        b - 4. * z,
                        2.35 * z,
                        8. * z,
                        z,
                        c,
                    )
                }
            }
            Kind::Image | Kind::Preview => {
                let mut path = PathBuilder::stroke(px(1.35 * z));
                path.move_to(point(px(a - 5. * z), px(b + 3. * z)));
                path.line_to(point(px(a - 1. * z), px(b - 1. * z)));
                path.line_to(point(px(a + z), px(b + 1. * z)));
                path.line_to(point(px(a + 3. * z), px(b - z)));
                path.line_to(point(px(a + 5. * z), px(b + 2. * z)));
                if let Ok(built) = path.build() {
                    win.paint_path(built, rgb(c));
                }
                rect(win, a - 4. * z, b - 5. * z, 2.8 * z, 2.8 * z, 1.4 * z, c);
            }
        }
        let title_x = ix + (icon + 8.) * z;
        if mark.locked || mark.disabled {
            marked_heading(win, cx, &n.name, mark, [title_x, b, x + w - inner, ts]);
        } else {
            let label = text_fit(
                &n.name,
                ((w - inner * 2. - (icon + 9.) * z) / ts).floor().max(1.) as usize,
            );
            line(win, cx, [title_x, iy - 1.1 * z], &label, ts, TEXT, true);
        }
        let body_y = y + if demo { 43. * z } else { 31. * z };
        let body_w = w - inner * 2.;
        let room = h - (body_y - y) - inner;
        match n.kind {
            Kind::Image | Kind::Preview => {
                if let Some((art, ratio)) = art {
                    if room > 0. && body_w > 0. {
                        let photo = n.media_id.is_some();
                        let dh = if photo {
                            room
                        } else {
                            (body_w / ratio).min(room)
                        };
                        let frame = contain(ix, body_y, body_w, dh, ratio);
                        ok = win
                            .paint_image(frame, frame, px(6. * z).into(), art.clone(), 0, false)
                            .is_ok();
                        if !photo && room - dh > 20. * z && body_w > 118. * z {
                            line(
                                win,
                                cx,
                                [ix, body_y + dh + 10. * z],
                                "示例插画",
                                11.5 * z,
                                GREY,
                                false,
                            );
                            line(
                                win,
                                cx,
                                [x + w - inner - 36. * z, body_y + dh + 10. * z],
                                "16 ∶ 9",
                                11.5 * z,
                                GREY,
                                false,
                            );
                        }
                    }
                } else if room > 0. {
                    rect(win, ix, body_y, body_w, room, 5. * z, 0x131b29);
                    if body_w > 75. * z && room > 22. * z {
                        line(
                            win,
                            cx,
                            [ix + 6. * z, body_y + 6. * z],
                            "素材未导入",
                            11. * z,
                            GREY,
                            false,
                        );
                    }
                }
            }
            Kind::Prompt => {
                let size = (if demo { 13. } else { 11. } * z).max(8.);
                let gap = (if demo { 22. } else { 17. } * z).max(11.);
                let source = if n.text.is_empty() {
                    "在右侧输入正文"
                } else {
                    &n.text
                };
                let count = (room / gap).floor().clamp(0., 6.) as usize;
                let width = (body_w / size).floor().clamp(1., 256.) as usize;
                for (k, preview) in text_rows(source, width, count).iter().enumerate() {
                    line(
                        win,
                        cx,
                        [ix + z, body_y + 3. * z + k as f32 * gap],
                        preview,
                        size,
                        0xbfcde0,
                        false,
                    );
                }
            }
            Kind::Palette => {
                let hh = if demo { 46. } else { 32. };
                let pw = (body_w - 4. * 3. * z) / 5.;
                for (i, &color) in PALETTES[n.art].iter().enumerate() {
                    rect(
                        win,
                        ix + i as f32 * (pw + 3. * z),
                        body_y + 4. * z,
                        pw,
                        hh * z,
                        4. * z,
                        color,
                    );
                }
                line(
                    win,
                    cx,
                    [ix, body_y + (hh + 14.) * z],
                    "5 种主色",
                    if demo { 12. * z } else { 10. * z },
                    GREY,
                    false,
                );
            }
        }
    }
    if mark.locked {
        return ok;
    }
    let radius = (5.1 * z).clamp(3.4, 7.5);
    for (side, port) in [(x, 0x98adc9), (x + w, if chosen { GOLD } else { c })] {
        let cy = y + h * 0.5;
        rect(
            win,
            side - radius - 1.,
            cy - radius - 1.,
            2. * radius + 2.,
            2. * radius + 2.,
            radius + 1.,
            NIGHT,
        );
        rect(
            win,
            side - radius,
            cy - radius,
            radius * 2.,
            radius * 2.,
            radius,
            port,
        );
        rect(
            win,
            side - radius * 0.55,
            cy - radius * 0.55,
            radius * 1.1,
            radius * 1.1,
            radius,
            CARD,
        );
    }
    ok
}
/// Generate only the visible lines; long notes stay intact in the inspector.
fn text_rows(text: &str, width: usize, count: usize) -> Vec<String> {
    let mut rows = Vec::with_capacity(count);
    if count == 0 {
        return rows;
    }
    let mut row = String::new();
    let mut used = 0;
    for c in text.chars() {
        if c == '\r' {
            continue;
        }
        let units = if c.is_ascii() { 6 } else { 10 };
        if c == '\n' || (used > 0 && used + units > width * 10) {
            if rows.len() + 1 == count {
                row.pop();
                row.push('…');
                break;
            }
            rows.push(std::mem::take(&mut row));
            used = 0;
            if c == '\n' {
                continue;
            }
        }
        used += units;
        row.push(if c.is_control() { ' ' } else { c });
    }
    rows.push(row);
    rows
}

fn text_fit(text: &str, limit: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in text.chars() {
        units += if c.is_ascii() { 6 } else { 10 };
        if units > limit * 10 {
            out.pop();
            out.push('…');
            break;
        }
        out.push(c)
    }
    out
}
pub fn star() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |b, _, win, _| {
            let cx = f32::from(b.center().x);
            let cy = f32::from(b.center().y);
            let s = f32::from(b.size.width) / 32.;
            let pt = |x: f32, y: f32| point(px(cx + x * s), px(cy + y * s));
            let mut halo = PathBuilder::stroke(px(1.45));
            halo.move_to(pt(-5., 6.));
            halo.cubic_bezier_to(pt(6., -6.), pt(-28., 10.), pt(-4., -3.));
            halo.move_to(pt(5., -6.));
            halo.cubic_bezier_to(pt(-6., 6.), pt(28., -10.), pt(4., 3.));
            if let Ok(p) = halo.build() {
                win.paint_path(p, rgb(0xd9e1ec));
            }
            let mut path = PathBuilder::fill();
            path.move_to(pt(0., -15.));
            path.cubic_bezier_to(pt(10., 0.), pt(1.7, -3.), pt(2., -1.5));
            path.cubic_bezier_to(pt(0., 15.), pt(2., 1.2), pt(1.7, 3.));
            path.cubic_bezier_to(pt(-10., 0.), pt(-1.7, 3.), pt(-2., 1.2));
            path.cubic_bezier_to(pt(0., -15.), pt(-2., -1.5), pt(-1.7, -3.));
            path.close();
            if let Ok(p) = path.build() {
                win.paint_path(p, rgb(GOLD));
            }
        },
    )
    .size(px(34.))
    .flex_shrink_0()
}

#[cfg(test)]
mod cache_tests {
    use super::{Board, MapKey, text_rows};
    #[test]
    fn preview_wraps_unicode_and_leaves_explicit_blank_rows() {
        assert_eq!(
            text_rows("日出海面\r\n\n水波", 2, 4),
            ["日出", "海面", "", "水波"]
        );
        assert_eq!(text_rows("星芒工作台", 2, 2), ["星芒", "工…"]);
        assert!(text_rows("文字", 3, 0).is_empty());
    }
    #[test]
    fn world_to_bitmap_and_pointer_remain_aligned() {
        let mut b = Board::new(4);
        let key = MapKey::for_scene(&b, true);
        let n = &b.nodes[b.selection.unwrap()];
        let [tx, ty, _, _] = key.view.rect(n);
        for (dx, dy, factor) in [(10., 3., 1.08), (-5., -6., 0.91), (0., 0., 1.)] {
            b.view.x += dx / b.view.z;
            b.view.y += dy / b.view.z;
            b.view.z = key.view.z * factor;
            let [x, y, _, _] = key.region(&b, true).unwrap();
            let [px, py, _, _] = b.view.rect(n);
            assert!(
                (x + tx * factor as f32 - px).abs() < 0.001
                    && (y + ty * factor as f32 - py).abs() < 0.001
            );
        }
        b.view.x += b.view.width / b.view.z;
        assert!(key.region(&b, true).is_none());
    }
    #[test]
    fn cache_tracks_zoom_limits_selection_and_revision() {
        let mut b = Board::new(3);
        let key = MapKey::for_scene(&b, true);
        let z = b.view.z;
        b.view.z = z * 1.3;
        assert!(key.region(&b, true).is_none());
        b.view.z = z;
        b.selection = None;
        assert!(key.region(&b, true).is_none());
        b.selection = key.sel;
        b.changed();
        assert!(key.region(&b, true).is_none());
    }
}
