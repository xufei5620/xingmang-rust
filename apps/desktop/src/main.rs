#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use xingmang_canvas_core as board;
use xingmang_canvas_ui as paint;
mod chrome;
mod desk;
mod motion;
mod project;
mod windows;

#[cfg(feature = "ui-tests")]
mod probe;
mod studio;
mod ui;

use crate::paint::*;
#[cfg(feature = "ui-tests")]
use crate::probe::Job;
#[cfg(feature = "ui-tests")]
use crate::studio::Studio;
use gpui::*;
use gpui_component::{Theme, ThemeMode};
use gpui_kit::assets::AllAssets;
#[cfg(feature = "ui-tests")]
use std::{cell::Cell, rc::Rc, time::Duration};

fn main() {
    #[cfg(feature = "ui-tests")]
    let job = Job::parse();
    #[cfg(feature = "ui-tests")]
    let display_test = job.as_ref().is_some_and(|j| j.display_test());
    #[cfg(feature = "ui-tests")]
    let automatic = job.is_some() && !display_test;
    #[cfg(feature = "ui-tests")]
    let ok = Rc::new(Cell::new(!automatic));
    #[cfg(feature = "ui-tests")]
    let finished = ok.clone();
    #[cfg(not(feature = "ui-tests"))]
    let automatic = false;
    gpui_kit::application()
        .with_assets(AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_component::set_locale("zh-CN");
            Theme::change(ThemeMode::Dark, None, cx);
            Theme::update(cx, |theme| {
                theme.font_family = FONT.into();
                theme.colors.foreground = rgb(TEXT).into();
                theme.colors.background = rgb(NIGHT).into();
                theme.colors.muted_foreground = rgb(GREY).into();
                theme.colors.input = rgb(0x364359).into();
                theme.colors.border = rgb(BORDER).into();
                theme.colors.ring = rgb(GOLD).into();
                theme.colors.caret = rgb(GOLD).into();
            });
            windows::init(automatic, cx);
            #[cfg(feature = "ui-tests")]
            if let Some(job) = job.as_ref().filter(|job| job.is_desk()) {
                windows::show_desk(cx);
                job.run_desk(finished, cx);
                return;
            }
            #[cfg(feature = "ui-tests")]
            if job.is_none() {
                windows::show_desk(cx);
                return;
            }
            #[cfg(not(feature = "ui-tests"))]
            windows::show_desk(cx);
            #[cfg(feature = "ui-tests")]
            {
                let screen = cx
                    .primary_display()
                    .map(|d| d.visible_bounds().size)
                    .unwrap_or(size(px(1440.), px(960.)));
                #[cfg(feature = "ui-tests")]
                let (width, height) = job
                    .as_ref()
                    .filter(|_| !display_test)
                    .map(|j| j.size)
                    .unwrap_or((
                        (f32::from(screen.width) - 72.).clamp(760., 1360.),
                        (f32::from(screen.height) - 112.).clamp(490., 840.),
                    ));

                let target = size(px(width), px(height));
                let options = WindowOptions {
                    titlebar: Some(TitlebarOptions {
                        title: Some("星芒 AI  ·  原生工作区".into()),
                        ..Default::default()
                    }),
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, target, cx))),
                    window_min_size: Some(size(px(760.), px(490.))),
                    show: !automatic,
                    focus: !automatic,
                    ..Default::default()
                };
                let opening =
                    gpui_kit::open_window(options, cx, |w, cx| cx.new(|cx| Studio::new(w, cx)));
                cx.spawn(async move |cx| {
                    let (window, studio) = opening.await.expect("无法创建 GPUI 原生窗口");
                    cx.update(|c| windows::register_canvas(window, &studio, c));
                    #[cfg(feature = "ui-tests")]
                    if let Some(job) = job {
                        // Opt-in measurement for a user-visible trial. Let the normal GPUI display
                        // link drive it. Never inject input or read the surrounding desktop.
                        if display_test {
                            cx.background_executor()
                                .timer(Duration::from_millis(420))
                                .await;
                            let started = window
                                .update(cx, |_, w, c| {
                                    if !w.is_window_active() || !w.is_visible() {
                                        return false;
                                    }
                                    studio.update(c, |app, c| {
                                        if app.locked()
                                            || app.board.scale != 0
                                            || app.board.revision != 1
                                            || app.drag.is_some()
                                            || app.editor.read(c).focus_handle(c).is_focused(w)
                                        {
                                            return false;
                                        }
                                        app.switch(job.trial_scale(), w, c);
                                        app.exec(studio::Cmd::Benchmark, w, c);
                                        true
                                    })
                                })
                                .unwrap_or(false);
                            if !started {
                                return;
                            }
                            for _ in 0..400 {
                                cx.background_executor()
                                    .timer(Duration::from_millis(65))
                                    .await;
                                let done = window
                                    .update(cx, |_, w, c| {
                                        if studio.read(c).live.is_some() {
                                            return false;
                                        }
                                        if studio.read(c).results.is_some() {
                                            if let Err(e) = job.capture_intervals(w, c, &studio) {
                                                eprintln!("窗口计时未能保存 {e:?}");
                                            }
                                            studio.update(c, |app, c| {
                                                app.exec(studio::Cmd::Dismiss, w, c);
                                                app.exec(studio::Cmd::Scale(0), w, c);
                                                app.status = "性能测试完成，可自由体验".into();
                                            });
                                        }
                                        true
                                    })
                                    .unwrap_or(true);
                                if done {
                                    return;
                                }
                            }
                            return;
                        }
                        window
                            .update(cx, |_, w, _| w.resize(target))
                            .expect("无法设置窗口");
                        for _ in 0..80 {
                            cx.background_executor()
                                .timer(Duration::from_millis(10))
                                .await;
                            if window
                                .update(cx, |_, w, _| w.viewport_size() == target)
                                .unwrap_or(false)
                            {
                                break;
                            }
                        }
                        let status = window
                            .update(cx, |_, w, cx| job.run(w, cx, &studio))
                            .expect("无法读取窗口");
                        match status {
                            Ok(()) => finished.set(true),
                            Err(e) => eprintln!("原生窗口测试失败 {e:?}"),
                        }
                        cx.update(|cx| cx.quit());
                    }
                })
                .detach();
            }
        });
    #[cfg(feature = "ui-tests")]
    if !ok.get() {
        std::process::exit(1)
    }
}
