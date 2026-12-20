use super::*;

#[derive(Clone, Copy)]
pub(super) struct Surface {
    left: f32,
    top: f32,
    zoom: f32,
    size: Size,
}

fn rectangle(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

impl Surface {
    fn fit(area: Bounds<Pixels>, size: Size) -> Self {
        let (width, height) = (f32::from(area.size.width), f32::from(area.size.height));
        let zoom = ((width - 20.) / size.0 as f32)
            .min((height - 20.) / size.1 as f32)
            .max(0.0001);
        Self {
            left: f32::from(area.origin.x) + (width - size.0 as f32 * zoom) * 0.5,
            top: f32::from(area.origin.y) + (height - size.1 as f32 * zoom) * 0.5,
            zoom,
            size,
        }
    }
    fn full(self) -> Bounds<Pixels> {
        rectangle(
            self.left,
            self.top,
            self.size.0 as f32 * self.zoom,
            self.size.1 as f32 * self.zoom,
        )
    }
    fn region(self, rect: CropRect) -> Bounds<Pixels> {
        rectangle(
            self.left + rect.x as f32 * self.zoom,
            self.top + rect.y as f32 * self.zoom,
            rect.width as f32 * self.zoom,
            rect.height as f32 * self.zoom,
        )
    }
    fn position(self, p: Point<Pixels>, margin: f32) -> Option<[i32; 2]> {
        let x = f32::from(p.x) - self.left;
        let y = f32::from(p.y) - self.top;
        if x < -margin
            || y < -margin
            || x > self.zoom * self.size.0 as f32 + margin
            || y > self.zoom * self.size.1 as f32 + margin
        {
            return None;
        }
        Some([
            ((x / self.zoom).round() as i32).clamp(0, self.size.0 as i32),
            ((y / self.zoom).round() as i32).clamp(0, self.size.1 as i32),
        ])
    }
    fn paint(self, frame: &Frame, w: &mut Window) {
        if let Some(tile) = frame.tile {
            let Ok(cells) = frame.grid.cells(frame.source) else {
                return;
            };
            for (i, r) in cells.into_iter().enumerate() {
                let active = tile == i;
                w.paint_quad(
                    fill(
                        self.region(r),
                        rgba(if active { 0xecc4821f } else { 0x0610239f }),
                    )
                    .border_widths(px(if active { 2.5 } else { 1. }))
                    .border_color(rgb(if active { GOLD } else { 0xb8c2d4 })),
                );
            }
            return;
        }
        let area = self.full();
        let region = self.region(frame.rect);
        let x = f32::from(region.origin.x);
        let y = f32::from(region.origin.y);
        let width = f32::from(region.size.width);
        let height = f32::from(region.size.height);
        let (sw, sh) = (f32::from(area.size.width), f32::from(area.size.height));
        for (l, t, a, b) in [
            (self.left, self.top, sw, y - self.top),
            (self.left, y + height, sw, sh + self.top - y - height),
            (self.left, y, x - self.left, height),
            (x + width, y, sw + self.left - x - width, height),
        ] {
            if a > 0. && b > 0. {
                w.paint_quad(fill(rectangle(l, t, a, b), rgba(0x040812b6)))
            }
        }
        if width > 42. && height > 42. {
            for i in [1., 2.] {
                w.paint_quad(fill(
                    rectangle(x + width * i / 3., y, 1., height),
                    rgba(0xffffff80),
                ));
                w.paint_quad(fill(
                    rectangle(x, y + height * i / 3., width, 1.),
                    rgba(0xffffff80),
                ));
            }
        }
        w.paint_quad(
            fill(region, rgba(0xffffff00))
                .border_widths(px(1.5))
                .border_color(rgb(GOLD)),
        );
        for l in [x, x + width] {
            for t in [y, y + height] {
                w.paint_quad(
                    fill(rectangle(l - 4., t - 4., 8., 8.), rgb(GOLD))
                        .border_widths(px(1.))
                        .border_color(rgb(NIGHT))
                        .corner_radii(px(2.)),
                );
            }
        }
    }
}

#[cfg(feature = "ui-tests")]
impl PhotoEditor {
    pub(crate) fn probe_at(&self, x: f32, y: f32) -> Option<Point<Pixels>> {
        let fit = self.surface?;
        Some(point(
            px(fit.left + fit.size.0 as f32 * x * fit.zoom),
            px(fit.top + fit.size.1 as f32 * y * fit.zoom),
        ))
    }
}

impl Studio {
    pub(super) fn photo_stage(&self, cx: &Context<Self>) -> Div {
        let host = cx.entity();
        let surface = canvas(
            |_, _, _| (),
            move |area, _, w, c| {
                host.update(c, |s, _| {
                    let Some(pic) = s.board.current().and_then(|item| s.brush.preview(item)) else {
                        return;
                    };
                    if let Dialog::Photo(dialog) = &mut s.files.dialog {
                        let fit = Surface::fit(area, dialog.frame.source);
                        dialog.surface = Some(fit);
                        let frame = fit.full();
                        w.with_content_mask(Some(ContentMask { bounds: area }), |w| {
                            if w.paint_image(frame, frame, px(0.).into(), pic, 0, false)
                                .is_err()
                            {
                                s.brush.errors += 1
                            }
                            fit.paint(&dialog.frame, w)
                        });
                    }
                });
            },
        )
        .size_full();
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(NIGHT))
            .rounded(px(9.))
            .overflow_hidden()
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, ev: &MouseDownEvent, w, c| {
                    if let Dialog::Photo(editor) = &mut s.files.dialog
                        && !editor.composing(c)
                        && let Some(fit) = editor.surface
                        && let Some(mut p) = fit.position(ev.position, 7.)
                    {
                        if editor.frame.tile.is_some() {
                            let Some(q) = fit.position(ev.position, 0.) else {
                                return;
                            };
                            p = [
                                q[0].min(fit.size.0 as i32 - 1),
                                q[1].min(fit.size.1 as i32 - 1),
                            ];
                        }
                        editor.frame.begin(p, (9. / fit.zoom).round() as i32);
                        w.focus(&s.focus, c);
                        c.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|s, ev: &MouseMoveEvent, w, c| {
                if let Dialog::Photo(editor) = &mut s.files.dialog
                    && let Some(fit) = editor.surface
                {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        editor.frame.stop();
                        return;
                    }
                    if let Some(p) = fit.position(ev.position, f32::INFINITY)
                        && editor.frame.drag_to(p, (5. / fit.zoom).round() as i32)
                    {
                        editor.sync(w, c);
                        c.notify();
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::photo_end))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::photo_end))
            .child(surface)
    }
    fn photo_end(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if let Dialog::Photo(editor) = &mut self.files.dialog {
            editor.frame.stop()
        }
    }
}
