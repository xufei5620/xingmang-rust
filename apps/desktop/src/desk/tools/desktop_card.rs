use super::*;
use xingmang_desktop_install::preview::{Info, Overview, Route};

const MIB: f64 = 1024.0 * 1024.0;

pub(super) fn render(tool: Tool, plan: &Overview, info: Option<&Info>, cx: &Context<Desk>) -> Div {
    let (summary, cli) = tool_spec(tool);
    let header = wrap_row(8.0)
        .justify_between()
        .child(heading(tool.title()))
        .child(badge("预览版暂不代装", GOLD));
    let mut card = home::frame()
        .child(header)
        .child(small(summary))
        .child(rule())
        .child(routes_section(&plan.routes))
        .child(rule())
        .child(version_section(plan.can_query, info));
    if plan.can_query || cli.is_some() {
        let mut actions = wrap_row(8.0);
        if plan.can_query {
            let query = interactive("desktop-query", Desk::query_desktop_version, cx);
            actions = actions.child(control(query, I::Monitor, "查询官方版本", false));
        }
        if let Some(target) = cli {
            let link = go("related-cli", Target::Manage(target), cx);
            actions = actions.child(control(link, I::ArrowRight, "查看命令行工具", false));
        }
        card = card.child(actions);
    }
    card
}

fn wrap_row(space: f32) -> Div {
    row().flex_wrap().items_center().gap(px(space))
}

fn tool_spec(tool: Tool) -> (&'static str, Option<Tool>) {
    match tool {
        Tool::ClaudeDesktop => (
            "使用单独的网关配置和开发者设置，更改只保存在预览区。",
            Some(Tool::Claude),
        ),
        Tool::CodexDesktop => ("与 Codex CLI 共用预览区的配置和备份。", Some(Tool::Codex)),
        Tool::AntigravityDesktop => (
            "与 Antigravity CLI 共用预览区的网关配置。",
            Some(Tool::AntigravityCli),
        ),
        _ => ("只修改预览区的配置。", None),
    }
}

fn routes_section(routes: &[Route]) -> Div {
    let header = wrap_row(8.0)
        .child(badge("下载来源", GREY))
        .child(small("按顺序尝试可用的来源。"));
    let body = stack().gap(px(6.0)).child(header);
    if routes.is_empty() {
        return body.child(small("当前暂无候选安装来源。"));
    }
    body.children(routes.iter().enumerate().map(|(idx, route)| {
        let (label, hint) = route_entry(idx, route);
        let color = match route {
            Route::Bucket => GOLD,
            Route::Store | Route::Winget => BLUE,
            Route::Official => MINT,
        };
        wrap_row(8.0).child(badge(label, color)).child(small(hint))
    }))
}

fn route_entry(index: usize, route: &Route) -> (String, &'static str) {
    let step = index + 1;
    let (name, hint) = match route {
        Route::Bucket => ("星芒下载源", "需具备下载资格和可用安装包"),
        Route::Store => ("Microsoft Store", "依赖系统安装组件"),
        Route::Winget => ("winget", "依赖系统安装组件"),
        Route::Official => ("官方直连", "使用厂商提供的安装包"),
    };
    (format!("{step}. {name}"), hint)
}

fn version_section(can_query: bool, info: Option<&Info>) -> Div {
    if !can_query {
        return wrap_row(8.0)
            .child(badge("官方版本", GREY))
            .child(small("厂商仅提供安装包，暂不能单独查版本。"));
    }
    let tone = if info.is_some() { MINT } else { BLUE };
    let body = stack().gap(px(6.0)).child(
        wrap_row(8.0)
            .child(badge("官方版本", tone))
            .child(small("只查版本，不下载安装包。")),
    );
    let Some(info) = info else { return body };
    let (ver, size, min) = format_info(&info.version, info.bytes, info.minimum.as_deref());
    let tags = wrap_row(6.0).child(badge(ver, MINT)).children(
        [size, min]
            .into_iter()
            .flatten()
            .map(|tag| badge(tag, GREY)),
    );
    body.child(tags)
}

fn format_info(
    version: &str,
    bytes: Option<u64>,
    minimum: Option<&str>,
) -> (String, Option<String>, Option<String>) {
    let ver = version.trim();
    let version = if ver.is_empty() {
        "厂商公布版本".to_string()
    } else {
        format!("厂商公布版本 {ver}")
    };
    let size = bytes.filter(|&b| b > 0).map(|b| {
        let mib = b as f64 / MIB;
        if mib < 0.1 {
            "安装包 < 0.1 MiB".to_string()
        } else {
            format!("安装包 {mib:.1} MiB")
        }
    });
    let min = minimum
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| format!("最低系统 {text}"));
    (version, size, min)
}

#[cfg(test)]
mod tests {
    use super::{format_info, route_entry};
    use xingmang_desktop_install::preview::Route;

    #[test]
    fn route_entries_keep_order_and_conditions() {
        let routes = [Route::Bucket, Route::Store, Route::Winget, Route::Official];
        let items: Vec<_> = routes
            .iter()
            .enumerate()
            .map(|(i, r)| route_entry(i, r))
            .collect();
        assert_eq!(
            items[0],
            ("1. 星芒下载源".to_string(), "需具备下载资格和可用安装包")
        );
        assert_eq!(
            items[1],
            ("2. Microsoft Store".to_string(), "依赖系统安装组件")
        );
        assert_eq!(items[2], ("3. winget".to_string(), "依赖系统安装组件"));
        assert_eq!(
            items[3],
            ("4. 官方直连".to_string(), "使用厂商提供的安装包")
        );
    }

    #[test]
    fn version_info_formats_mib_and_optional_fields() {
        let (ver, size, min) = format_info(
            " 1.4.2 ",
            Some(88 * 1024 * 1024 + 512 * 1024),
            Some("macOS 13.0"),
        );
        assert_eq!(ver, "厂商公布版本 1.4.2");
        assert_eq!(size.as_deref(), Some("安装包 88.5 MiB"));
        assert_eq!(min.as_deref(), Some("最低系统 macOS 13.0"));
        assert!(!ver.contains("最新") && !ver.contains("已安装"));

        let (ver, size, min) = format_info("2.0.0", Some(0), Some("   "));
        assert_eq!(ver, "厂商公布版本 2.0.0");
        assert!(size.is_none() && min.is_none());
    }
}
