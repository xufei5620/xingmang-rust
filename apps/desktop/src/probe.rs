//! Command-line checks draw only this app's own hidden GPUI window.
//! Normal use never starts a test or captures the desktop.
use crate::{
    motion::{CASES, FRAMES, Gesture, Trace, WARM, pct},
    project::Loaded,
    studio::{Cmd, Dialog, FileCmd, Intent, Studio},
};
use ::image::RgbaImage;
use gpui::*;
use std::{
    env,
    fs::{self, File},
    io::{BufWriter, Error, Write},
    path::{Path, PathBuf},
    time::Instant,
};

pub struct Job {
    kind: String,
    output: PathBuf,
    scale: usize,
    preset: String,
    pub size: (f32, f32),
}
fn require(ok: bool, msg: &str) -> gpui::Result<()> {
    if !ok {
        Err(Error::other(msg.to_string()).into())
    } else {
        Ok(())
    }
}
pub(crate) fn write_png(path: &Path, img: &RgbaImage) -> gpui::Result<()> {
    let mut e = png::Encoder::new(
        BufWriter::new(File::create_new(path)?),
        img.width(),
        img.height(),
    );
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    let mut writer = e.write_header()?;
    writer.write_image_data(img.as_raw())?;
    writer.finish()?;
    Ok(())
}
pub(crate) fn draw(w: &mut Window, cx: &mut App) {
    w.simulate_next_frame(cx);
    w.refresh();
    w.draw(cx).clear(cx);
}
pub(crate) fn pixels(w: &mut Window) -> gpui::Result<RgbaImage> {
    let image = w.render_to_image()?;
    let size = w.viewport_size();
    let expected = (
        f32::from(size.width) * w.scale_factor(),
        f32::from(size.height) * w.scale_factor(),
    );
    require(
        image.width() > 300
            && image.height() > 250
            && (image.width() as f32 - expected.0).abs() < 2.
            && (image.height() as f32 - expected.1).abs() < 2.,
        &format!(
            "invalid GPU target size {}x{}, expected {expected:?}",
            image.width(),
            image.height()
        ),
    )?;
    Ok(image)
}
fn change(s: &Entity<Studio>, cmd: Cmd, w: &mut Window, cx: &mut App) {
    s.update(cx, |s, cx| s.exec(cmd, w, cx));
    draw(w, cx)
}
impl Job {
    pub fn parse() -> Option<Self> {
        let args: Vec<_> = env::args_os().skip(1).collect();
        let kind = args.first()?.to_str()?;
        if !matches!(
            kind,
            "--snapshot" | "--measure" | "--exercise" | "--present" | "--desk"
        ) {
            return None;
        }
        let get = |i: usize| args.get(i).and_then(|v| v.to_str());
        let scale = get(2).and_then(|a| a.parse().ok()).unwrap_or(0);
        let width = get(4)
            .and_then(|a| a.parse::<u32>().ok())
            .unwrap_or(1360)
            .clamp(760, 2560);
        let height = get(5)
            .and_then(|a| a.parse::<u32>().ok())
            .unwrap_or(840)
            .clamp(490, 1440);
        Some(Self {
            kind: kind.to_owned(),
            output: PathBuf::from(args.get(1)?),
            scale,
            preset: get(3).unwrap_or("fit").to_string(),
            size: (width as f32, height as f32),
        })
    }
    pub fn is_desk(&self) -> bool {
        self.kind == "--desk"
    }
    pub fn run_desk(&self, ok: std::rc::Rc<std::cell::Cell<bool>>, cx: &mut App) {
        let output = self.output.clone();
        let dims = self.size;
        cx.spawn(async move |cx| {
            if let Err(e) = fs::create_dir(&output) {
                eprintln!("无法创建新的工作台检查目录 {e}");
            } else {
                match crate::desk::checks::run(&output, dims, cx).await {
                    Ok(()) => ok.set(true),
                    Err(e) => {
                        if let Ok(mut out) = File::create_new(output.join("error.txt")) {
                            let _ = writeln!(out, "{e:?}");
                        }
                    }
                }
            }
            cx.update(|c| c.quit());
        })
        .detach();
    }
    pub fn display_test(&self) -> bool {
        self.kind == "--present"
    }
    pub fn trial_scale(&self) -> usize {
        self.scale.min(4)
    }
    pub fn capture_intervals(
        &self,
        w: &mut Window,
        cx: &mut App,
        s: &Entity<Studio>,
    ) -> gpui::Result<()> {
        let Some((scale, series)) = &s.read(cx).results else {
            return Err(Error::other("no result").into());
        };
        require(
            *scale == self.trial_scale() && series.iter().all(|x| x.len() == FRAMES),
            "incomplete visible trial",
        )?;
        fs::create_dir(&self.output)?;
        let mut raw = File::create_new(self.output.join("intervals.csv"))?;
        let mut table = File::create_new(self.output.join("window-summary.csv"))?;
        writeln!(raw, "gesture,interval,ms")?;
        writeln!(table, "gesture,count,p50_ms,p95_ms,p99_ms,over_16_67_ms")?;
        for (action, durations) in CASES.iter().zip(series) {
            for (i, ms) in durations.iter().enumerate() {
                writeln!(raw, "{},{i},{ms:.6}", action.slug())?
            }
            writeln!(
                table,
                "{},{},{:.4},{:.4},{:.4},{}",
                action.slug(),
                durations.len(),
                pct(durations, 50),
                pct(durations, 95),
                pct(durations, 99),
                durations.iter().filter(|&&x| x > 1000. / 60.).count()
            )?;
        }
        let v = &s.read(cx).board.view;
        let refresh = w.refresh_interval(cx).map(|t| t.as_secs_f64() * 1000.);
        let (n, m) = s.read(cx).board.counts();
        let info = format!(
            "gpu={:?} logical_window={:?} canvas={}x{} scale={} active={} visible={} expected_refresh_ms={refresh:?} nodes={n} links={m}",
            w.gpu_specs(),
            w.viewport_size(),
            v.width,
            v.height,
            w.scale_factor(),
            w.is_window_active(),
            w.is_visible()
        );
        writeln!(File::create_new(self.output.join("display.txt"))?, "{info}")?;
        write_png(&self.output.join("window-results.png"), &pixels(w)?)?;
        Ok(())
    }
    pub fn run(&self, w: &mut Window, cx: &mut App, s: &Entity<Studio>) -> gpui::Result<()> {
        require(
            w.viewport_size() == size(px(self.size.0), px(self.size.1)),
            "viewport resize timed out",
        )?;
        for _ in 0..2 {
            draw(w, cx)
        }
        require(self.scale <= 4, "invalid graph number")?;
        change(s, Cmd::Scale(self.scale), w, cx);
        match self.preset.as_str() {
            "crop" | "slice" => {
                let pic = xingmang_media::Picture::decode(crate::paint::example_png(2)?)
                    .map_err(Error::other)?;
                s.update(cx, |app, c| app.accept_picture(Ok(pic), w, c));
                change(s, Cmd::File(FileCmd::EditPhoto), w, cx);
                let action = if self.preset == "slice" {
                    crate::ui::crop::Adjust::Grid
                } else {
                    crate::ui::crop::Adjust::Ratio(crate::studio::crop::Aspect::Square)
                };
                s.update(cx, |app, c| app.photo_action(action, w, c));
            }
            "tools" => change(s, Cmd::File(FileCmd::Tools), w, cx),
            "library" => change(s, Cmd::File(FileCmd::Library), w, cx),
            "blank" => change(s, Cmd::File(FileCmd::Replace(Intent::New)), w, cx),
            "text" => change(s, Cmd::Insert(crate::board::Kind::Prompt), w, cx),
            "fresh" => s.update(cx, |app, _| {
                app.brush.extended = false;
                app.brush.clear_map(w);
            }),
            "detail" => change(s, Cmd::Detail, w, cx),
            "grouped" | "outline" => {
                change(s, Cmd::Select(crate::studio::SelectCmd::All), w, cx);
                change(s, Cmd::Select(crate::studio::SelectCmd::MakeGroup), w, cx);
                if self.preset == "outline" {
                    change(s, Cmd::File(FileCmd::Outline), w, cx);
                }
            }
            "group" => change(s, Cmd::Select(crate::studio::SelectCmd::All), w, cx),
            "find" => change(s, Cmd::File(FileCmd::Find(false)), w, cx),
            "help" => change(s, Cmd::Help, w, cx),
            "flow" => change(s, Cmd::File(FileCmd::Inspect), w, cx),
            "wide" => change(s, Cmd::Panel, w, cx),
            "edit" => change(s, Cmd::FocusName, w, cx),
            _ => {}
        }
        draw(w, cx);
        draw(w, cx);
        let image = pixels(w)?;
        require(s.read(cx).brush.errors == 0, "image draw failure")?;
        require(
            image
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .step_by(123)
                .any(|p| p[0] > 140 && p[3] > 127),
            "blank output",
        )?;
        if self.kind == "--snapshot" {
            return write_png(&self.output, &image);
        }
        fs::create_dir(&self.output)?;
        write_png(&self.output.join("start.png"), &image)?;
        let result = if self.kind == "--measure" {
            self.measure(w, cx, s)
        } else {
            self.exercise(w, cx, s)
        };
        if let Err(e) = &result {
            writeln!(File::create_new(self.output.join("error.txt"))?, "{e:?}")?;
        }
        result
    }
    fn measure(&self, w: &mut Window, cx: &mut App, s: &Entity<Studio>) -> gpui::Result<()> {
        let mut csv = BufWriter::new(File::create_new(self.output.join("frames.csv"))?);
        let mut stats = BufWriter::new(File::create_new(self.output.join("summary.csv"))?);
        let mut timing: Vec<Vec<(f64, f64, f64)>> = (0..20).map(|_| vec![]).collect();
        writeln!(
            csv,
            "round,nodes,links,gesture,tick,visible_nodes,visible_links,paint_ms,scene_ms,sync_ms,overview_cache"
        )?;
        writeln!(
            stats,
            "nodes,links,gesture,samples,paint_p95_ms,scene_p95_ms,sync_p50_ms,sync_p95_ms,sync_p99_ms,over_16_67_ms"
        )?;
        let mut samples = 0;
        for round in 0..2 {
            let mut scales = [0, 1, 2, 3, 4];
            if round > 0 {
                scales.reverse()
            }
            for k in scales {
                change(s, Cmd::Scale(k), w, cx);
                let (trace, n, m) = s.update(cx, |app, _| {
                    let (n, m) = app.board.counts();
                    (Trace::setup(&mut app.board), n, m)
                });
                let mut order = [0usize, 1, 2, 3];
                if round > 0 {
                    order.reverse()
                }
                for idx in order {
                    let gesture = CASES[idx];
                    for tick in 0..(FRAMES + WARM) {
                        let t = Instant::now();
                        s.update(cx, |app, c| {
                            trace.step(&mut app.board, gesture, tick);
                            c.notify()
                        });
                        draw(w, cx);
                        let built = t.elapsed().as_secs_f64() * 1000.;
                        let frame = pixels(w)?;
                        let total = t.elapsed().as_secs_f64() * 1000.;
                        let current = s.read(cx);
                        let last = &current.brush.last;
                        require(current.brush.errors == 0, "failed to paint GPUI image")?;
                        require(last.nodes > 0 && last.edges > 0, "empty graph")?;
                        if gesture == Gesture::Fit {
                            require(last.nodes == n && last.edges == m, "clipped overview")?;
                        }
                        if tick >= WARM {
                            let elapsed = last.elapsed_us as f64 / 1000.;
                            writeln!(
                                csv,
                                "{},{n},{m},{},{},{},{},{elapsed:.4},{built:.6},{total:.6},{}",
                                round + 1,
                                gesture.slug(),
                                tick - WARM,
                                last.nodes,
                                last.edges,
                                last.texture_reused
                            )?;
                            timing[k * 4 + idx].push((elapsed, built, total));
                            samples += 1;
                            if round == 0
                                && tick == WARM + 12
                                && matches!(gesture, Gesture::Fit | Gesture::Zoom)
                            {
                                write_png(
                                    &self
                                        .output
                                        .join(format!("graph-{n}-{}.png", gesture.slug())),
                                    &frame,
                                )?;
                            }
                        }
                    }
                    csv.flush()?;
                }
            }
        }
        require(samples == 2400, "incomplete capture")?;
        for (i, series) in timing.iter().enumerate() {
            let k = i / 4;
            let idx = i % 4;
            let n = [5, 1000, 2000, 5000, 10000][k];
            let m = [4, 2000, 4000, 20000, 40000][k];
            let a = series.iter().map(|t| t.0).collect::<Vec<_>>();
            let b = series.iter().map(|t| t.1).collect::<Vec<_>>();
            let t = series.iter().map(|t| t.2).collect::<Vec<_>>();
            require(t.len() == 120, "invalid group")?;
            writeln!(
                stats,
                "{n},{m},{},{},{:.4},{:.4},{:.4},{:.4},{:.4},{}",
                CASES[idx].slug(),
                t.len(),
                pct(&a, 95),
                pct(&b, 95),
                pct(&t, 50),
                pct(&t, 95),
                pct(&t, 99),
                t.iter().filter(|&&x| x > 1000. / 60.).count()
            )?;
        }
        csv.flush()?;
        stats.flush()?;
        let g = &s.read(cx).board.view;
        let shot = pixels(w)?;
        writeln!(
            File::create_new(self.output.join("measure.txt"))?,
            "gpu={:?} window={}x{} physical={}x{} canvas={}x{} scale={} frames={samples} rounds=2 warmup={WARM} samples={FRAMES} mode=GPUI-render_to_image",
            w.gpu_specs(),
            self.size.0,
            self.size.1,
            shot.width(),
            shot.height(),
            g.width,
            g.height,
            w.scale_factor()
        )?;
        Ok(())
    }
    fn exercise(&self, w: &mut Window, cx: &mut App, s: &Entity<Studio>) -> gpui::Result<()> {
        let mut log = File::create_new(self.output.join("checks.txt"))?;
        let pos = |u: f32, v: f32| point(px(u), px(v));
        let send = |input: PlatformInput, w: &mut Window, c: &mut App| {
            w.dispatch_event(input, c);
            draw(w, c);
        };
        let hit = |a: Point<Pixels>, b: Point<Pixels>, w: &mut Window, c: &mut App| {
            send(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: a,
                    ..Default::default()
                }),
                w,
                c,
            );
            send(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: a,
                    click_count: 1,
                    ..Default::default()
                }),
                w,
                c,
            );
            if a != b {
                send(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: b,
                        pressed_button: Some(MouseButton::Left),
                        ..Default::default()
                    }),
                    w,
                    c,
                );
            }
            send(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: b,
                    click_count: 1,
                    ..Default::default()
                }),
                w,
                c,
            );
        };
        let key = |k: &'static str, w: &mut Window, c: &mut App| {
            w.dispatch_keystroke(Keystroke::parse(k).expect("binding"), c);
            draw(w, c);
        };
        let node = |i: usize, port: bool, c: &App| {
            let state = s.read(c);
            let [x, y, a, b] = state.board.view.rect(&state.board.nodes[i]);
            pos(
                state.origin[0] + x + a * if port { 1. } else { 0.5 },
                state.origin[1] + y + b * 0.5,
            )
        };
        let check = |file: &mut File, pass: bool, msg: &str| -> gpui::Result<()> {
            writeln!(file, "{}  {msg}", if pass { "PASS" } else { "FAIL" })?;
            require(pass, msg)
        };
        let center = node(2, false, cx);
        let first = node(0, false, cx);
        hit(first, first, w, cx);
        check(
            &mut log,
            s.read(cx).board.selection == Some(0),
            "card selection via GPUI mouse events",
        )?;
        let original = s.read(cx).board.nodes[2].clone();
        hit(center, center + point(px(1.), px(1.)), w, cx);
        check(
            &mut log,
            s.read(cx).board.nodes[2] == original && s.read(cx).dirty_count() == 0,
            "sub-threshold pointer jitter never commits a movement",
        )?;
        let shift_by = s.read(cx).board.view.z as f32 * (s.read(cx).board.nodes[2].y as f32 - 2.);
        let snap_to = center - point(px(0.), px(shift_by));
        hit(center, snap_to, w, cx);
        check(
            &mut log,
            s.read(cx).board.nodes[2].y == 0. && s.read(cx).snap_result.is_none(),
            "snap commits the edge shown during drag and clears the guide",
        )?;
        key("ctrl-z", w, cx);
        change(s, Cmd::Snap, w, cx);
        hit(center, snap_to, w, cx);
        check(
            &mut log,
            (s.read(cx).board.nodes[2].y - 2.).abs() < 0.01,
            "disabled snapping keeps unrounded pointer motion",
        )?;
        key("ctrl-z", w, cx);
        let dest = center + point(px(33.), px(47.));
        hit(center, dest, w, cx);
        let calc = node(2, false, cx);
        check(
            &mut log,
            (f32::from(calc.x) - f32::from(dest.x)).abs() < 0.01
                && (f32::from(calc.y) - f32::from(dest.y)).abs() < 0.01,
            "drag maps to pointer",
        )?;
        write_png(&self.output.join("drag.png"), &pixels(w)?)?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            s.read(cx).board.nodes[2] == original,
            "undo drag via key",
        )?;
        key("ctrl-y", w, cx);
        check(
            &mut log,
            s.read(cx).board.nodes[2] != original,
            "redo drag via key",
        )?;
        key("ctrl-z", w, cx);
        change(s, Cmd::Snap, w, cx);
        let from = node(0, true, cx);
        let to = node(2, false, cx);
        hit(from, to, w, cx);
        check(
            &mut log,
            s.read(cx).board.counts() == (5, 3),
            "detach via port drag",
        )?;
        hit(from, to, w, cx);
        check(
            &mut log,
            s.read(cx).board.counts() == (5, 4),
            "reconnect via port drag",
        )?;
        let target = first;
        let anchor = s.read(cx).board.view.world(s.read(cx).local(target));
        let before = s.read(cx).board.view;
        send(
            PlatformInput::Scroll(ScrollEvent {
                position: target,
                delta: ScrollDelta::Lines(point(0., 3.)),
                ..Default::default()
            }),
            w,
            cx,
        );
        let after = s.read(cx).board.view;
        let fixed = after.world(s.read(cx).local(target));
        check(
            &mut log,
            after.z > before.z
                && (fixed[0] - anchor[0]).abs() < 0.01
                && (fixed[1] - anchor[1]).abs() < 0.01,
            "wheel retains camera anchor",
        )?;
        let origin = s.read(cx).origin;
        let a = pos(origin[0] + 30., origin[1] + 22.);
        key("h", w, cx);
        hit(a, a + point(px(17.), px(10.)), w, cx);
        key("v", w, cx);
        check(
            &mut log,
            (s.read(cx).board.view.x - after.x).abs() > 0.1,
            "pan via background drag",
        )?;
        key("f", w, cx);
        check(&mut log, s.read(cx).board.snap_fit, "fit via key")?;
        let add = pos(31., 214.);
        hit(add, add, w, cx);
        check(
            &mut log,
            s.read(cx).board.counts() == (6, 4),
            "tool rail adds a card",
        )?;
        key("ctrl-d", w, cx);
        check(&mut log, s.read(cx).board.counts().0 == 7, "duplicate card")?;
        key("delete", w, cx);
        check(&mut log, s.read(cx).board.counts().0 == 6, "delete card")?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            s.read(cx).board.counts().0 == 7,
            "restore deleted card",
        )?;
        let field = s.read(cx).editor.clone();
        let count = s.read(cx).board.counts();
        key("f2", w, cx);
        check(
            &mut log,
            s.read(cx).inline && field.read(cx).focus_handle(cx).is_focused(w),
            "focus GPUI editor on card",
        )?;
        key("3", w, cx);
        key("backspace", w, cx);
        check(
            &mut log,
            s.read(cx).board.scale == 0 && s.read(cx).board.counts() == count,
            "editing shields canvas from number and delete keys",
        )?;
        key("escape", w, cx);
        check(
            &mut log,
            !s.read(cx).inline
                && field.read(cx).value().as_ref() == s.read(cx).board.current().unwrap().name,
            "cancel inline editing",
        )?;
        key("f2", w, cx);
        field.update(cx, |input, c| input.set_value("暮色山岚", w, c));
        for press_escape in [false, true] {
            change(s, Cmd::Help, w, cx);
            if press_escape {
                key("escape", w, cx)
            } else {
                change(s, Cmd::Dismiss, w, cx)
            }
            check(
                &mut log,
                !s.read(cx).help
                    && s.read(cx).inline
                    && field.read(cx).value().as_ref() == "暮色山岚"
                    && field.read(cx).focus_handle(cx).is_focused(w),
                if press_escape {
                    "Escape closes help first and keeps the active title draft"
                } else {
                    "closing help restores inline editing without losing the draft"
                },
            )?;
        }
        draw(w, cx);
        change(s, Cmd::Rename, w, cx);
        check(
            &mut log,
            s.read(cx)
                .board
                .current()
                .is_some_and(|n| n.name == "暮色山岚"),
            "commit Chinese name via input state",
        )?;
        let saved = s.read(cx).board.current().cloned();
        change(s, Cmd::Panel, w, cx);
        check(&mut log, !s.read(cx).panel, "collapse property inspector")?;
        change(s, Cmd::Panel, w, cx);
        draw(w, cx);
        check(&mut log, s.read(cx).panel, "expand property inspector")?;
        key("3", w, cx);
        check(
            &mut log,
            s.read(cx).board.scale == 3 && s.read(cx).board.counts() == (5000, 20000),
            "switch to 5k graph",
        )?;
        key("0", w, cx);
        check(
            &mut log,
            s.read(cx).board.view.z == 1.,
            "switch to 1:1 detail",
        )?;
        key("5", w, cx);
        check(
            &mut log,
            s.read(cx).board.current() == saved.as_ref() && s.read(cx).board.can_undo(),
            "restore edits on tab switch",
        )?;
        field.update(cx, |input, c| input.set_value("保留这条未提交的编辑", w, c));
        draw(w, cx);
        key("b", w, cx);
        check(
            &mut log,
            s.read(cx).live.is_some(),
            "begin in-app benchmark",
        )?;
        for _ in 0..16 {
            draw(w, cx);
        }
        key("escape", w, cx);
        check(
            &mut log,
            s.read(cx).live.is_none() && s.read(cx).board.current() == saved.as_ref(),
            "cancel experiment without losing edits",
        )?;
        check(
            &mut log,
            field.read(cx).value().as_ref() == "保留这条未提交的编辑",
            "restore uncommitted draft",
        )?;
        key("b", w, cx);
        for _ in 0..330 {
            if s.read(cx).live.is_none() {
                break;
            }
            draw(w, cx);
        }
        check(
            &mut log,
            s.read(cx)
                .results
                .as_ref()
                .is_some_and(|(_, times)| times.iter().all(|t| t.len() == 60))
                && s.read(cx).board.current() == saved.as_ref(),
            "complete all 4 traces and restore previous graph",
        )?;
        key("escape", w, cx);
        check(
            &mut log,
            s.read(cx).results.is_none() && s.read(cx).brush.errors == 0,
            "dismiss results and verify no image errors",
        )?;
        change(s, Cmd::Scale(4), w, cx);
        draw(w, cx);
        check(
            &mut log,
            s.read(cx).brush.last.texture_reused,
            "unchanged overview reuses texture",
        )?;
        let index = s.read(cx).board.selection.unwrap();
        let start = node(index, false, cx);
        let target = start + point(px(62.), px(44.));
        let overview_zoom = s.read(cx).board.view.z as f32;
        hit(start, target, w, cx);
        let assisted = node(index, false, cx);
        let dx = f32::from(assisted.x - target.x);
        let dy = f32::from(assisted.y - target.y);
        writeln!(
            File::create_new(self.output.join("snap.txt"))?,
            "zoom={overview_zoom} offset_screen=({dx},{dy}) offset_world=({},{})",
            dx / overview_zoom,
            dy / overview_zoom
        )?;
        check(
            &mut log,
            dx.abs() <= 6. * overview_zoom + 0.001 && dy.abs() <= 6. * overview_zoom + 0.001,
            "overview snap displacement stays within six world units on both axes",
        )?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            node(index, false, cx) == start,
            "undo restores the original card after overview snap",
        )?;
        change(s, Cmd::Snap, w, cx);
        let capture_before = pixels(w)?;
        send(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: start,
                click_count: 1,
                ..Default::default()
            }),
            w,
            cx,
        );
        send(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: target,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
            w,
            cx,
        );
        check(
            &mut log,
            s.read(cx).brush.last.texture_reused
                && s.read(cx).brush.last.nodes == 10000
                && s.read(cx).brush.last.edges == 40000,
            "overview drag reuses only the stable backdrop",
        )?;
        let current = node(index, false, cx);
        check(
            &mut log,
            (f32::from(current.x) - f32::from(target.x)).abs() < 0.01
                && (f32::from(current.y) - f32::from(target.y)).abs() < 0.01,
            "selected overview card follows the mouse exactly with snapping off",
        )?;
        let dragged = pixels(w)?;
        let gold = |image: &RgbaImage, at: Point<Pixels>| {
            let scale = w.scale_factor();
            let x = (f32::from(at.x) * scale) as i32;
            let y = (f32::from(at.y) * scale) as i32;
            let d = (scale * 5.8).ceil() as i32;
            let mut count = 0;
            for j in y - d..=y + d {
                for i in x - d..=x + d {
                    let p = image.get_pixel(i as u32, j as u32).0;
                    // Exclude ordinary amber card accents (EDBE78). Only count
                    // solid gold selection pixels, never the antialiased fringe.
                    if p[0..3] == [0xff, 0xcf, 0x65] {
                        count += 1;
                    }
                }
            }
            count
        };
        write_png(&self.output.join("overview-start.png"), &capture_before)?;
        write_png(&self.output.join("overview-drag.png"), &dragged)?;
        writeln!(
            File::create_new(self.output.join("outline.txt"))?,
            "start={start:?}, target={target:?}, before={}, after={}, remaining={}",
            gold(&capture_before, start),
            gold(&dragged, target),
            gold(&dragged, start)
        )?;
        check(
            &mut log,
            gold(&capture_before, start) > 4
                && gold(&dragged, target) > 4
                && gold(&dragged, start) == 0,
            "GPU readback moves gold outline with no ghost at old position",
        )?;
        send(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: target,
                click_count: 1,
                ..Default::default()
            }),
            w,
            cx,
        );
        check(
            &mut log,
            node(index, false, cx) == current,
            "overview release has no displacement from the last rendered preview",
        )?;
        change(s, Cmd::Snap, w, cx);
        key("ctrl-z", w, cx);
        check(
            &mut log,
            node(index, false, cx) == start,
            "undo restores original overview position",
        )?;
        let original_count = s.read(cx).board.counts();
        change(s, Cmd::Remove, w, cx);
        check(
            &mut log,
            !s.read(cx).brush.last.texture_reused
                && s.read(cx).brush.last.nodes == original_count.0 - 1,
            "invalidate cached texture after deletion",
        )?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            s.read(cx).brush.last.nodes == 10000 && s.read(cx).brush.last.edges == 40000,
            "undo returns full 10k overview",
        )?;

        // Document workflow: dispatch ordinary keys into the native field, and
        // inject only the system picker's result. The OS chooser is not driven.
        key("5", w, cx);
        key("ctrl-n", w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Confirm(Intent::New)),
            "Ctrl+N protects the unsaved working project",
        )?;
        write_png(&self.output.join("discard.png"), &pixels(w)?)?;
        let before = s.read(cx).board.encode()?;
        key("escape", w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::None) && s.read(cx).board.encode()? == before,
            "escape preserves dirty graph including its selection",
        )?;
        key("ctrl-n", w, cx);
        change(s, Cmd::File(FileCmd::Discard), w, cx);
        check(
            &mut log,
            s.read(cx).board.counts() == (0, 0) && s.read(cx).dirty_count() == 0,
            "explicit discard creates a clean blank document",
        )?;
        write_png(&self.output.join("blank.png"), &pixels(w)?)?;
        key("t", w, cx);
        let body = s.read(cx).body.clone();
        let name = s.read(cx).board.current().unwrap().name.clone();
        body.update(cx, |i, c| {
            i.focus(w, c);
            i.set_value("山边的风\n", w, c);
            let end = i.value().encode_utf16().count();
            i.replace_and_mark_text_in_range(Some(end..end), "xingmang", Some(8..8), w, c);
        });
        draw(w, cx);
        change(s, Cmd::Remove, w, cx);
        check(
            &mut log,
            s.read(cx).composing(cx)
                && s.read(cx).board.counts() == (1, 0)
                && s.read(cx).board.current().unwrap().name == name,
            "preedit blocks destructive canvas actions",
        )?;
        body.update(cx, |i, c| i.replace_text_in_range(None, "星芒", w, c));
        draw(w, cx);
        let expected = body.read(cx).value().to_string();
        check(
            &mut log,
            expected == "山边的风\n星芒" && !s.read(cx).composing(cx),
            "multiline field commits Unicode preedit without pinyin",
        )?;
        key("ctrl-enter", w, cx);
        check(
            &mut log,
            s.read(cx)
                .board
                .current()
                .is_some_and(|n| n.text == expected),
            "Ctrl+Enter applies the full node body",
        )?;
        write_png(&self.output.join("text.png"), &pixels(w)?)?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            s.read(cx)
                .board
                .current()
                .is_some_and(|n| n.text != expected),
            "one undo restores the full body",
        )?;
        key("ctrl-y", w, cx);
        let abort_close = s.update(cx, |app, c| !app.should_close(w, c));
        check(
            &mut log,
            abort_close && matches!(s.read(cx).files.dialog, Dialog::Confirm(Intent::Close)),
            "dirty window close requires an explicit decision",
        )?;
        key("escape", w, cx);
        s.update(cx, |app, c| {
            app.files.dialog = Dialog::Busy("等待选择文件");
            app.picker_ended(true, c);
        });
        check(
            &mut log,
            s.read(cx).dirty_count() == 1
                && s.read(cx).project().path().is_none()
                && s.read(cx)
                    .board
                    .current()
                    .is_some_and(|n| n.text == expected),
            "picker cancellation retains the title, pending edits, and document identity",
        )?;
        let busy = s.update(cx, |app, c| {
            app.files.dialog = Dialog::Busy("正在写入");
            app.exec(Cmd::File(FileCmd::SaveAs), w, c);
            app.exec(Cmd::Remove, w, c);
            !app.should_close(w, c)
        });
        check(
            &mut log,
            busy && matches!(s.read(cx).files.dialog, Dialog::Busy(_))
                && s.read(cx).board.counts() == (1, 0),
            "in-flight save rejects duplicate save, delete and close",
        )?;
        let dir = fs::canonicalize(&self.output)?;
        let path = dir.join("山海 来信.xmcanvas");
        let result = s
            .read(cx)
            .project()
            .write(&s.read(cx).board.snapshot(), Some(path.clone()));
        s.update(cx, |app, c| app.accept_saved(result, None, w, c));
        draw(w, cx);
        check(
            &mut log,
            s.read(cx).dirty_count() == 0 && s.read(cx).project().path() == Some(path.as_path()),
            "completed save updates the correct document only",
        )?;
        let loaded = Loaded::open(&path, false);
        s.update(cx, |app, c| app.accept_loaded(loaded, w, c));
        draw(w, cx);
        check(
            &mut log,
            s.read(cx)
                .board
                .current()
                .is_some_and(|n| n.text == expected)
                && body.read(cx).value().as_ref() == expected,
            "disk round-trip updates the multiline inspector",
        )?;
        key("i", w, cx);
        let modified_bytes = b"another writer";
        fs::write(&path, modified_bytes)?;
        let result = s
            .read(cx)
            .project()
            .write(&s.read(cx).board.snapshot(), None);
        s.update(cx, |app, c| {
            app.accept_saved(result, Some(Intent::New), w, c)
        });
        draw(w, cx);
        check(
            &mut log,
            matches!(
                s.read(cx).files.dialog,
                Dialog::Report {
                    save_copy: true,
                    ..
                }
            ) && s.read(cx).dirty_count() == 1
                && fs::read(&path)? == modified_bytes
                && s.read(cx).board.counts() == (2, 0),
            "external changes block save-and-replace without losing unsaved edits",
        )?;
        write_png(&self.output.join("conflict.png"), &pixels(w)?)?;
        key("escape", w, cx);
        let old = dir.join("湖畔.json");
        fs::write(&old, include_bytes!("../../../examples/lake.json"))?;
        s.update(cx, |app, c| {
            app.accept_loaded(Loaded::open(&old, true), w, c)
        });
        draw(w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Review(..))
                && s.read(cx).board.counts() == (2, 0),
            "import preview does not replace the working board",
        )?;
        write_png(&self.output.join("import.png"), &pixels(w)?)?;
        key("escape", w, cx);
        check(
            &mut log,
            s.read(cx).project().path() == Some(path.as_path())
                && s.read(cx).dirty_count() == 1
                && s.read(cx).board.counts() == (2, 0),
            "canceling import preserves the current edited graph and file identity",
        )?;
        s.update(cx, |app, c| {
            app.accept_loaded(Loaded::open(&old, true), w, c);
            if let Dialog::Review(_, since) = &mut app.files.dialog {
                *since -= std::time::Duration::from_secs(601);
            }
        });
        change(s, Cmd::File(FileCmd::AcceptCopy), w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Report { .. })
                && s.read(cx).project().path() == Some(path.as_path())
                && s.read(cx).board.counts() == (2, 0),
            "an expired preview is rejected without discarding edits",
        )?;
        key("escape", w, cx);
        change(s, Cmd::File(FileCmd::AcceptCopy), w, cx);
        check(
            &mut log,
            s.read(cx).project().path() == Some(path.as_path()),
            "a discarded preview cannot be reused",
        )?;
        s.update(cx, |app, c| {
            app.accept_loaded(Loaded::open(&old, true), w, c)
        });
        change(s, Cmd::File(FileCmd::AcceptCopy), w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::None)
                && s.read(cx).dirty_count() == 1
                && s.read(cx).project().path().is_none()
                && s.read(cx).board.counts() == (3, 2),
            "only explicit confirmation loads an independent unsaved copy",
        )?;
        let missing = node(2, false, cx);
        hit(missing, missing, w, cx);
        check(
            &mut log,
            s.read(cx).board.current().is_some_and(|n| n.missing_media),
            "legacy image node is marked missing and remains selectable",
        )?;
        write_png(&self.output.join("placeholder.png"), &pixels(w)?)?;
        let before_inspect = s.read(cx).board.content_id();
        change(s, Cmd::File(FileCmd::Inspect), w, cx);
        check(
            &mut log,
            matches!(&s.read(cx).files.dialog,Dialog::Inspection{report,..}
            if report.node_count==3 && report.edge_count==2 && report.issues.iter().any(|e|e.node==2)),
            "local inspection identifies the missing image in an imported workflow",
        )?;
        write_png(&self.output.join("flow.png"), &pixels(w)?)?;
        change(s, Cmd::File(FileCmd::InspectThrough), w, cx);
        check(
            &mut log,
            matches!(&s.read(cx).files.dialog,Dialog::Inspection{report,..} if report.node_count==3),
            "upstream view includes both dependencies of the selected preview",
        )?;
        change(s, Cmd::File(FileCmd::Locate(0)), w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::None)
                && s.read(cx).board.selection == Some(0)
                && s.read(cx).board.content_id() == before_inspect,
            "jumping to a node does not edit the graph",
        )?;
        change(s, Cmd::File(FileCmd::InspectFrom), w, cx);
        change(s, Cmd::File(FileCmd::Locate(2)), w, cx);
        check(
            &mut log,
            s.read(cx).board.selection == Some(2)
                && s.read(cx).board.content_id() == before_inspect,
            "downstream review navigates back to the missing image",
        )?;
        change(s, Cmd::Fit, w, cx);
        change(s, Cmd::Picture(1), w, cx);
        key("ctrl-z", w, cx);
        check(
            &mut log,
            s.read(cx).board.current().is_some_and(|n| n.missing_media),
            "undo restores the offline media placeholder",
        )?;
        // Use the same synthetic full-size artwork offered in the inspector.
        let photo = dir.join("sample.png");
        File::create_new(&photo)?.write_all(&crate::paint::example_png(0)?)?;
        let original_bytes = fs::read(&photo)?;
        let image = crate::studio::read_picture(&photo).map_err(Error::other)?;
        let id = image.id().to_owned();
        let (ow, oh) = image.size();
        check(
            &mut log,
            (ow, oh) == (1280, 720),
            "the example is drawn at working resolution, independent of the screen",
        )?;
        let rotated = image
            .transform(xingmang_media::Transform::Rotate90)
            .map_err(Error::other)?;
        s.update(cx, |app, c| app.accept_picture(Ok(image), w, c));
        draw(w, cx);
        check(
            &mut log,
            s.read(cx)
                .board
                .current()
                .is_some_and(|n| !n.missing_media && n.media_id.as_deref() == Some(id.as_str())),
            "a local PNG replaces only the selected placeholder",
        )?;
        write_png(&self.output.join("picture.png"), &pixels(w)?)?;
        use crate::studio::crop::Aspect;
        use crate::ui::crop::Adjust;
        change(s, Cmd::File(FileCmd::EditPhoto), w, cx);
        let adjust = |cmd, w: &mut Window, cx: &mut App| {
            s.update(cx, |app, c| app.photo_action(cmd, w, c));
            draw(w, cx);
        };
        adjust(Adjust::Ratio(Aspect::Square), w, cx);
        let photo_at = |x: f32, y: f32, c: &App| -> gpui::Result<Point<Pixels>> {
            let Dialog::Photo(editor) = &s.read(c).files.dialog else {
                return Err(Error::other("no photo editor").into());
            };
            editor
                .probe_at(x, y)
                .ok_or_else(|| Error::other("no image surface").into())
        };
        let half = (ow - oh) as f32 / (2. * ow as f32);
        hit(
            photo_at(half, 0., cx)?,
            photo_at(half + 0.12, 0.15, cx)?,
            w,
            cx,
        );
        let Dialog::Photo(editor) = &s.read(cx).files.dialog else {
            return Err(Error::other("crop dialog closed unexpectedly").into());
        };
        let crop = editor.frame.rect;
        check(
            &mut log,
            crop.width == crop.height
                && crop.height < oh
                && editor.output(cx) == Some((crop.width, crop.height)),
            "corner drag keeps the chosen aspect and updates the pixel target",
        )?;
        write_png(&self.output.join("crop.png"), &pixels(w)?)?;
        let operation = editor.operation(cx).map_err(Error::other)?;
        let cropped = operation
            .apply(s.read(cx).selected_picture().unwrap())
            .map_err(Error::other)?;
        check(
            &mut log,
            cropped.size() == (crop.width, crop.height) && cropped.mime() == "image/png",
            "crop operation produces the selected full-resolution PNG",
        )?;
        s.update(cx, |app, c| app.accept_transform(&id, Ok(cropped), w, c));
        draw(w, cx);
        key("ctrl-z", w, cx);
        check(
            &mut log,
            s.read(cx)
                .selected_picture()
                .is_some_and(|pic| pic.id() == id),
            "crop is one reversible document edit",
        )?;
        change(s, Cmd::File(FileCmd::EditPhoto), w, cx);
        adjust(Adjust::Grid, w, cx);
        adjust(Adjust::Columns(1), w, cx);
        let last = photo_at(0.85, 0.76, cx)?;
        hit(last, last, w, cx);
        let Dialog::Photo(editor) = &s.read(cx).files.dialog else {
            return Err(Error::other("grid dialog closed unexpectedly").into());
        };
        let tile = editor.frame.current_tile().map_err(Error::other)?;
        let cut = editor
            .operation(cx)
            .map_err(Error::other)?
            .apply(s.read(cx).selected_picture().unwrap())
            .map_err(Error::other)?;
        check(
            &mut log,
            editor.frame.tile == Some(5)
                && tile.x + tile.width == ow
                && tile.y + tile.height == oh
                && cut.size() == (ow - ow * 2 / 3, oh - oh / 2),
            "last tile includes the bottom right pixel on an uneven grid",
        )?;
        write_png(&self.output.join("slice.png"), &pixels(w)?)?;
        key("escape", w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::None)
                && s.read(cx)
                    .selected_picture()
                    .is_some_and(|pic| pic.original() == original_bytes.as_slice())
                && fs::read(&photo)? == original_bytes,
            "cancelling a grid edit leaves the source file and board untouched",
        )?;
        let save_path = dir.join("山海 图片");
        let written = crate::studio::export_to(save_path, s.read(cx).selected_picture().unwrap())
            .map_err(Error::other)?;
        check(
            &mut log,
            written.extension().is_some_and(|e| e == "png")
                && fs::read(&written)? == original_bytes,
            "image export uses original bytes and adds the missing extension",
        )?;
        check(
            &mut log,
            crate::studio::export_to(written.clone(), &rotated).is_err()
                && fs::read(&written)? == original_bytes
                && crate::studio::export_to(dir.join("错误格式.jpg"), &rotated).is_err(),
            "export never overwrites existing photos or labels PNG data as JPEG",
        )?;
        s.update(cx, |app, c| app.accept_transform(&id, Ok(rotated), w, c));
        draw(w, cx);
        check(
            &mut log,
            s.read(cx)
                .selected_picture()
                .is_some_and(|p| p.size() == (oh, ow))
                && fs::read(&photo)? == original_bytes,
            "rotating the selected picture switches its full resolution without touching the on-disk original",
        )?;
        write_png(&self.output.join("rotated.png"), &pixels(w)?)?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            s.read(cx)
                .selected_picture()
                .is_some_and(|p| p.id() == id && p.original() == original_bytes.as_slice()),
            "undoing a rotation restores byte-for-byte original",
        )?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            s.read(cx)
                .board
                .current()
                .is_some_and(|n| n.missing_media && n.media_id.is_none()),
            "undo removes the new photo without losing the placeholder",
        )?;
        key("ctrl-y", w, cx);
        let dest = dir.join("含有原图.xmcanvas");
        let saved = s
            .read(cx)
            .project()
            .write(&s.read(cx).board.snapshot(), Some(dest.clone()));
        s.update(cx, |app, c| app.accept_saved(saved, None, w, c));
        let reopened = Loaded::open(&dest, false).map_err(Error::other)?;
        check(
            &mut log,
            reopened
                .board
                .picture(&id)
                .is_some_and(|p| p.original() == original_bytes.as_slice()),
            "saving and reopening restores original image bytes",
        )?;
        s.update(cx, |app, c| app.accept_loaded(Ok(reopened), w, c));
        draw(w, cx);
        check(
            &mut log,
            s.read(cx)
                .board
                .current()
                .and_then(|n| s.read(cx).brush.preview(n))
                .is_some()
                && s.read(cx).brush.errors == 0,
            "restored photo has a usable GPUI texture",
        )?;
        s.update(cx, |app, c| {
            app.accept_picture(crate::studio::read_picture(&old), w, c)
        });
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Report { .. })
                && s.read(cx).board.picture(&id).is_some(),
            "invalid replacement keeps the existing photo",
        )?;
        key("escape", w, cx);
        change(s, Cmd::Picture(2), w, cx);
        check(
            &mut log,
            s.read(cx)
                .board
                .current()
                .is_some_and(|n| n.media_id.is_none() && !n.missing_media),
            "explicit switch to sample releases the active image reference",
        )?;
        let projects = dir.join("本次项目");
        fs::create_dir(&projects)?;
        // All directory operations in this exercise are limited to synthetic fixtures.
        fs::copy(&dest, projects.join("初夏湖畔.xmcanvas"))?;
        fs::copy(&dest, projects.join("初夏湖畔.xmcanvas.bak"))?;
        fs::copy(&old, projects.join("忽略这份文档.json"))?;
        let listing = xingmang_storage::list_projects(&projects);
        s.update(cx, |app, c| app.accept_folder(projects, listing, c));
        draw(w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Projects { .. })
                && s.read(cx)
                    .files
                    .folder
                    .as_ref()
                    .is_some_and(|(_, group)| group.entries.len() == 2),
            "project browser lists canvas and backup, omits arbitrary JSON",
        )?;
        write_png(&self.output.join("projects.png"), &pixels(w)?)?;
        let edited = s.read(cx).board.content_id();
        change(s, Cmd::File(FileCmd::Replace(Intent::Project(0))), w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Confirm(Intent::Project(0))),
            "opening from a folder protects the edited canvas with the same save prompt",
        )?;
        key("escape", w, cx);
        check(
            &mut log,
            s.read(cx).board.content_id() == edited
                && s.read(cx).dirty_count() == 1
                && s.read(cx).project().path() == Some(dest.as_path()),
            "canceling a project switch keeps the current document and dirty state",
        )?;
        // A contains the embedded photo. Saving B rotates A to the backup.
        // A restore request while C is dirty must not rotate B over A.
        let first = fs::read(&dest)?;
        let saved = s
            .read(cx)
            .project()
            .write(&s.read(cx).board.snapshot(), None);
        s.update(cx, |app, c| app.accept_saved(saved, None, w, c));
        let second = fs::read(&dest)?;
        let backup = xingmang_storage::backup_path(&dest);
        check(
            &mut log,
            first != second && fs::read(&backup)? == first,
            "an in-place update retains version A next to version B",
        )?;
        change(s, Cmd::Picture(0), w, cx);
        let group = xingmang_storage::list_projects(&dir).map_err(Error::other)?;
        let index = group
            .entries
            .iter()
            .position(|e| e.path == backup)
            .ok_or_else(|| Error::other("backup missing from folder"))?;
        s.update(cx, |app, c| app.accept_folder(dir.clone(), Ok(group), c));
        change(
            s,
            Cmd::File(FileCmd::Replace(Intent::Project(index))),
            w,
            cx,
        );
        check(
            &mut log,
            matches!(s.read(cx).files.dialog,Dialog::Confirm(Intent::Project(i)) if i==index)
                && s.read(cx).protect_backup(Intent::Project(index)),
            "version C requires Save As before restoring version A from the project list",
        )?;
        key("escape", w, cx);
        s.update(cx, |app, c| app.accept_path(backup.clone(), false, w, c));
        draw(w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Confirm(Intent::Open))
                && s.read(cx).protect_backup(Intent::Open),
            "a backup selected via File Open is protected in the same way",
        )?;
        write_png(&self.output.join("restore.png"), &pixels(w)?)?;
        let separate = dir.join("保护备份另存.xmcanvas");
        s.read(cx)
            .project()
            .write(&s.read(cx).board.snapshot(), Some(separate.clone()))
            .map_err(Error::other)?;
        check(
            &mut log,
            fs::read(&dest)? == second
                && fs::read(&backup)? == first
                && fs::read(&separate)? != second
                && Loaded::open(&backup, false)
                    .map_err(Error::other)?
                    .board
                    .picture(&id)
                    .is_some(),
            "A, B and C remain independent files and the original backup is restorable",
        )?;
        key("escape", w, cx);
        change(s, Cmd::File(FileCmd::Library), w, cx);
        change(s, Cmd::File(FileCmd::Replace(Intent::Initial)), w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Confirm(Intent::Initial)),
            "restoring the initial state never discards a newer dirty graph silently",
        )?;
        key("escape", w, cx);
        let restore = s
            .read(cx)
            .files
            .initial
            .clone()
            .ok_or_else(|| Error::other("lost initial version"))?
            .review();
        s.update(cx, |app, c| app.accept_loaded(restore, w, c));
        draw(w, cx);
        check(
            &mut log,
            matches!(&s.read(cx).files.dialog,Dialog::Review(loaded,_) if loaded.project.path().is_none()&&loaded.board.picture(&id).is_some()),
            "initial copy retains the first picture with no writable original path",
        )?;
        write_png(&self.output.join("initial.png"), &pixels(w)?)?;
        key("escape", w, cx);
        check(
            &mut log,
            fs::read(&dest)? == second
                && fs::read(&backup)? == first
                && s.read(cx).project().dirty(&s.read(cx).board),
            "cancelling the initial copy preserves the disk, backup and current edit",
        )?;
        change(s, Cmd::File(FileCmd::Tools), w, cx);
        let selected = s.read(cx).files.tools.len();
        change(
            s,
            Cmd::File(FileCmd::Toggle(xingmang_tool_planner::Tool::Grok)),
            w,
            cx,
        );
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Tools)
                && s.read(cx).files.tools.len() == selected + 1,
            "tool selection changes the offline plan",
        )?;
        write_png(&self.output.join("tools.png"), &pixels(w)?)?;
        change(
            s,
            Cmd::File(FileCmd::PreviewRealm(xingmang_account_core::Realm::Legacy)),
            w,
            cx,
        );
        check(
            &mut log,
            s.read(cx).files.preview_realm == xingmang_account_core::Realm::Legacy
                && s.read(cx).files.tools.len() == selected + 1,
            "realm planning does not change the tool selection",
        )?;
        write_png(&self.output.join("legacy-plan.png"), &pixels(w)?)?;
        check(
            &mut log,
            s.read(cx).files.detected.is_none() && !s.read(cx).files.detecting,
            "opening the tool planner and changing selection never scans the host",
        )?;
        // Populate the result view using a neutral synthetic response, never the host.
        s.update(cx, |app, c| {
            app.files.detected = Some(Default::default());
            c.notify()
        });
        draw(w, cx);
        write_png(&self.output.join("tools-result.png"), &pixels(w)?)?;
        key("escape", w, cx);
        change(s, Cmd::File(FileCmd::Library), w, cx);
        write_png(&self.output.join("library.png"), &pixels(w)?)?;
        change(s, Cmd::Scale(1), w, cx);
        key("i", w, cx);
        let abort_close = s.update(cx, |app, c| !app.should_close(w, c));
        check(
            &mut log,
            abort_close
                && s.read(cx).dirty_count() == 2
                && matches!(s.read(cx).files.dialog, Dialog::Confirm(Intent::Close)),
            "close accounts for dirty documents outside the active tab",
        )?;
        key("escape", w, cx);
        key("5", w, cx);
        check(
            &mut log,
            s.read(cx).board.counts() == (3, 2) && s.read(cx).brush.errors == 0,
            "return to exact working graph after tool and stress tabs",
        )?;
        // Re-enter a clean sample for group actions and search. Drive GPUI's
        // event path; no OS clipboard, global hotkeys or desktop automation.
        s.update(cx, |app, c| app.accept_loaded(Ok(Loaded::sample()), w, c));
        draw(w, cx);
        let first = node(0, false, cx);
        let center = node(2, false, cx);
        let modified_hit = |a: Point<Pixels>,
                            b: Point<Pixels>,
                            modifiers: Modifiers,
                            w: &mut Window,
                            c: &mut App| {
            send(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: a,
                    ..Default::default()
                }),
                w,
                c,
            );
            send(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: a,
                    click_count: 1,
                    modifiers,
                    ..Default::default()
                }),
                w,
                c,
            );
            if a != b {
                send(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: b,
                        pressed_button: Some(MouseButton::Left),
                        modifiers,
                    }),
                    w,
                    c,
                )
            }
            send(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: b,
                    click_count: 1,
                    modifiers,
                }),
                w,
                c,
            );
        };
        hit(first, first, w, cx);
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        modified_hit(center, center, shift, w, cx);
        check(
            &mut log,
            s.read(cx).ids() == [0, 2],
            "Shift click adds one card to the group",
        )?;
        modified_hit(first, first, shift, w, cx);
        check(
            &mut log,
            s.read(cx).ids() == [2],
            "Shift click removes a member without losing the primary",
        )?;
        let [x, y] = s.read(cx).origin;
        let corner = pos(x + 14., y + 12.);
        hit(corner, first, w, cx);
        check(
            &mut log,
            s.read(cx).ids().contains(&0) && !s.read(cx).ids().contains(&2),
            "marquee crosses a card and replaces the old selection",
        )?;
        modified_hit(center, center, shift, w, cx);
        let offset = point(px(27.), px(-16.));
        hit(center, center + offset, w, cx);
        let displacement = |a: Point<Pixels>, b: Point<Pixels>| {
            f32::from(a.x - b.x).abs() + f32::from(a.y - b.y).abs()
        };
        check(
            &mut log,
            displacement(node(2, false, cx), center + offset) < 0.04
                && displacement(node(0, false, cx), first + offset) < 0.04,
            "the entire selection translates equally",
        )?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            displacement(node(2, false, cx), center) < 0.04
                && displacement(node(0, false, cx), first) < 0.04,
            "one undo restores all card positions",
        )?;
        modified_hit(
            first,
            first + offset,
            Modifiers {
                alt: true,
                ..Default::default()
            },
            w,
            cx,
        );
        check(
            &mut log,
            s.read(cx).board.counts() == (6, 4) && displacement(node(0, false, cx), first) < 0.04,
            "Alt drag creates a copy without moving the original",
        )?;
        key("ctrl-z", w, cx);
        modified_hit(
            center,
            center + offset,
            Modifiers {
                alt: true,
                shift: true,
                ..Default::default()
            },
            w,
            cx,
        );
        check(
            &mut log,
            s.read(cx).board.counts() == (6, 6),
            "Shift Alt drag retains two external inputs without duplicating outputs",
        )?;
        key("ctrl-z", w, cx);
        key("ctrl-a", w, cx);
        check(
            &mut log,
            s.read(cx).ids().len() == 5,
            "select all includes all five visible cards",
        )?;
        write_png(&self.output.join("group.png"), &pixels(w)?)?;
        let before_layout: Vec<_> = s
            .read(cx)
            .board
            .visible_nodes()
            .map(|(_, n)| (n.x, n.y))
            .collect();
        change(
            s,
            Cmd::Select(crate::studio::SelectCmd::Layout(
                crate::board::LayoutMode::Smart,
            )),
            w,
            cx,
        );
        let graph = &s.read(cx).board.nodes;
        check(
            &mut log,
            graph[0].x + graph[0].w <= graph[2].x && graph[2].x + graph[2].w <= graph[3].x,
            "dependency layout puts upstream cards in earlier columns",
        )?;
        write_png(&self.output.join("layout.png"), &pixels(w)?)?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            s.read(cx)
                .board
                .visible_nodes()
                .map(|(_, n)| (n.x, n.y))
                .eq(before_layout),
            "undo restores the exact geometry after layout",
        )?;
        key("ctrl-a", w, cx);

        change(
            s,
            Cmd::Select(crate::studio::SelectCmd::Arrange(
                crate::board::Arrangement::Left,
            )),
            w,
            cx,
        );
        let left = s.read(cx).board.nodes[0].x;
        check(
            &mut log,
            s.read(cx).board.visible_nodes().all(|(_, n)| n.x == left),
            "align all cards on their left edge",
        )?;
        key("ctrl-z", w, cx);
        key("ctrl-a", w, cx);
        key("ctrl-c", w, cx);
        key("ctrl-v", w, cx);
        check(
            &mut log,
            s.read(cx).ids().len() == 5 && s.read(cx).board.counts() == (10, 8),
            "window-local paste reproduces internal links",
        )?;
        key("delete", w, cx);
        check(
            &mut log,
            s.read(cx).board.counts() == (5, 4) && !s.read(cx).multi.active(),
            "batch deletion retires only the pasted subgraph",
        )?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            s.read(cx).board.counts() == (10, 8),
            "one undo restores the removed subgraph",
        )?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            s.read(cx).board.counts() == (5, 4) && !s.read(cx).project().dirty(&s.read(cx).board),
            "undo of paste returns to the clean sample",
        )?;
        key("ctrl-f", w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Find) && !s.read(cx).finder.is_quick(),
            "Ctrl F opens find",
        )?;
        let query = |q: &str, w: &mut Window, cx: &mut App| {
            s.update(cx, |app, c| app.set_find_query(q, w, c));
            draw(w, cx);
        };
        key("tab", w, cx);
        key("shift-tab", w, cx);
        key("delete", w, cx);
        check(
            &mut log,
            s.read(cx).board.counts() == (5, 4)
                && !s.read(cx).editing(w, cx)
                && matches!(s.read(cx).files.dialog, Dialog::Find),
            "Tab and Delete stay in search, leaving the canvas alone",
        )?;
        query("绝对没有这段搜索结果", w, cx);
        key("enter", w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Find)
                && s.read(cx).finder.result_count() == 0,
            "Enter with no results keeps the current graph",
        )?;
        query("薄雾", w, cx);
        check(
            &mut log,
            s.read(cx).finder.selected_index() == Some(0),
            "Chinese search finds a node by name or body",
        )?;
        write_png(&self.output.join("find.png"), &pixels(w)?)?;
        key("enter", w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::None)
                && s.read(cx).board.selection == Some(0),
            "Enter navigates to the chosen result",
        )?;
        key("ctrl-k", w, cx);
        check(
            &mut log,
            s.read(cx).finder.is_quick() && s.read(cx).finder.result_count() == 4,
            "quick add offers all native card types",
        )?;
        key("down", w, cx);
        key("enter", w, cx);
        check(
            &mut log,
            s.read(cx).board.counts() == (6, 4)
                && s.read(cx)
                    .board
                    .current()
                    .is_some_and(|n| n.kind == crate::board::Kind::Image),
            "quick add commits exactly one image via keyboard",
        )?;
        key("ctrl-z", w, cx);
        key("1", w, cx);
        key("ctrl-f", w, cx);
        query("文本", w, cx);
        check(
            &mut log,
            s.read(cx).finder.result_count() == 250
                && s.read(cx).finder.selected_index() == Some(0),
            "large-board type search returns all pages",
        )?;
        key("pagedown", w, cx);
        check(
            &mut log,
            s.read(cx).finder.selected_index() == Some(80),
            "page down selects the first item on the next page",
        )?;
        key("end", w, cx);
        check(
            &mut log,
            s.read(cx).finder.selected_index() == Some(996),
            "End selects the last result",
        )?;
        key("escape", w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::None),
            "Escape dismisses find",
        )?;
        key("5", w, cx);
        key("ctrl-l", w, cx);
        check(
            &mut log,
            s.read(cx).board.snap_fit && s.read(cx).board.counts() == (5, 4),
            "Ctrl L arranges the entire graph without changing links",
        )?;
        s.update(cx, |app, c| app.accept_loaded(Ok(Loaded::blank()), w, c));
        draw(w, cx);
        let [ox, oy] = s.read(cx).origin;
        let blank = pos(ox + 164., oy + 130.);
        let location = s.read(cx).board.view.world(s.read(cx).local(blank));
        send(
            PlatformInput::MouseDown(MouseDownEvent {
                position: blank,
                button: MouseButton::Left,
                click_count: 2,
                ..Default::default()
            }),
            w,
            cx,
        );
        send(
            PlatformInput::MouseUp(MouseUpEvent {
                position: blank,
                button: MouseButton::Left,
                click_count: 2,
                ..Default::default()
            }),
            w,
            cx,
        );
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Find) && s.read(cx).finder.is_quick(),
            "double click on empty space opens quick add",
        )?;
        key("enter", w, cx);
        check(
            &mut log,
            s.read(cx)
                .board
                .current()
                .is_some_and(|n| n.center() == location),
            "an unobstructed double-click inserts at the indicated world position",
        )?;
        let first = s.read(cx).board.current().unwrap().clone();
        change(s, Cmd::InsertAt(crate::board::Kind::Image, location), w, cx);
        check(
            &mut log,
            s.read(cx)
                .board
                .current()
                .is_some_and(|n| n.x + n.w + 28. <= first.x && n.y + n.h + 28. <= first.y),
            "a second card at the same position avoids overlap by the original gap",
        )?;
        // Never run these interactions against a user's open canvas or old files.
        s.update(cx, |app, c| app.accept_loaded(Ok(Loaded::sample()), w, c));
        draw(w, cx);
        let positions = |app: &Studio| {
            app.board
                .visible_nodes()
                .map(|(_, n)| (n.x, n.y))
                .collect::<Vec<_>>()
        };
        let original_positions = positions(s.read(cx));
        key("ctrl-a", w, cx);
        key("ctrl-g", w, cx);
        let g = s
            .read(cx)
            .board
            .selection
            .ok_or(Error::other("missing group"))?;
        check(
            &mut log,
            s.read(cx).board.nodes[g].group_id.is_some()
                && s.read(cx).board.group_members(g).len() == 6
                && s.read(cx).board.counts() == (6, 4),
            "Ctrl G creates a structural group without losing any wires",
        )?;
        write_png(&self.output.join("grouped.png"), &pixels(w)?)?;
        let handle = node(g, false, cx);
        let moved = handle + point(px(24.), px(17.));
        hit(handle, moved, w, cx);
        let after = positions(s.read(cx));
        let dx = after[0].0 - original_positions[0].0;
        let dy = after[0].1 - original_positions[0].1;
        check(
            &mut log,
            dx > 0.
                && dy > 0.
                && after.iter().zip(&original_positions).all(|(end, start)| {
                    (end.0 - start.0 - dx).abs() < 0.000001
                        && (end.1 - start.1 - dy).abs() < 0.000001
                }),
            "dragging a title moves every group member by the same offset",
        )?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            positions(s.read(cx)).starts_with(&original_positions),
            "one undo restores the entire group",
        )?;
        let header = node(g, false, cx);
        hit(header, header, w, cx);
        key("ctrl-shift-l", w, cx);
        check(
            &mut log,
            s.read(cx).board.is_locked(2) && !s.read(cx).board.nodes[2].locked,
            "children inherit the lock without losing their own editable state",
        )?;
        let locked = s.read(cx).board.content_id();
        let card = node(2, false, cx);
        hit(card, card + point(px(41.), px(15.)), w, cx);
        key("f2", w, cx);
        key("delete", w, cx);
        check(
            &mut log,
            !s.read(cx).inline
                && s.read(cx).board.content_id() == locked
                && s.read(cx).board.selection == Some(2),
            "locked child blocks drag, rename and delete",
        )?;
        change(s, Cmd::Select(crate::studio::SelectCmd::Parent), w, cx);
        check(
            &mut log,
            s.read(cx).board.selection == Some(g),
            "a child leads back to its lock owner",
        )?;
        key("ctrl-shift-l", w, cx);
        key("ctrl-shift-g", w, cx);
        check(
            &mut log,
            s.read(cx).ids().len() == 5
                && positions(s.read(cx)) == original_positions
                && s.read(cx).board.counts() == (5, 4),
            "Ctrl Shift G promotes members and preserves coordinates",
        )?;
        let groups_path = dir.join("港口夜航.json");
        let groups_bytes = include_bytes!("../../../examples/groups.json");
        fs::write(&groups_path, groups_bytes)?;
        s.update(cx, |app, c| {
            app.accept_loaded(Loaded::open(&groups_path, true), w, c)
        });
        change(s, Cmd::File(FileCmd::AcceptCopy), w, cx);
        let b = &s.read(cx).board;
        check(
            &mut log,
            b.counts() == (6, 2)
                && b.is_locked(2)
                && b.is_disabled(4)
                && b.nodes[2].parent_group == b.nodes[1].group_id
                && b.nodes[2].x == 86.
                && b.nodes[2].y == 148.,
            "nested import converts local positions to world space and restores both flags",
        )?;
        write_png(&self.output.join("harbor.png"), &pixels(w)?)?;
        key("ctrl-e", w, cx);
        key("ctrl-f", w, cx);
        check(
            &mut log,
            matches!(s.read(cx).files.dialog, Dialog::Outline),
            "resource tree keeps canvas shortcuts inside the modal",
        )?;
        s.update(cx, |app, c| app.set_outline_query("靠岸前", w, c));
        draw(w, cx);
        check(
            &mut log,
            s.read(cx).outline.row_count() == 3,
            "tree search keeps two parent headings visible",
        )?;
        write_png(&self.output.join("tree-search.png"), &pixels(w)?)?;
        key("end", w, cx);
        check(
            &mut log,
            s.read(cx).outline.selected_index() == Some(3),
            "tree navigation targets the original card index",
        )?;
        key("enter", w, cx);
        check(
            &mut log,
            s.read(cx).board.selection == Some(3)
                && matches!(s.read(cx).files.dialog, Dialog::None),
            "enter locates the searched node and exits the resource tree",
        )?;
        key("ctrl-e", w, cx);
        write_png(&self.output.join("outline.png"), &pixels(w)?)?;
        key("escape", w, cx);
        check(
            &mut log,
            s.read(cx).board.selection == Some(3)
                && matches!(s.read(cx).files.dialog, Dialog::None),
            "canceling the resource tree leaves the selected card unchanged",
        )?;
        key("ctrl-e", w, cx);
        key("left", w, cx);
        key("left", w, cx);
        check(
            &mut log,
            s.read(cx).outline.selected_index() == Some(1) && s.read(cx).outline.row_count() == 4,
            "left selects the parent then folds both children",
        )?;
        s.update(cx, |app, c| app.set_outline_query("靠岸前", w, c));
        draw(w, cx);
        check(
            &mut log,
            s.read(cx).outline.row_count() == 3,
            "search temporarily reveals the ancestry of a folded result",
        )?;
        s.update(cx, |app, c| app.set_outline_query("", w, c));
        draw(w, cx);
        check(
            &mut log,
            s.read(cx).outline.row_count() == 4,
            "clearing search restores the fold state",
        )?;
        key("home", w, cx);
        key("down", w, cx);
        key("shift-down", w, cx);
        key("enter", w, cx);
        check(
            &mut log,
            s.read(cx).ids() == [1, 4] && s.read(cx).board.selection == Some(4),
            "Shift range skips hidden descendants and focuses the active row",
        )?;
        s.update(cx, |app, c| app.jump_to(3, w, c));
        let newpath = dir.join("港口夜航.xmcanvas");
        let result = s
            .read(cx)
            .project()
            .write(&s.read(cx).board.snapshot(), Some(newpath.clone()));
        s.update(cx, |app, c| app.accept_saved(result, None, w, c));
        let reopened = Loaded::open(&newpath, false).map_err(Error::other)?;
        check(
            &mut log,
            reopened.board.nodes == s.read(cx).board.nodes
                && reopened.board.links == s.read(cx).board.links
                && fs::read(&groups_path)? == groups_bytes
                && reopened.board.is_locked(3)
                && reopened.board.is_disabled(4),
            "native grouped file reopens with identical data and unchanged original JSON",
        )?;
        s.update(cx, |app, c| app.accept_loaded(Ok(reopened), w, c));
        change(s, Cmd::Select(crate::studio::SelectCmd::Parent), w, cx);
        change(s, Cmd::Select(crate::studio::SelectCmd::Lock(false)), w, cx);
        change(
            s,
            Cmd::Select(crate::studio::SelectCmd::Disable(true)),
            w,
            cx,
        );
        change(s, Cmd::File(FileCmd::Inspect), w, cx);
        check(
            &mut log,
            matches!(&s.read(cx).files.dialog,Dialog::Inspection{report,..} if report.node_count==0 && report.edge_count==0 && report.skipped.len()==4)
                && s.read(cx).board.counts() == (6, 2),
            "disabled group is skipped by inspection while preserving wires",
        )?;
        write_png(&self.output.join("flow-skipped.png"), &pixels(w)?)?;
        change(s, Cmd::File(FileCmd::Locate(5)), w, cx);
        check(
            &mut log,
            s.read(cx).board.selection == Some(5),
            "a skipped successor leads back to the original node",
        )?;
        key("ctrl-z", w, cx);
        check(
            &mut log,
            !s.read(cx).board.is_disabled(2) && s.read(cx).board.is_disabled(4),
            "undo reenables the inner group without changing the dormant sibling",
        )?;
        Ok(())
    }
}
