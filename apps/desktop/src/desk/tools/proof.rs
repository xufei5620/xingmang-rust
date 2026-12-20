//! Events are dispatched to the application's own hidden window. No real home,
//! personal keys, network requests, OS-wide clicks or shared preferences.
use super::*;
use crate::desk::checks::{Report, click, key};
use crate::probe::draw;
use std::io::Error;

pub(super) fn rollback_fixture(tool: Tool, channel: Channel) -> Option<PathBuf> {
    let folder = PathBuf::from(std::env::var_os("XINGMANG_TRIAL_PACKAGES")?);
    let pkg = distribution::package_for(tool, channel).ok()?;
    folder.is_absolute().then(|| folder.join(pkg.archive))
}

async fn settled(desk: &Entity<Desk>, cx: &mut AsyncApp) -> gpui::Result<()> {
    for _ in 0..5000 {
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
        desk.update(c, |s, c| s.request_official(w, c));
        report.test(
            desk.read(c).nav.page() == Page::Account && !private.exists(),
            "signed-out install opens account before touching disk",
        )?;
        desk.update(c, |s, c| {
            use crate::desk::account::{Do, Screen};
            s.account_do(Do::Agree, w, c);
            s.account_do(Do::Login, w, c);
            if s.account.page == Screen::Factor {
                s.account_do(Do::Verify, w, c);
            }
            s.visit(Page::Manage, w, c);
            s.choose_manager_tool(Tool::Codex, w, c);
        });
        report.test(
            desk.read(c).account.profile().is_some() && !desk.read(c).account.connected(),
            "installer bound to the offline sample account",
        )?;
        draw(w, c);
        if wide && distribution::package(Tool::Codex).is_ok_and(|package| package.managed_npm) {
            click(312., 508., w, c);
            report.test(
                desk.read(c).manager.managed_npm && !private.exists(),
                "managed npm selection never starts a download",
            )?;
            report.capture("tools-npm", w, c)?;
            click(312., 508., w, c);
            report.test(
                !desk.read(c).manager.managed_npm,
                "restore standalone installation mode",
            )?;
            for (target, check) in [
                (Order::MirrorFirst, "download selector favors mirror"),
                (Order::OfficialFirst, "download selector favors npm"),
                (Order::Auto, "download selector restores automatic order"),
            ] {
                click(575., 508., w, c);
                report.test(desk.read(c).manager.order == target, check)?;
            }
            click(604., 348., w, c);
            report.test(
                desk.read(c).manager.channel == Channel::Alternate,
                "pointer previews other verified version",
            )?;
            report.capture("tools-alternate", w, c)?;
            click(604., 348., w, c);
            report.test(
                desk.read(c).manager.channel == Channel::Recommended && !private.exists(),
                "recommended version restored without downloading",
            )?;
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
        // Exercise the visual states without creating an installer or using the network.
        let sample = distribution::package(Tool::Codex).map(|p| p.bytes / 2).unwrap_or(1024);
        desk.update(c, |s, c| {
            s.manager.start(Activity::Install);
            let job = s.manager.active.as_ref().unwrap();
            *job.progress.lock().unwrap() = Stage::Downloading(distribution::Origin::Mirror, sample);
            c.notify();
        });
        report.capture("tools-progress", w, c)?;
        desk.update(c, |s, c| {
            let job = s.manager.active.as_ref().unwrap();
            job.cancel.store(true, Ordering::Relaxed);
            c.notify();
        });
        report.capture("tools-cancelling", w, c)?;
        desk.update(c, |s, c| {
            let job = s.manager.active.as_ref().unwrap();
            *job.progress.lock().unwrap() = Stage::Reverting;
            c.notify();
        });
        report.capture("tools-reverting", w, c)?;
        desk.update(c, |s, c| {
            s.manager.active = None;
            c.notify();
        });
        draw(w, c);
        report.test(!private.exists() && !desk.read(c).manager.busy(),
            "progress, cancellation and rollback previews leave disk alone")?;
        desk.update(c, |s, c| {
            let (session,generation,online) = s.account.installation().unwrap();
            assert!(!online);
            s.manager.pending = Some(Pending::Location(Box::new(launch::Query::example(session,generation))));
            c.notify();
        });
        report.capture("tools-folder", w, c)?;
        report.test(matches!(desk.read(c).manager.pending.as_ref(),Some(Pending::Location(q)) if !q.probe()), "folder probe starts disabled")?;
        desk.update(c, |s,c| s.toggle_probe(w,c));
        report.test(matches!(desk.read(c).manager.pending.as_ref(),Some(Pending::Location(q)) if q.probe()), "permission probe requires an explicit toggle")?;
        report.capture("tools-folder-checked", w, c)?;
        desk.update(c, |s,c| { s.choose_existing(w,c); s.prepare_starter(w,c); });
        report.test(matches!(desk.read(c).manager.pending.as_ref(),Some(Pending::Location(_))) && !private.exists(),"example cannot invoke a system picker or write a project")?;
        key("escape", w, c);
        report.test(!desk.read(c).manager.confirming() && !private.exists(), "escape closes folder choice without I/O")?;
        draw(w,c);
        if wide {
            click(1121., 431., w, c);
            report.test(
                desk.read(c).manager.mode.manual(),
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
                !desk.read(c).manager.mode.manual()
                    && desk.read(c).manager.fields.key.read(c).value().is_empty(),
                "switching tools releases the previous key field",
            )?;
            click(550., 166., w, c);
            click(958., 345., w, c);
            report.test(
                desk.read(c).manager.line == Line::Primary,
                "account line selected",
            )?;
            click(748., 647., w, c);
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
        Tool::ClaudeDesktop,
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
            desk.read(c).manager.summary.is_some_and(|s| {
                s.has_main && s.has_backup && s.has_auth == (tool == Tool::ClaudeDesktop)
            })
        });
        report.test(
            ok,
            &format!("saved separate {tool:?} settings and recovery"),
        )?;
    }

    if cx.update(|c| desk.read(c).tools.contains(&Tool::AntigravityCli)) {
        let source = if cx.update(|c| desk.read(c).tools.contains(&Tool::AntigravityDesktop)) {
            Tool::AntigravityDesktop
        } else {
            Tool::AntigravityCli
        };
        main.update(cx, |_, w, c| {
            desk.update(c, |s, c| {
                s.choose_manager_tool(source, w, c);
                s.open_sources(w, c);
                s.source_action(source_menu::Action::Official, w, c);
            })
        })?;
        settled(desk, cx).await?;
        main.update(cx,|_,w,c|->gpui::Result<()>{
            report.test(matches!(&desk.read(c).manager.pending,Some(Pending::Return(plan)) if plan.shared_gateway()),"google choice requires shared gateway confirmation")?;
            report.capture("tools-google-withdraw",w,c)?;
            desk.update(c,|s,c| s.approve_tool(w,c));
            Ok(())
        })??;
        settled(desk, cx).await?;
        main.update(cx, |_, w, c| -> gpui::Result<()> {
            desk.update(c, |s, c| s.choose_manager_tool(Tool::AntigravityCli, w, c));
            let state = &desk.read(c).manager;
            report.test(
                state.mode == ProfileMode::Original && !state.associate_on_install(),
                "both Google cards preserve official choice without reinstall association",
            )?;
            report.capture("tools-google-selected", w, c)?;
            desk.update(c, |s, c| s.work_on_tool(Work::Undo, w, c));
            Ok(())
        })??;
        settled(desk, cx).await?;
        main.update(cx, |_, w, c| desk.update(c, |s, c| s.approve_tool(w, c)))?;
        settled(desk, cx).await?;
        report.test(
            cx.update(|c| desk.read(c).manager.associate_on_install()),
            "undoing withdrawal restores previous source selection",
        )?;
    }
    if cx.update(|c| desk.read(c).tools.contains(&Tool::CodexDesktop)) {
        main.update(cx, |_, w, c| -> gpui::Result<()> {
            let tag = desk.update(c, |s, c| {
                s.choose_manager_tool(Tool::CodexDesktop, w, c);
                s.manager.start(Activity::DesktopVersion)
            });
            let fixture = || {
                Receipt::Version(
                    Tool::CodexDesktop,
                    desktop::Info {
                        version: "1.2.3.4".into(),
                        bytes: Some(128 * 1024 * 1024),
                        minimum: None,
                    },
                )
            };
            desk.update(c, |s, c| s.finish_tool(tag, Ok(fixture()), w, c));
            report.test(
                desk.read(c).manager.desktop_version.is_some(),
                "version result is scoped to the requested desktop tool",
            )?;
            verify_package_card(desk, w, c, report, wide)?;
            desk.update(c, |s, c| {
                let token = s.manager.start(Activity::DesktopVersion);
                s.manager.leave(w, c);
                s.choose_manager_tool(Tool::ClaudeDesktop, w, c);
                s.finish_tool(token, Ok(fixture()), w, c);
            });
            report.test(
                desk.read(c).manager.desktop_version.is_none() && !desk.read(c).manager.busy(),
                "late version does not follow a tool change",
            )?;
            report.test(
                desk.read(c).manager.verified.is_none()
                    && desk.read(c).manager.installed_desktop.is_none(),
                "package receipt and inventory stay with the correct application",
            )?;
            report.capture("tools-claude-desktop", w, c)?;
            desk.update(c, |s, c| {
                s.manager.guide = true;
                c.notify();
            });
            report.capture("tools-uninstall-help", w, c)?;
            report.test(
                !desk.read(c).manager.busy() && !desk.read(c).manager.confirming(),
                "manual uninstall help initiates no system action",
            )?;
            Ok(())
        })??;
    }

    main.update(cx, |_, w, c| -> gpui::Result<()> {
        use distribution::cli_versions::{Report as Version, Source, State};
        desk.update(c, |s, c| {
            s.choose_manager_tool(Tool::Claude, w, c);
            let tag = s.manager.start(Activity::DesktopVersion);
            let result = Version {
                tool: Tool::Claude,
                installed_version: Some("2.1.347".into()),
                latest_version: Some("2.1.353".into()),
                recommended: Some("2.1.347".into()),
                alternate: Some("2.1.353".into()),
                source: Some(Source::Npm),
                state: State::Newer,
            };
            s.finish_tool(tag, Ok(Receipt::CliVersion(result)), w, c);
        });
        report.test(
            desk.read(c)
                .manager
                .cli_version
                .as_ref()
                .is_some_and(|r| r.upstream_newer() == Some(true)),
            "upstream and catalog versions are separate",
        )?;
        report.capture("tools-upstream", w, c)?;
        if wide {
            click(278., 729., w, c);
            report.test(
                desk.read(c).manager.busy() && desk.read(c).manager.cli_version.is_none(),
                "starting a new query clears previous CLI evidence",
            )?;
        }
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        if wide {
            let model = &desk.read(c).manager;
            report.test(
                matches!(model.status, Some(("界面演练不访问厂商服务。", true)))
                    && model.cli_version.is_none(),
                "an unavailable service never preserves a stale release",
            )?;
        }
        desk.update(c, |s, c| s.choose_manager_tool(Tool::Grok, w, c));
        report.test(
            desk.read(c).manager.cli_version.is_none(),
            "version check stays on its own CLI",
        )?;
        Ok(())
    })??;
    // Exercise the separate Codex provider with an inert generated value.
    // Editing a different provider must replace the input entity, including undo.
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        desk.update(c, |s, c| {
            s.choose_manager_tool(Tool::Codex, w, c);
            s.open_sources(w, c);
            s.approve_tool(w, c);
        });
        report.test(
            matches!(desk.read(c).manager.pending, Some(Pending::Source)),
            "opening sources and generic confirmation cannot change a profile",
        )?;
        report.capture("tools-source", w, c)?;
        desk.update(c, |s, c| {
            s.source_action(source_menu::Action::DeepSeek, w, c)
        });
        report.test(
            matches!(desk.read(c).manager.mode, ProfileMode::DeepSeek(_))
                && !desk.read(c).manager.confirming(),
            "source menu selects dedicated provider before writing",
        )?;
        report.capture("tools-deepseek", w, c)?;
        desk.update(c, |s, c| {
            s.manager.fields.key.update(c, |f, c| {
                f.set_value(format!("sk-{}", "trial-only-".repeat(3)), w, c)
            });
            s.select_profile_mode(ProfileMode::DeepSeek(profiles::deepseek::MODELS[1]), w, c);
            s.check_platform(w, c);
        });
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        report.test(
            desk.read(c)
                .manager
                .status
                .is_some_and(|(msg, error)| !error && msg.contains("离线演练"))
                && profiles::deepseek::inspect(&private) == Ok(None),
            "separate model check does not change Codex",
        )?;
        desk.update(c, |s, c| {
            s.preview_profile(w, c);
        });
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx,|_,w,c|->gpui::Result<()>{
        report.test(matches!(&desk.read(c).manager.pending,Some(Pending::Write(item)) if item.model_label()==profiles::deepseek::MODELS[1]),
            "Codex DeepSeek preview uses the selected platform model")?;
        report.test(desk.read(c).manager.fields.key.read(c).value().is_empty(),"platform preview retires masked input")?;
        desk.update(c,|s,c|s.approve_tool(w,c));
        Ok(())
    })??;
    settled(desk, cx).await?;
    report.test(
        profiles::deepseek::inspect(&private) == Ok(Some(profiles::deepseek::MODELS[1])),
        "separate platform pair is readable without contacting a server",
    )?;
    main.update(cx, |_, w, c| {
        desk.update(c, |s, c| {
            s.select_profile_mode(ProfileMode::Account, w, c);
            s.work_on_tool(Work::Undo, w, c);
        })
    })?;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| desk.update(c, |s, c| s.approve_tool(w, c)))?;
    settled(desk, cx).await?;
    report.test(
        profiles::deepseek::inspect(&private) == Ok(None),
        "platform change can be rolled back",
    )?;

    // Verify account-owned selection, explicit confirmation and a separate
    // manual directory lookup. No approval in this sequence may issue a key.
    main.update(cx, |_, w, c| {
        desk.update(c, |s, c| {
            s.choose_manager_tool(Tool::Codex, w, c);
        });
        if wide {
            draw(w, c);
            click(741., 604., w, c);
        } else {
            desk.update(c, |s, c| s.open_choices(w, c));
        }
    })?;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        report.capture("tools-keys", w, c)?;
        let selected = match desk.read(c).manager.pending.as_ref() {
            Some(Pending::Picker(picker::Dialog::Keys(k, _))) => {
                k.keys().iter().position(|item| item.id() == 101)
            }
            _ => None,
        };
        report.test(
            selected.is_some(),
            "read the account key catalog with no write",
        )?;
        click(
            if wide { 460. } else { 380. },
            if wide { 409. } else { 401. },
            w,
            c,
        );
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx,|_,w,c|->gpui::Result<()>{
        report.capture("tools-models",w,c)?;
        let selected=match desk.read(c).manager.pending.as_ref(){
            Some(Pending::Picker(picker::Dialog::Models(menu,_)))=>menu.ids().iter().position(|id|id=="gpt-6-astra"),
            _=>None,
        };
        report.test(selected.is_some(),"read the second Codex model before changing any files")?;
        click(if wide {460.}else{380.},if wide{409.}else{401.},w,c);
        report.test(matches!(&desk.read(c).manager.pending,Some(Pending::Choose(choice)) if choice.id=="gpt-6-astra" && choice.menu.chosen().is_some_and(|k|k.id()==101)),
            "confirmation preserves chosen key and model")?;
        report.capture("tools-selected",w,c)?;
        report.test(!private.join("profiles/codex/config.toml").exists(),"no write before selected model approval")?;
        desk.update(c,|s,c|s.approve_tool(w,c));
        Ok(())
    })??;
    settled(desk, cx).await?;
    report.test(
        std::fs::read_to_string(private.join("profiles/codex/config.toml"))
            .is_ok_and(|v| v.contains("gpt-6-astra")),
        "picked model written to verified preview file",
    )?;
    main.update(cx, |_, w, c| {
        desk.update(c, |s, c| {
            s.select_profile_mode(ProfileMode::Manual, w, c);
            s.manager
                .fields
                .key
                .update(c, |f, c| f.set_value("preview-manual", w, c));
            s.open_choices(w, c);
        });
    })?;
    settled(desk, cx).await?;
    main.update(cx,|_,w,c|->gpui::Result<()>{
        report.test(matches!(&desk.read(c).manager.pending,Some(Pending::Picker(picker::Dialog::Models(menu,_))) if menu.ids().len()>4 && menu.chosen().is_none()),"manual key opens a separate paged model list")?;
        report.test(desk.read(c).manager.fields.key.read(c).value().is_empty(),"manual check retires the masked input and undo history")?;
        report.capture("tools-manual-menu",w,c)?;
        key("escape",w,c);
        report.test(desk.read(c).manager.pending.is_none(),"escape discards the checked manual input")?;
        Ok(())
    })??;
    report.test(
        std::fs::read_to_string(private.join("profiles/codex/config.toml"))
            .is_ok_and(|v| v.contains("gpt-6-astra")),
        "discarding manual lookup leaves chosen profile intact",
    )?;

    main.update(cx, |_, w, c| {
        desk.update(c, |s, c| {
            s.choose_manager_tool(Tool::Codex, w, c);
            s.work_on_tool(Work::PreviewOfficial, w, c);
        });
    })?;
    settled(desk, cx).await?;
    main.update(cx,|_,w,c|->gpui::Result<()>{
        report.test(matches!(&desk.read(c).manager.pending,Some(Pending::Return(item)) if item.has_snapshot()&&!item.restores_login()),
            "return to source reviews saved state without revealing credentials")?;
        report.capture("tools-official",w,c)?;
        report.test(private.join("profiles/codex/auth.json").is_file(),"return preview retains current files")?;
        desk.update(c,|s,c|s.approve_tool(w,c));
        Ok(())
    })??;
    settled(desk, cx).await?;
    report.test(
        !private.join("profiles/codex/auth.json").exists()
            && std::fs::read_to_string(private.join("profiles/codex/config.toml"))
                .is_ok_and(|v| !v.contains("solov.cc")),
        "return to default source clears the active relay pair",
    )?;
    main.update(cx, |_, w, c| {
        desk.update(c, |s, c| s.work_on_tool(Work::Undo, w, c))
    })?;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| desk.update(c, |s, c| s.approve_tool(w, c)))?;
    settled(desk, cx).await?;
    report.test(
        private.join("profiles/codex/auth.json").is_file()
            && std::fs::read_to_string(private.join("profiles/codex/config.toml"))
                .is_ok_and(|v| v.contains("gpt-6-astra")),
        "undo official switch recovers selected model and key",
    )?;
    report.test(
        profiles::standing_store::managed_language_present(&private, Tool::Codex),
        "account seed survives official return and undo",
    )?;

    let codex_doc = private.join("profiles/codex/AGENTS.md");
    let before_notes = std::fs::read(&codex_doc)?;
    let claude_doc = private.join("profiles/claude/CLAUDE.md");
    let grok_doc = private.join("profiles/grok/AGENTS.md");
    const NOTE: &str = "先说明这次修改的目的。\n保留原文件中的说明。";
    for clear in [false, true] {
        main.update(cx, |_, w, c| {
            draw(w, c);
            click(
                if wide { 1020. } else { 571. },
                if wide { 101. } else { 94. },
                w,
                c,
            );
        })?;
        settled(desk, cx).await?;
        main.update(cx,|_,w,c|->gpui::Result<()>{
            let Some(Pending::Notes(form))=&desk.read(c).manager.pending else {
                return Err(Error::other("missing instruction editor").into());
            };
            let input=form.input.clone();
            report.test(input.read(c).value()==if clear{NOTE}else{""},"editable instruction preference survives reopening")?;
            if !clear{
                input.update(c,|f,c|f.set_value("测".repeat(2001),w,c));
                desk.update(c,|s,c|s.approve_tool(w,c));
                report.test(matches!(&desk.read(c).manager.pending,Some(Pending::Notes(f)) if f.error.is_some()&&f.input.read(c).value().chars().count()==2001),
                    "length validation retains full original draft")?;
            }
            input.update(c,|f,c|f.set_value(if clear{""}else{NOTE},w,c));
            if !clear{report.capture("tools-notes-edit",w,c)?;}
            desk.update(c,|s,c|s.approve_tool(w,c));
            Ok(())
        })??;
        settled(desk, cx).await?;
        main.update(cx,|_,w,c|->gpui::Result<()>{
            report.test(matches!(&desk.read(c).manager.pending,Some(Pending::NoteReview(plan))
                if clear==plan.clear() && plan.preview().iter().all(|p|p.name.is_some() && p.outcome.reason().is_none())),
                "review covers all three CLI instruction destinations")?;
            report.capture(if clear{"tools-notes-clear"}else{"tools-notes-save"},w,c)?;
            report.test(claude_doc.exists()==clear && grok_doc.exists()==clear,
                "review changes no instruction files")?;
            click(if wide{288.}else{170.},if wide{469.}else{460.},w,c);
            Ok(())
        })??;
        settled(desk, cx).await?;
        main.update(cx,|_,w,c|->gpui::Result<()>{
            report.test(matches!(&desk.read(c).manager.pending,Some(Pending::NoteResults(result)) if result.remembered &&
                result.tools.iter().all(|(_,status)|status.reason().is_none())),
                "per-tool receipt and remembered text after explicit confirmation")?;
            if !clear{report.capture("tools-notes-results",w,c)?;}
            desk.update(c,|s,c|s.dismiss_tool(w,c));
            Ok(())
        })??;
        report.test(
            if clear {
                !claude_doc.exists()
                    && !grok_doc.exists()
                    && std::fs::read(&codex_doc)? == before_notes
            } else {
                [&claude_doc, &grok_doc, &codex_doc]
                    .into_iter()
                    .all(|path| {
                        std::fs::read_to_string(path)
                            .is_ok_and(|v| v.replace("\r\n", "\n").contains(NOTE))
                    })
            },
            "written text is readable and clearing leaves the original instructions intact",
        )?;
    }

    // Rehearse onboarding with inert state. No clipboard writes in this build.
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        use first_run::Part;
        let prior = desk.update(c, |s, c| {
            let prior = std::mem::take(&mut s.manager.first);
            let stamp = s.account.profile_stamp();
            s.manager.first.installed(Tool::Claude, &stamp, false);
            s.manager.first.installed(Tool::Codex, &stamp, false);
            s.visit(Page::Home, w, c);
            prior
        });
        report.test(
            desk.read(c).first_state_for_test() == Some((Tool::Claude, false, false)),
            "onboarding appears after a freshly linked installation",
        )?;
        report.capture("tools-first-command", w, c)?;
        if wide {
            click(275., 613., w, c);
        } else {
            desk.update(c, |s, c| s.copy_first(Tool::Claude, Part::Prompt, c));
        }
        report.test(
            desk.read(c).first_state_for_test() == Some((Tool::Claude, false, true)),
            "copy action only changes feedback in UI tests",
        )?;
        if wide {
            draw(w, c);
            click(1145., 389., w, c);
        }
        desk.update(c, |s, c| {
            if !wide {
                s.hide_first(Tool::Claude, c);
            }
            let stamp = s.account.profile_stamp();
            s.manager.first.opened(Tool::Codex, true, &stamp);
        });
        report.test(
            desk.read(c).first_state_for_test() == Some((Tool::Codex, true, false)),
            "dismissal advances to the next CLI and switches the prompt for a new folder",
        )?;
        report.capture("tools-first-project", w, c)?;
        desk.update(c, |s, c| {
            s.hide_first(Tool::Codex, c);
            s.manager.first = prior;
            s.visit(Page::Manage, w, c);
        });
        Ok(())
    })??;
    // Optional signed package drill. No path is accepted by a normal build.
    // The local selector's returned path is simulated. The remaining native
    // UI, archive checks, queue, installation and probes are shared.
    if let Some(path) = std::env::var_os("XINGMANG_TRIAL_PACKAGES") {
        let directory = PathBuf::from(path);
        if !directory.is_absolute() {
            return Err(Error::other("absolute directory required").into());
        }
        let empty = private.join("signed-program-exercise");
        let empty_root = empty.clone();
        main.update(cx, |_, _, c| {
            desk.update(c, |s, _| s.manager.root = Some(empty_root))
        })?;
        for tool in TOOLS_MANAGED.iter().copied() {
            if !cx.update(|c| desk.read(c).tools.contains(&tool)) {
                continue;
            }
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
                report.test(
                    m.summary.is_some_and(|p| {
                        p.has_main && p.has_backup && p.has_auth == (tool == Tool::Codex)
                    }),
                    &format!("{tool:?} post-install profile automatically read back"),
                )?;
                report.test(
                    m.last_source == Some(distribution::Origin::Local),
                    "local archive selected, no network fallback",
                )?;
                report.test(
                    desk.read(c).first_card_for_test() == (tool != Tool::AntigravityCli),
                    "first command is reserved for a new linked CLI",
                )?;
                report.capture(&format!("tools-installed-{tool:?}"), w, c)?;
                if wide {
                    click(285., 730., w, c);
                } else {
                    desk.update(c, |s, c| s.request_cli(w, c));
                }
                Ok(())
            })??;
            settled(desk, cx).await?;
            main.update(cx, |_, w, c| -> gpui::Result<()> {
                let m = &desk.read(c).manager;
                if let Some((msg, true)) = m.status {
                    return Err(Error::other(msg).into());
                }
                report.test(
                    matches!(m.pending, Some(Pending::Launch(_))) && !m.has_terminal(),
                    &format!("{tool:?} prompts before reading models or running the installed CLI"),
                )?;
                report.capture(&format!("tools-run-{tool:?}"), w, c)?;
                if wide {
                    click(285., 418., w, c);
                } else {
                    desk.update(c, |s, c| s.approve_tool(w, c));
                }
                Ok(())
            })??;
            settled(desk, cx).await?;
            main.update(cx, |_, w, c| -> gpui::Result<()> {
                let m = &desk.read(c).manager;
                if let Some((msg, true)) = m.status {
                    return Err(Error::other(msg).into());
                }
                let Some(Pending::Answer(result)) = &m.pending else {
                    return Err(Error::other("no trial answer").into());
                };
                report.test(
                    result.version == package.version
                        && !result.model.is_empty()
                        && result.http + result.websocket > 0
                        && !m.has_terminal(),
                    &format!(
                        "{tool:?} installed profile matched {} · {} HTTP / {} WebSocket",
                        result.model, result.http, result.websocket
                    ),
                )?;
                report.capture(&format!("tools-answer-{tool:?}"), w, c)?;
                if wide {
                    click(268., 422., w, c);
                } else {
                    desk.update(c, |s, c| s.dismiss_tool(w, c));
                }
                desk.update(c, |s, c| s.request_association(w, c));
                report.test(
                    matches!(desk.read(c).manager.pending, Some(Pending::Associate(_))),
                    "explicit association asks before touching account",
                )?;
                desk.update(c, |s, c| s.approve_tool(w, c));
                Ok(())
            })??;
            settled(desk, cx).await?;
            main.update(cx, |_, w, c| -> gpui::Result<()> {
                let state = &desk.read(c).manager;
                report.test(
                    state
                        .status
                        .is_some_and(|(s, error)| !error && s.contains("复查一致"))
                        && state.summary.is_some_and(|p| p.has_main && p.has_backup),
                    "same account confirms its exact profile on repeated association",
                )?;
                report.test(
                    state.last_source == Some(distribution::Origin::Local),
                    "retrying configuration preserves installation origin",
                )?;
                if realm() == Realm::Xingmang {
                    desk.update(c, |s, c| {
                        s.manager.line = Line::Primary;
                        s.request_association(w, c);
                        s.approve_tool(w, c);
                    });
                }
                Ok(())
            })??;
            settled(desk, cx).await?;
            main.update(cx, |_, _, c| -> gpui::Result<()> {
                if realm() == Realm::Xingmang {
                    let state = &desk.read(c).manager;
                    report.test(
                        state
                            .status
                            .is_some_and(|(s, bad)| !bad && s.contains("保留密钥和型号")),
                        &format!("{tool:?} switches relay line on its owned settings only"),
                    )?;
                }
                Ok(())
            })??;
            changed_model(main, desk, report, tool, cx).await?;
            revert_version(main, desk, report, &empty, tool, cx).await?;
            main.update(cx, |_, w, c| {
                desk.update(c, |s, c| s.work_on_tool(Work::ReviewRemoval, w, c))
            })?;
            settled(desk, cx).await?;
            main.update(cx,|_,w,c|->gpui::Result<()>{
                let m=&desk.read(c).manager;
                report.test(matches!(&m.pending,Some(Pending::Remove(choice)) if choice.tool()==tool && choice.file_count()>0),"removal identifies only the confirmed signed bundle")?;
                report.capture(&format!("tools-removal-{tool:?}"),w,c)?;
                desk.update(c,|s,c|s.approve_tool(w,c));
                Ok(())
            })??;
            settled(desk, cx).await?;
            main.update(cx, |_, _, c| -> gpui::Result<()> {
                let m = &desk.read(c).manager;
                if let Some((msg, true)) = m.status {
                    return Err(Error::other(msg).into());
                }
                report.test(
                    !m.finished.iter().any(|(t, _)| *t == tool),
                    "removed preview is no longer active",
                )?;
                Ok(())
            })??;
            let target = empty.clone();
            let left = cx
                .background_executor()
                .spawn(async move {
                    let now = distribution::active_channel(&target, tool, &AtomicBool::new(false));
                    let summary = profiles::inspect(&target, tool);
                    now == Ok(None) && summary.is_ok_and(|p| p.has_main && p.has_backup)
                })
                .await;
            report.test(
                left,
                "removing the program preserves its settings and backup",
            )?;
        }
    }
    main.update(cx, |_, w, c| {
        desk.update(c, |s, c| {
            s.visit(Page::Account, w, c);
            s.account_do(crate::desk::account::Do::Logout, w, c);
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

/// Optional drill with two published, pinned packages. Only substitute the
/// paths returned by file dialogs and the network, never an installed result.
async fn revert_version(
    main: AnyWindowHandle,
    desk: &Entity<Desk>,
    report: &mut Report<'_>,
    root: &Path,
    tool: Tool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    use Channel::{Alternate, Recommended};
    use xingmang_storage::profile_tx::{ConfigStore, Profile};
    let Some(path) = std::env::var_os("XINGMANG_TRIAL_ALTERNATE") else {
        return Ok(());
    };
    let kind = match tool {
        Tool::Codex => Profile::Codex,
        Tool::Claude => Profile::Claude,
        Tool::Grok => Profile::Grok,
        _ => return Ok(()),
    };
    let Ok(package) = distribution::package_for(tool, Alternate) else {
        return Err(Error::other("alternate fixture not supported").into());
    };
    let alternate = PathBuf::from(path);
    if !alternate.is_absolute() {
        return Err(Error::other("absolute alternate directory required").into());
    }
    let store = ConfigStore::new(root.to_owned(), kind);
    let before = store.snapshot().map_err(Error::other)?.pin();
    main.update(cx, |_, w, c| {
        desk.update(c, |s, c| {
            s.manager.channel = Alternate;
            s.manager.mode = ProfileMode::Manual;
            s.manager.pending = Some(Pending::Install(Some(alternate.join(package.archive))));
            s.approve_tool(w, c);
        });
    })?;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        report.test(
            matches!(&desk.read(c).manager.pending,Some(Pending::Switch(job))
            if job.previous==Some(Recommended) && job.channel==Alternate && !job.auto),
            &format!("{tool:?} upgrade needs confirmation of both versions"),
        )?;
        desk.update(c, |s, c| s.approve_tool(w, c));
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        let m = &desk.read(c).manager;
        if let Some((msg, true)) = m.status {
            return Err(Error::other(msg).into());
        }
        report.test(
            m.channel == Alternate && m.reversion == Some((Alternate, Recommended)),
            &format!("{tool:?} rollback available only after upgrade"),
        )?;
        report.capture(&format!("tools-upgraded-{tool:?}"), w, c)?;
        desk.update(c, |s, c| {
            s.manager.reversion = None;
            s.work_on_tool(Work::Check, w, c)
        });
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        report.test(
            desk.read(c).manager.reversion == Some((Alternate, Recommended)),
            "recheck restores the persistent previous version",
        )?;
        let wide = w.viewport_size().width >= px(1010.);
        draw(w, c);
        if wide {
            click(577., 789., w, c);
        } else {
            desk.update(c, |s, c| s.request_rollback(Alternate, Recommended, w, c));
        }
        report.test(
            matches!(
                desk.read(c).manager.pending,
                Some(Pending::Revert(Alternate, Recommended))
            ),
            &format!("{tool:?} rollback requires a separate confirmation"),
        )?;
        report.capture(&format!("tools-rollback-{tool:?}"), w, c)?;
        key("escape", w, c);
        report.test(
            !desk.read(c).manager.confirming()
                && !desk.read(c).manager.busy()
                && desk.read(c).manager.channel == Alternate,
            "escape cancels rollback without a switch",
        )?;
        desk.update(c, |s, c| {
            s.manager.mode = ProfileMode::Account;
            s.request_rollback(Alternate, Recommended, w, c);
        });
        draw(w, c);
        if wide {
            click(293., 457., w, c);
        } else {
            desk.update(c, |s, c| s.approve_tool(w, c));
        }
        report.test(
            desk.read(c).manager.busy(),
            "approved rollback starts the shared installer",
        )?;
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        let m = &desk.read(c).manager;
        if let Some((msg, true)) = m.status {
            return Err(Error::other(msg).into());
        }
        report.test(
            m.channel == Recommended
                && m.reversion.is_none()
                && m.last_source == Some(distribution::Origin::Local),
            &format!("{tool:?} approved rollback consumed the exact history"),
        )?;
        report.capture(&format!("tools-reverted-{tool:?}"), w, c)?;
        Ok(())
    })??;
    report.test(
        store.snapshot().map_err(Error::other)?.pin() == before,
        &format!("{tool:?} rollback kept profile, auth, backup and ownership unchanged"),
    )?;
    Ok(())
}

async fn changed_model(
    main: AnyWindowHandle,
    desk: &Entity<Desk>,
    report: &mut Report<'_>,
    tool: Tool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let target = match tool {
        Tool::Codex => "gpt-6-astra",
        Tool::Claude => "claude-sonnet-5",
        _ => return Ok(()),
    };
    main.update(cx, |_, w, c| desk.update(c, |s, c| s.open_choices(w, c)))?;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        let Some(Pending::Picker(picker::Dialog::Keys(keys, _))) = &desk.read(c).manager.pending
        else {
            return Err(Error::other("expected installed key menu").into());
        };
        let index = keys
            .keys()
            .iter()
            .position(|k| Some(k.id()) == keys.current())
            .ok_or_else(|| Error::other("missing active key"))?;
        desk.update(c, |s, c| s.pick_from_menu(index, w, c));
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        let Some(Pending::Picker(picker::Dialog::Models(menu, _))) = &desk.read(c).manager.pending
        else {
            return Err(Error::other("expected installed model menu").into());
        };
        let index = menu
            .ids()
            .iter()
            .position(|id| id == target)
            .ok_or_else(|| Error::other("alternate model missing"))?;
        desk.update(c, |s, c| s.pick_from_menu(index, w, c));
        report.test(
            matches!(&desk.read(c).manager.pending,Some(Pending::Choose(p)) if p.id==target),
            &format!("{tool:?} asks to replace installed default with {target}"),
        )?;
        desk.update(c, |s, c| s.approve_tool(w, c));
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| desk.update(c, |s, c| s.request_cli(w, c)))?;
    settled(desk, cx).await?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        let m = &desk.read(c).manager;
        if let Some((msg, true)) = m.status {
            return Err(Error::other(msg).into());
        }
        report.test(
            matches!(m.pending, Some(Pending::Launch(_))),
            "new launch requires a second approval after switching model",
        )?;
        desk.update(c, |s, c| s.approve_tool(w, c));
        Ok(())
    })??;
    settled(desk, cx).await?;
    main.update(cx,|_,w,c|->gpui::Result<()>{
        let m=&desk.read(c).manager;
        if let Some((msg,true))=m.status{return Err(Error::other(msg).into());}
        report.test(matches!(&m.pending,Some(Pending::Answer(r)) if r.model==target && r.http+r.websocket>0), &format!("{tool:?} signed CLI requested selected model {target}"))?;
        report.capture(&format!("tools-alternate-answer-{tool:?}"),w,c)?;
        desk.update(c,|s,c|s.dismiss_tool(w,c));
        Ok(())
    })??;
    Ok(())
}

fn verify_package_card(
    desk: &Entity<Desk>,
    w: &mut Window,
    c: &mut App,
    report: &mut Report<'_>,
    wide: bool,
) -> gpui::Result<()> {
    report.capture("tools-desktop", w, c)?;
    if wide {
        click(438., 655., w, c);
    } else {
        desk.update(c, |s, c| s.request_package(w, c));
    }
    report.test(
        matches!(
            desk.read(c).manager.pending,
            Some(Pending::CheckPackage(Tool::CodexDesktop))
        ) && !desk.read(c).manager.busy(),
        "downloading a desktop package requires another explicit action",
    )?;
    report.capture("tools-package-ask", w, c)?;
    if wide {
        click(402., 455., w, c);
    } else {
        desk.update(c, |s, c| s.dismiss_tool(w, c));
    }
    report.test(
        !desk.read(c).manager.busy() && desk.read(c).manager.verified.is_none(),
        "dismiss does not start a download",
    )?;
    let make_package = || {
        Receipt::Package(
            Tool::CodexDesktop,
            official::Receipt {
                sha256: [42; 32],
                version: "1.2.3.4".into(),
                bytes: 128 * 1024 * 1024,
            },
        )
    };
    let package = desk.update(c, |s, c| {
        let tag = s.manager.start(Activity::Package);
        *s.manager.active.as_ref().unwrap().package.lock().unwrap() =
            official::Stage::Downloading(32 * 1024 * 1024, 128 * 1024 * 1024);
        c.notify();
        tag
    });
    report.capture("tools-package-download", w, c)?;
    if wide {
        click(284., 444., w, c);
    } else {
        desk.update(c, |s, c| s.cancel_package(w, c));
    }
    report.test(
        desk.read(c)
            .manager
            .active
            .as_ref()
            .unwrap()
            .cancel
            .load(Ordering::Acquire),
        "package cancellation reaches worker",
    )?;
    desk.update(c, |s, c| s.finish_tool(package, Ok(make_package()), w, c));
    report.test(
        desk.read(c).manager.verified.is_none(),
        "cancelled package cannot show as verified",
    )?;
    desk.update(c, |s, c| {
        let tag = s.manager.start(Activity::Package);
        s.finish_tool(tag, Ok(make_package()), w, c);
    });
    report.test(
        desk.read(c).manager.verified.is_some()
            && !desk
                .read(c)
                .manager
                .finished
                .iter()
                .any(|(t, _)| *t == Tool::CodexDesktop),
        "package verification does not imply deployment",
    )?;
    report.capture("tools-package-verified", w, c)?;
    desk.update(c, |s, c| {
        s.manager.installed_desktop = Some((Tool::CodexDesktop, inventory::Installed::Missing));
        s.request_desktop_add(w, c);
    });
    report.test(
        !desk.read(c).manager.confirming() && !desk.read(c).manager.busy(),
        "verified packages cannot be deployed by an offline account",
    )?;
    // These are inert presentation fixtures. They never construct a live job.
    desk.update(c, |s, c| {
        let verified = s.manager.verified.as_ref().unwrap().1.clone();
        s.manager.pending = Some(Pending::AddDesktop(Box::new(desktop_add::Confirmation {
            tool: Tool::CodexDesktop,
            verified,
            owner: s.account.profile_stamp(),
        })));
        c.notify();
    });
    report.capture("tools-desktop-add-review", w, c)?;
    click(
        if wide { 284. } else { 171. },
        if wide { 363. } else { 356. },
        w,
        c,
    );
    report.test(
        !desk.read(c).manager.confirming()
            && !desk.read(c).manager.busy()
            && matches!(desk.read(c).manager.status, Some((_, true))),
        "an inert confirmation cannot install a desktop app",
    )?;
    let stage = desk.update(c, |s, c| {
        let tag = s.manager.start(Activity::AddDesktop);
        *s.manager.active.as_ref().unwrap().package.lock().unwrap() =
            official::Stage::Downloading(76 * 1024 * 1024, 128 * 1024 * 1024);
        c.notify();
        tag
    });
    report.capture("tools-desktop-add-progress", w, c)?;
    click(
        if wide { 268. } else { 150. },
        if wide { 322. } else { 315. },
        w,
        c,
    );
    report.test(
        desk.read(c)
            .manager
            .active
            .as_ref()
            .is_some_and(|job| job.cancel.load(Ordering::Acquire) && !job.handoff.sealed()),
        "desktop cancellation stops at native handoff",
    )?;
    desk.update(c, |s, c| {
        s.finish_tool(
            stage,
            Err(xingmang_desktop_install::first_install::CANCELLED),
            w,
            c,
        );
    });
    report.test(
        desk.read(c).manager.verified.is_none() && desk.read(c).manager.installed_desktop.is_none(),
        "another attempt needs fresh inventory and verification",
    )?;
    desk.update(c, |s, c| {
        let tag = s.manager.start(Activity::Package);
        s.finish_tool(tag, Ok(make_package()), w, c);
    });

    desk.update(c, |s, c| {
        let tag = s.manager.start(Activity::LocalDesktop);
        s.finish_tool(
            tag,
            Ok(Receipt::LocalDesktop(
                Tool::CodexDesktop,
                inventory::Installed::Registered("1.0.0.0".into()),
            )),
            w,
            c,
        );
    });
    report.test(desk.read(c).manager.verified.is_some() && matches!(desk.read(c).manager.installed_desktop.as_ref(),Some((Tool::CodexDesktop,inventory::Installed::Registered(v))) if v=="1.0.0.0"),"registered application stays distinct from package verification")?;
    report.capture("tools-desktop-local", w, c)?;

    Ok(())
}
