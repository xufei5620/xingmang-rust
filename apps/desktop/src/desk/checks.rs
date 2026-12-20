//! Hidden, application-owned GPUI windows only. No global input or real data.
use super::*;
mod drafts;
use crate::probe::{draw, pixels, write_png};
use crate::studio::{Cmd, Dialog};
use std::{
    fs::File,
    io::{Error, Write},
    path::Path,
    time::Duration,
};

pub(super) struct Report<'a> {
    log: File,
    root: &'a Path,
}
impl Report<'_> {
    pub(super) fn test(&mut self, ok: bool, msg: &str) -> gpui::Result<()> {
        if !ok {
            return Err(Error::other(msg.to_string()).into());
        }
        writeln!(self.log, "OK {msg}")?;
        Ok(())
    }
    pub(super) fn capture(&self, name: &str, w: &mut Window, cx: &mut App) -> gpui::Result<()> {
        draw(w, cx);
        draw(w, cx);
        write_png(&self.root.join(format!("{name}.png")), &pixels(w)?)
    }
}
pub(super) fn key(k: &'static str, w: &mut Window, c: &mut App) {
    w.dispatch_keystroke(Keystroke::parse(k).expect("key"), c);
    draw(w, c)
}
pub(super) fn click(x: f32, y: f32, w: &mut Window, cx: &mut App) {
    let position = point(px(x), px(y));
    for event in [
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..Default::default()
        }),
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        }),
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        }),
    ] {
        w.dispatch_event(event, cx);
        draw(w, cx);
    }
}

async fn retry<T>(
    cx: &mut AsyncApp,
    mut read: impl FnMut(&mut App) -> Option<T>,
) -> gpui::Result<T> {
    for _ in 0..240 {
        if let Some(value) = cx.update(&mut read) {
            return Ok(value);
        }
        cx.background_executor()
            .timer(Duration::from_millis(10))
            .await;
    }
    Err(Error::other("native window timed out").into())
}
pub(crate) async fn run(root: &Path, dims: (f32, f32), cx: &mut AsyncApp) -> gpui::Result<()> {
    let mut report = Report {
        root,
        log: File::create_new(root.join("checks.txt"))?,
    };
    let (main, desk) = retry(cx, |c| windows::desk(c)).await?;
    let target = size(px(dims.0), px(dims.1));
    main.update(cx, |_, w, _| {
        if w.viewport_size() != target {
            w.resize(target)
        }
    })?;
    retry(cx, |c| {
        main.update(c, |_, w, _| (w.viewport_size() == target).then_some(()))
            .ok()
            .flatten()
    })
    .await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        report.capture("home", w, c)?;
        report.test(
            desk.read(c).nav.page() == Page::Home && desk.read(c).scan.is_none(),
            "start without a file scan",
        )?;
        report.test(!w.is_visible(), "native desk is not presented")?;
        click(34., 146., w, c);
        report.test(
            desk.read(c).nav.page() == Page::Create,
            "sidebar opens creation",
        )?;
        report.capture("create", w, c)?;
        let back = if cfg!(target_os = "macos") {
            "cmd-["
        } else {
            "alt-left"
        };
        key(back, w, c);
        report.test(desk.read(c).nav.page() == Page::Home, "keyboard back")?;
        let shortcut = if cfg!(target_os = "macos") {
            "cmd-k"
        } else {
            "ctrl-k"
        };
        key(shortcut, w, c);
        report.test(
            desk.read(c).command.active == Some(0),
            "open command palette",
        )?;
        report.capture("commands", w, c)?;
        key("up", w, c);
        report.test(
            desk.read(c).command.active == Some(desk.read(c).matches(c).len() - 1),
            "arrow wraps",
        )?;
        key("down", w, c);
        report.test(desk.read(c).command.active == Some(0), "arrow wraps to top")?;
        desk.read(c)
            .command
            .input
            .clone()
            .update(c, |f, c| f.set_value("／记录", w, c));
        draw(w, c);
        key("enter", w, c);
        report.test(
            desk.read(c).nav.page() == Page::History && desk.read(c).command.active.is_none(),
            "filter then enter record page",
        )?;
        report.capture("empty", w, c)?;
        desk.update(c, |s, c| s.load_examples(w, c));
        report.capture("records", w, c)?;
        report.test(
            desk.read(c).history.visible.total == 3,
            "opt-in demo has three records",
        )?;
        desk.update(c, |s, c| s.check_failed_read(w, c));
        report.test(
            desk.read(c).history.visible.total == 3,
            "failed imports preserve previous records",
        )?;
        desk.read(c)
            .history
            .input
            .clone()
            .update(c, |f, c| f.set_value("灯塔", w, c));
        desk.update(c, |s, c| s.filter_changed(c));
        report.test(
            desk.read(c).history.visible.total == 0,
            "metadata excludes the body",
        )?;
        desk.update(c, |s, c| {
            s.history.body = true;
            s.filter_changed(c)
        });
        report.test(
            desk.read(c).history.visible.total > 0,
            "opt-in message search",
        )?;
        desk.update(c, |s, c| s.show_record(0, w, c));
        report.capture("conversation", w, c)?;
        key("escape", w, c);
        report.test(desk.read(c).history.open.is_none(), "exit detail")?;
        desk.update(c, |s, c| s.clear_records(w, c));
        report.test(
            !desk.read(c).history.searchable()
                && desk.read(c).history.input.read(c).value().is_empty(),
            "clear preview and query",
        )?;
        desk.update(c, |s, c| s.visit(Page::Guide, w, c));
        report.capture("guide", w, c)?;
        for t in [Tool::Claude, Tool::Codex, Tool::Codex] {
            desk.update(c, |s, c| s.run(Target::Tool(t), w, c));
        }
        report.test(
            desk.read(c).selected.len() == 2 && desk.read(c).nav.page() == Page::Inspect,
            "tool plan avoids duplicates",
        )?;
        report.capture("inspect", w, c)?;
        account::probe::exercise(&desk, &mut report, w, c)
    })??;
    account::probe::registration(main, &desk, &mut report, cx)?;
    tools::proof::exercise(main, &desk, &mut report, root, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        desk.update(c, |s, c| s.visit(Page::Home, w, c));
        draw(w, c);
        click(dims.0 - 222., 31., w, c);
        report.test(
            desk.read(c).command.active.is_some(),
            "search button accepts pointer",
        )?;
        key("escape", w, c);
        report.test(desk.read(c).command.active.is_none(), "cancel search")?;
        if dims.0 < 1010. {
            click(110., 31., w, c);
            report.test(
                desk.read(c).drawer && !desk.read(c).compact_sidebar,
                "narrow drawer is transient",
            )?;
            report.capture("drawer", w, c)?;
            key("escape", w, c);
            report.test(!desk.read(c).drawer, "escape hides drawer")?;
        }
        for _ in 0..2 {
            desk.update(c, |s, c| s.run(Target::Canvas, w, c))
        }
        Ok(())
    })??;
    let (canvas, editor) = retry(cx, |c| windows::canvas(c)).await?;
    canvas.update(cx, |_, w, _| w.resize(target))?;
    retry(cx, |c| {
        canvas
            .update(c, |_, w, _| (w.viewport_size() == target).then_some(()))
            .ok()
            .flatten()
    })
    .await?;
    report.test(
        cx.update(|c| c.windows().len()) == 2,
        "double opening creates just one editor",
    )?;
    canvas.update(cx, |_, w, c| -> gpui::Result<()> {
        report.test(!w.is_visible(), "native editor is not presented")?;
        draw(w, c);
        editor.update(c, |s, c| {
            s.exec(Cmd::Insert(crate::board::Kind::Prompt), w, c)
        });
        draw(w, c);
        report.test(
            editor.read(c).dirty_count() == 1,
            "editor has unsaved content",
        )?;
        Ok(())
    })??;
    let count = cx.update(|c| editor.read(c).board.nodes.len());
    main.update(cx, |_, w, c| {
        desk.update(c, |s, c| s.run(Target::New, w, c))
    })?;
    canvas.update(cx, |_, w, c| -> gpui::Result<()> {
        report.test(
            matches!(editor.read(c).files.dialog, Dialog::Confirm(Intent::New)),
            "replace confirms dirty document",
        )?;
        report.capture("protect", w, c)?;
        Ok(())
    })??;
    main.update(cx, |_, w, c| {
        desk.update(c, |s, c| s.run(Target::Import, w, c))
    })?;
    canvas.update(cx, |_, w, c| -> gpui::Result<()> {
        report.test(
            matches!(editor.read(c).files.dialog, Dialog::Confirm(Intent::New)),
            "second request cannot overwrite pending confirmation",
        )?;
        editor.update(c, |s, c| s.exec(Cmd::Dismiss, w, c));
        report.test(
            editor.read(c).board.nodes.len() == count,
            "cancel preserves content",
        )?;
        Ok(())
    })??;
    main.update(cx, |_, w, _| w.remove_window())?;
    retry(cx, |c| windows::desk(c).is_none().then_some(())).await?;
    canvas.update(cx, |_, w, c| {
        draw(w, c);
        click(30., 32., w, c)
    })?;
    let (reopened, _) = retry(cx, |c| windows::desk(c)).await?;
    report.test(reopened != main, "desk reopens from canvas")?;
    report.test(
        cx.update(|c| {
            windows::canvas(c).is_some_and(|(handle, app)| {
                handle == canvas
                    && app.read(c).board.nodes.len() == count
                    && app.read(c).dirty_count() == 1
            })
        }),
        "reopened desk kept the original unsaved canvas",
    )?;
    drafts::exercise(&mut report, canvas, &editor, target, cx).await
}
