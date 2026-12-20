use super::*;

pub(super) fn action(t: Tool, from: Channel, to: Channel, cx: &Context<Desk>) -> Option<Div> {
    let current = distribution::package_for(t, from).ok()?;
    let target = distribution::package_for(t, to).ok()?;
    Some(
        row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(small(format!("已安装 v{}", current.version)))
            .child(
                interactive(
                    "rollback-previous",
                    move |s, w, c| s.request_rollback(from, to, w, c),
                    cx,
                )
                .aria_label("回退到更新前的版本")
                .px(px(5.0))
                .h(px(24.0))
                .text_size(px(13.0))
                .text_color(rgb(BLUE))
                .child(format!("回退到 v{}", target.version)),
            ),
    )
}

pub(super) fn confirm(t: Tool, from: Channel, to: Channel, cx: &Context<Desk>) -> Div {
    let (Ok(current), Ok(target)) = (
        distribution::package_for(t, from),
        distribution::package_for(t, to),
    ) else {
        return home::frame()
            .gap(px(15.0))
            .child(heading("暂无法回退"))
            .child(div().child(format!(
                "未能解析 {} 更新前的安装包，暂时无法回退。",
                t.title(),
            )))
            .child(small("现有配置、备份和历史会话均未改动。"))
            .child(rule())
            .child(row().flex_wrap().gap(px(9.0)).child(control(
                interactive("tool-dismiss", Desk::dismiss_tool, cx),
                I::X,
                "返回",
                false,
            )));
    };
    let to_ver = format!("v{}", target.version);
    let from_ver = format!("v{}", current.version);
    let detail = format!("将重新下载并核验 {} 的旧版安装包。", t.title());
    home::frame()
        .gap(px(15.0))
        .child(heading("回退到更新前的版本"))
        .child(
            row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(badge(from_ver, GREY))
                .child(small("→"))
                .child(badge(to_ver, MINT)),
        )
        .child(div().child(detail))
        .child(
            stack()
                .gap(px(6.0))
                .child(small(
                    "配置、备份和历史会话都会保留，安装后可随时再选新版本。",
                ))
                .child(small("通过星芒更新后，14 天内可回退一次。")),
        )
        .child(rule())
        .child(
            row()
                .flex_wrap()
                .gap(px(9.0))
                .child(control(
                    interactive("tool-confirm", Desk::approve_tool, cx),
                    I::Check,
                    "确认回退",
                    true,
                ))
                .child(control(
                    interactive("tool-dismiss", Desk::dismiss_tool, cx),
                    I::X,
                    "取消",
                    false,
                )),
        )
}

impl Desk {
    pub(super) fn request_rollback(
        &mut self,
        from: Channel,
        to: Channel,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.nav.page() != Page::Manage
            || self.manager.busy()
            || self.manager.composing(cx)
            || self.manager.confirming()
            || self.manager.reversion != Some((from, to))
            || from == to
            || self.require_install_login(w, cx)
        {
            return;
        }
        self.manager.pending = Some(Pending::Revert(from, to));
        self.scrolls[Page::Manage as usize].scroll_to_item(0);
        w.focus(&self.focus, cx);
        cx.notify();
    }
}
