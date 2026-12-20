//! Events are dispatched to the application's own hidden window. No real home,
//! personal keys, network requests, OS-wide clicks or shared preferences.
use super::*;
use crate::desk::checks::{Report, click, key};
use crate::probe::draw;
use std::io::Error;

async fn settled(desk: &Entity<Desk>, cx: &mut AsyncApp) -> gpui::Result<()> {
    for _ in 0..3000 {
        if !cx.update(|c| desk.read(c).manager.busy()) {
            return Ok(());
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    Err(Error::other("preview operation did not finish").into())
}

pub(in crate::desk) async fn exercise(
    main: AnyWindowHandle,
    desk: &Entity<Desk>,
    report: &mut Report<'_>,
    root: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let temp = distribution::Trial::new(root)?;
    let private = temp.path();
    let wide = main.update(cx, |_, w, c| -> gpui::Result<bool> {
        let wide = w.viewport_size().width >= px(1010.);
        desk.update(c, |s, c| {
            s.manager.root = Some(private.clone());
            s.visit(Page::Home, w, c);
        });
        draw(w, c);
        click(36., 383., w, c);
        report.test(
            desk.read(c).nav.page() == Page::Manage,
            "pointer opens install page",
        )?;
        click(if wide { 560. } else { 318. }, 160., w, c);
        report.capture("tools", w, c)?;
        report.test(
            desk.read(c).manager.tool == Tool::Codex,
            "pointer selects Codex",
        )?;
        report.test(
            !private.exists(),
            "visiting install page does not touch disk",
        )?;
        if wide {
            click(289., 576., w, c);
        } else {
            desk.update(c, |s, c| s.request_official(w, c));
        }
        report.capture("install", w, c)?;
        report.test(
            desk.read(c).manager.confirming() && !desk.read(c).manager.busy(),
            "official installer awaits confirmation",
        )?;
        key("escape", w, c);
        report.test(
            !desk.read(c).manager.confirming() && !private.exists(),
            "escape leaves files alone",
        )?;
        if wide {
            click(1121., 431., w, c);
            report.test(
                desk.read(c).manager.manual,
                "pointer selects manual credential mode",
            )?;
            desk.update(c, |s, c| {
                s.manager
                    .fields
                    .key
                    .update(c, |f, c| f.set_value("synthetic-profile-test", w, c))
            });
            report.capture("tools-manual", w, c)?;
            click(311., 166., w, c);
            report.test(
                !desk.read(c).manager.manual
                    && desk.read(c).manager.fields.key.read(c).value().is_empty(),
                "switching tools releases the previous key field",
            )?;
            click(550., 166., w, c);
            click(958., 345., w, c);
            report.test(
                desk.read(c).manager.line == Line::Primary,
                "account line selected",
            )?;
            click(748., 608., w, c);
        } else {
            desk.update(c, |s, c| s.preview_profile(w, c));
        }
        report.test(desk.read(c).manager.busy(), "review runs off the UI thread")?;
        Ok(wide)
    })??;

    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        report.capture("tools-review", w, c)?;
        report.test(
            matches!(desk.read(c).manager.pending, Some(Pending::Write(_)))
                && !private.join("profiles").exists(),
            "review does not publish any settings",
        )?;
        key("escape", w, c);
        report.test(
            !desk.read(c).manager.confirming() && !private.join("profiles").exists(),
            "cancel profile edit",
        )?;
        desk.update(c, |s, c| s.preview_profile(w, c));
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| {
        draw(w, c);
        if wide {
            click(281., 417., w, c);
        } else {
            desk.update(c, |s, c| s.approve_tool(w, c));
        }
    })?;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        let m = &desk.read(c).manager;
        report.test(
            m.summary
                .is_some_and(|s| s.has_main && s.has_auth && s.has_backup),
            "saved Codex pair with recovery",
        )?;
        report.test(
            private.join("profiles/codex/config.toml").is_file()
                && private.join("profiles/codex/auth.json").is_file(),
            "independent file evidence for both Codex slots",
        )?;
        report.capture("tools-configured", w, c)?;
        desk.update(c, |s, c| s.work_on_tool(Work::Undo, w, c));
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        report.test(
            matches!(desk.read(c).manager.pending, Some(Pending::Restore(_))),
            "restore awaits confirmation",
        )?;
        desk.update(c, |s, c| s.approve_tool(w, c));
        Ok(())
    })??;
    settled(desk, cx).await?;
    report.test(
        cx.update(|c| {
            desk.read(c)
                .manager
                .summary
                .is_some_and(|s| !s.has_main && !s.has_auth && s.has_backup)
        }),
        "restored configuration to the empty state",
    )?;

    for tool in [
        Tool::Claude,
        Tool::Grok,
        Tool::AntigravityCli,
        Tool::WorkBuddy,
    ] {
        if !cx.update(|c| desk.read(c).tools.contains(&tool)) {
            continue;
        }
        main.update(cx, |_, w, c| {
            desk.update(c, |s, c| {
                s.choose_manager_tool(tool, w, c);
                s.preview_profile(w, c);
            });
        })?;
        settled(desk, cx).await?;
        main.update(cx, |_, w, c| desk.update(c, |s, c| s.approve_tool(w, c)))?;
        settled(desk, cx).await?;
        let ok = cx.update(|c| {
            desk.read(c)
                .manager
                .summary
                .is_some_and(|s| s.has_main && s.has_backup && !s.has_auth)
        });
        report.test(
            ok,
            &format!("saved separate {tool:?} settings and recovery"),
        )?;
    }

    // Optional signed package drill. No path is accepted by a normal build.
    // The local selector's returned path is simulated. The remaining native
    // UI, archive checks, queue, installation and probes are shared.
    if let Some(path) = std::env::var_os("XINGMANG_TRIAL_PACKAGES") {
        let directory = PathBuf::from(path);
        if !directory.is_absolute() {
            return Err(Error::other("absolute directory required").into());
        }
        for tool in TOOLS_MANAGED.iter().copied() {
            let package = distribution::package(tool).map_err(Error::other)?;
            main.update(cx, |_, w, c| {
                desk.update(c, |s, c| {
                    s.choose_manager_tool(tool, w, c);
                    s.manager.pending =
                        Some(Pending::Install(Some(directory.join(package.archive))));
                });
                draw(w, c);
                if wide {
                    click(284., 392., w, c);
                } else {
                    desk.update(c, |s, c| s.approve_tool(w, c));
                }
            })?;
            settled(desk, cx).await?;
            main.update(cx, |_, w, c| -> gpui::Result<()> {
                let m = &desk.read(c).manager;
                if let Some((msg, true)) = m.status {
                    return Err(Error::other(msg).into());
                }
                report.test(
                    m.finished.contains(&(tool, Completion::Installed)),
                    &format!("{tool:?} {} installed and verified", package.version),
                )?;
                report.capture(&format!("tools-installed-{tool:?}"), w, c)?;
                Ok(())
            })??;
        }
    }
    main.update(cx, |_, w, c| {
        desk.update(c, |s, c| {
            s.manager = Manager::new(w, c);
            s.visit(Page::Home, w, c);
        })
    })?;
    cx.background_executor()
        .spawn(async move { temp.close() })
        .await?;
    report.test(
        !private.exists(),
        "temporary program files and profiles removed",
    )?;
    Ok(())
}
