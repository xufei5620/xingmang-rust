//! Exercise actual disk writes and release/reopen of application-owned windows.
use super::*;
use crate::studio::{Studio, recovery::Recovery};
use xingmang_storage::drafts::Drafts;

const TEXT: &str = "海上的星光\n草稿恢复验证，按原样保留。";

fn action(
    win: AnyWindowHandle,
    app: &Entity<Studio>,
    cx: &mut AsyncApp,
    command: FileCmd,
) -> gpui::Result<()> {
    win.update(cx, |_, w, c| {
        app.update(c, |s, c| s.exec(Cmd::File(command), w, c));
        draw(w, c);
    })
}

pub(super) async fn exercise(
    report: &mut Report<'_>,
    canvas: AnyWindowHandle,
    editor: &Entity<Studio>,
    target: Size<Pixels>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let directory = report.root.join("recovery-fixture");
    std::fs::create_dir(&directory)?;
    let store = Drafts::new(directory.clone());
    let count = cx.update(|c| editor.read(c).board.nodes.len());
    canvas.update(cx, |_, w, c| {
        editor.update(c, |s, c| {
            s.recovery = Recovery::isolated(&directory);
            s.body.update(c, |input, c| input.set_value(TEXT, w, c));
        });
        draw(w, c)
    })?;
    retry(cx, |c| editor.read(c).recovery.protected().then_some(())).await?;
    report.test(
        cx.update(|c| editor.read(c).draft_changed(c)),
        "background snapshot does not commit live input",
    )?;
    report.test(
        store.list()?.is_empty(),
        "another editor cannot see an active draft",
    )?;
    canvas.update(cx, |_, w, c| -> gpui::Result<()> {
        report.capture("protected", w, c)?;
        editor.update(c, |s, c| -> gpui::Result<()> {
            report.test(!s.should_close(w, c), "closing unsaved work is blocked")?;
            report.test(
                !s.should_close(w, c) && matches!(s.files.dialog, Dialog::Confirm(Intent::Close)),
                "repeated close keeps one decision",
            )?;
            Ok(())
        })?;
        report.capture("keep", w, c)
    })??;
    action(canvas, editor, cx, FileCmd::KeepDraft)?;
    retry(cx, |c| windows::canvas(c).is_none().then_some(())).await?;
    let list = store.list()?;
    report.test(list.len() == 1, "explicit keep survives closing the editor")?;
    let bytes = store.read(&list[0])?;
    let snapshot = crate::board::Board::decode(&bytes)?;
    report.test(
        snapshot.nodes.len() == count && snapshot.nodes.iter().any(|n| n.text == TEXT),
        "verify saved nodes and multiline body from disk",
    )?;
    cx.update(|c| {
        windows::show_canvas(None, c);
    });
    let (win, app) = retry(cx, |c| windows::canvas(c)).await?;
    win.update(cx, |_, w, _| w.resize(target))?;
    retry(cx, |c| {
        win.update(c, |_, w, _| (w.viewport_size() == target).then_some(()))
            .ok()
            .flatten()
    })
    .await?;
    win.update(cx, |_, w, c| {
        app.update(c, |s, _| s.recovery = Recovery::isolated(&directory));
        draw(w, c);
    })?;
    retry(cx, |c| {
        (app.read(c).recovery.drafts().len() == 1).then_some(())
    })
    .await?;
    report.test(
        win != canvas,
        "a newly opened editor rediscovers recovery files",
    )?;
    action(win, &app, cx, FileCmd::Recovery)?;
    retry(cx, |c| (!app.read(c).recovery.loading()).then_some(())).await?;
    win.update(cx, |_, w, c| report.capture("recovery", w, c))??;
    action(win, &app, cx, FileCmd::Remove(0))?;
    report.test(
        store.list()?.len() == 1,
        "a delete without confirmation is ignored",
    )?;
    action(win, &app, cx, FileCmd::AskRemove(0))?;
    win.update(cx, |_, w, c| report.capture("ask-remove", w, c))??;
    action(win, &app, cx, FileCmd::Recovery)?;
    retry(cx, |c| (!app.read(c).recovery.loading()).then_some(())).await?;
    report.test(
        store.read(&list[0])? == bytes,
        "cancel deletion leaves all bytes intact",
    )?;
    action(win, &app, cx, FileCmd::Replace(Intent::Draft(0)))?;
    retry(cx, |c| {
        matches!(app.read(c).files.dialog, Dialog::Review(..)).then_some(())
    })
    .await?;
    win.update(cx, |_, w, c| report.capture("recovery-preview", w, c))??;
    action(win, &app, cx, FileCmd::AcceptCopy)?;
    report.test(
        cx.update(|c| {
            let s = app.read(c);
            s.board.nodes.len() == count
                && s.board.nodes.iter().any(|n| n.text == TEXT)
                && s.project().path().is_none()
                && s.dirty_count() == 1
        }),
        "a recovered copy is editable and has no write path",
    )?;
    retry(cx, |c| app.read(c).recovery.protected().then_some(())).await?;
    report.test(
        store.read(&list[0])? == bytes,
        "protecting a recovered copy never overwrites its source",
    )?;
    action(win, &app, cx, FileCmd::Recovery)?;
    retry(cx, |c| (!app.read(c).recovery.loading()).then_some(())).await?;
    action(win, &app, cx, FileCmd::AskRemove(0))?;
    action(win, &app, cx, FileCmd::Remove(0))?;
    retry(cx, |c| {
        let s = app.read(c);
        (matches!(s.files.dialog, Dialog::Recovery(None))
            && !s.recovery.loading()
            && s.recovery.drafts().is_empty())
        .then_some(())
    })
    .await?;
    report.test(
        store.list()?.is_empty() && store.read(&list[0]).is_err(),
        "confirm deletion removes only the selected recovery file",
    )?;
    action(win, &app, cx, FileCmd::Back)?;
    let target = directory.join("independent.xmcanvas");
    let copy = cx.update(|c| {
        let s = app.read(c);
        s.project().write(&s.board, Some(target.clone()))
    });
    report.test(
        copy.is_ok(),
        "save the recovered copy to a new native project",
    )?;
    win.update(cx, |_, w, c| {
        app.update(c, |s, c| s.accept_saved(copy, None, w, c))
    })?;
    retry(cx, |c| {
        matches!(app.read(c).files.dialog, Dialog::None).then_some(())
    })
    .await?;
    report.test(
        cx.update(|c| app.read(c).dirty_count() == 0 && !app.read(c).recovery.protected()),
        "manual save retires its own draft",
    )?;
    let fresh = crate::board::Board::decode(&xingmang_storage::read(&target)?)?;
    report.test(
        fresh.nodes.iter().any(|n| n.text == TEXT),
        "the manual project survives draft cleanup",
    )?;

    const UNSENT: &str = "未点应用的文字，原工程应保持手动保存时的内容";
    win.update(cx, |_, w, c| {
        app.update(c, |s, c| {
            s.body.update(c, |input, c| input.set_value(UNSENT, w, c));
        });
        draw(w, c)
    })?;
    retry(cx, |c| app.read(c).recovery.protected().then_some(())).await?;
    report.test(
        cx.update(|c| app.read(c).draft_changed(c) && app.read(c).dirty_count() == 0),
        "a field can be protected before it creates an undo step",
    )?;
    // Remove the hidden test window without passing through should_close.
    win.update(cx, |_, w, _| w.remove_window())?;
    drop(app);
    retry(cx, |c| windows::canvas(c).is_none().then_some(())).await?;
    let abandoned = store.list()?;
    report.test(
        abandoned.len() == 1,
        "unannounced window loss leaves one recovery copy",
    )?;
    let restored = crate::board::Board::decode(&store.read(&abandoned[0])?)?;
    report.test(
        restored.nodes.iter().any(|n| n.text == UNSENT),
        "the last protected text survives window loss",
    )?;
    report.test(
        crate::board::Board::decode(&xingmang_storage::read(&target)?)?
            .nodes
            .iter()
            .any(|n| n.text == TEXT),
        "automatic writes never modify the manual save target",
    )?;
    Ok(())
}
