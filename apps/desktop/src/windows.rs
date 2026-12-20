//! The desk and the editor each have a single native window per process.
//! Only the editor owns the document and its dirty/confirm/save state.
use crate::{
    desk::Desk,
    studio::{Cmd, FileCmd, Studio},
};
use gpui::*;

type View<T> = (AnyWindowHandle, WeakEntity<T>);

#[derive(Default)]
struct Registry {
    hidden: bool,
    opening_desk: bool,
    opening_canvas: bool,
    desk: Option<View<Desk>>,
    canvas: Option<View<Studio>>,
}
impl Global for Registry {}

pub fn init(hidden: bool, cx: &mut App) {
    cx.set_global(Registry {
        hidden,
        ..Registry::default()
    });
    cx.on_window_closed(|cx, id| {
        let r = cx.global_mut::<Registry>();
        if r.desk.as_ref().is_some_and(|(w, _)| w.window_id() == id) {
            r.desk = None;
        }
        if r.canvas.as_ref().is_some_and(|(w, _)| w.window_id() == id) {
            r.canvas = None;
        }
        let pending = r.opening_canvas || r.opening_desk;
        if !pending && cx.windows().is_empty() {
            cx.quit()
        }
    })
    .detach();
}

fn options(title: &'static str, width: f32, height: f32, cx: &App) -> WindowOptions {
    let visible = !cx.global::<Registry>().hidden;
    let screen = cx
        .primary_display()
        .map(|d| d.visible_bounds().size)
        .unwrap_or(size(px(1440.), px(960.)));
    let bounds = size(
        px((f32::from(screen.width) - 72.).clamp(760., width)),
        px((f32::from(screen.height) - 112.).clamp(490., height)),
    );
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, bounds, cx))),
        window_min_size: Some(size(px(760.), px(490.))),
        show: visible,
        focus: visible,
        ..Default::default()
    }
}

fn raise(window: &Window, cx: &App) {
    if !cx.global::<Registry>().hidden {
        window.activate_window()
    }
}

pub fn show_desk(cx: &mut App) {
    let r = cx.global::<Registry>();
    if r.opening_desk {
        return;
    }
    if let Some((handle, _)) = r.desk {
        let _ = handle.update(cx, |_, w, c| raise(w, c));
        return;
    }
    cx.global_mut::<Registry>().opening_desk = true;
    let pending = gpui_kit::open_window(
        options("星芒 AI  ·  工作台", 1220., 816., cx),
        cx,
        |w, c| c.new(|c| Desk::new(w, c)),
    );
    cx.spawn(async move |cx| {
        let result = pending.await;
        cx.update(|c| {
            c.global_mut::<Registry>().opening_desk = false;
            match result {
                Ok((window, desk)) if c.windows().contains(&window) => {
                    c.global_mut::<Registry>().desk = Some((window, desk.downgrade()));
                }
                _ if c.windows().is_empty() => {
                    eprintln!("工作台窗口未能打开");
                    c.quit()
                }
                _ => {
                    if let Some((_, editor)) = c.global::<Registry>().canvas.clone() {
                        let _ = editor.update(c, |s, c| {
                            s.status = "工作台未能打开，请稍后重试".into();
                            c.notify()
                        });
                    }
                }
            }
        });
    })
    .detach();
}

pub fn register_canvas(handle: AnyWindowHandle, studio: &Entity<Studio>, cx: &mut App) {
    cx.global_mut::<Registry>().canvas = Some((handle, studio.downgrade()));
}

fn deliver(
    handle: AnyWindowHandle,
    studio: &Entity<Studio>,
    action: Option<FileCmd>,
    cx: &mut App,
) -> bool {
    handle
        .update(cx, |_, w, c| {
            raise(w, c);
            let Some(command) = action else { return true };
            studio.update(c, |s, c| {
                if s.locked() || s.drag.is_some() || s.composing(c) || s.draft_changed(c) {
                    s.status = "请先处理当前画布中的编辑或对话框，再从工作台重试".into();
                    c.notify();
                    return false;
                }
                s.exec(Cmd::File(command), w, c);
                true
            })
        })
        .unwrap_or(false)
}

pub fn show_canvas(action: Option<FileCmd>, cx: &mut App) -> Option<&'static str> {
    let r = cx.global::<Registry>();
    if r.opening_canvas {
        return Some("画布正在打开，请稍候");
    }
    if let Some((handle, editor)) = r.canvas.clone() {
        if let Some(studio) = editor.upgrade() {
            return (!deliver(handle, &studio, action, cx))
                .then_some("请先完成画布里的操作，再重试");
        }
        return Some("画布正在关闭，请稍后重试");
    }
    cx.global_mut::<Registry>().opening_canvas = true;
    let future = gpui_kit::open_window(
        options("星芒 AI  ·  无限画布", 1360., 840., cx),
        cx,
        |w, c| c.new(|c| Studio::new(w, c)),
    );
    cx.spawn(async move |cx| {
        let result = future.await;
        cx.update(|cx| {
            cx.global_mut::<Registry>().opening_canvas = false;
            if let Ok((handle, editor)) = result
                && cx.windows().contains(&handle)
            {
                register_canvas(handle, &editor, cx);
                if deliver(handle, &editor, action, cx) {
                    return;
                }
            }
            if let Some((_, desk)) = cx.global::<Registry>().desk.clone() {
                let _ = desk.update(cx, |d, c| {
                    d.notice = Some("画布未能打开，请稍后重试");
                    c.notify()
                });
            } else if cx.windows().is_empty() {
                cx.quit()
            }
        });
    })
    .detach();
    None
}

#[cfg(feature = "ui-tests")]
pub fn desk(cx: &App) -> Option<(AnyWindowHandle, Entity<Desk>)> {
    let (w, d) = cx.global::<Registry>().desk.as_ref()?;
    Some((*w, d.upgrade()?))
}
#[cfg(feature = "ui-tests")]
pub fn canvas(cx: &App) -> Option<(AnyWindowHandle, Entity<Studio>)> {
    let (w, d) = cx.global::<Registry>().canvas.as_ref()?;
    Some((*w, d.upgrade()?))
}
