use super::*;
use distribution::cli_versions::{Report, Source, State};

pub(super) fn render(result: Option<&Report>, cx: &Context<Desk>) -> Div {
    let button = interactive("cli-update-query", Desk::request_cli_version, cx)
        .h(px(28.))
        .px(px(7.))
        .text_color(rgb(BLUE))
        .text_size(px(13.))
        .child(glyph(I::RefreshCw, 14.))
        .child(action_label(result.map(|r| r.state)));
    let top = wrap_row(8.0).justify_between();
    let Some(report) = result else {
        let line = top.child(button).child(small("查询厂商清单，不自动更新"));
        return line;
    };
    let (status, color) = status_meta(report.state);
    let mut header = wrap_row(6.0).child(badge(status, color));
    if let Some(source) = report.source {
        header = header.child(badge(source_label(source), GREY));
    }
    let versions = version_tags(
        report.state,
        (
            report.installed_version.as_deref(),
            report.latest_version.as_deref(),
        ),
        (report.recommended.as_deref(), report.alternate.as_deref()),
    )
    .into_iter()
    .fold(wrap_row(6.0), |line, tag| line.child(badge(tag, GREY)));
    stack()
        .gap(px(4.0))
        .child(top.child(button).child(header))
        .child(versions)
        .child(small(report.message()))
}

fn wrap_row(space: f32) -> Div {
    row().flex_wrap().items_center().gap(px(space))
}

fn action_label(state: Option<State>) -> &'static str {
    match state {
        None => "检查最新版本",
        Some(State::Failed(_) | State::Unchecked | State::Cancelled) => "重试",
        Some(_) => "重新检查",
    }
}

fn status_meta(state: State) -> (&'static str, u32) {
    match state {
        State::Skipped => ("已跳过", GREY),
        State::Unsupported => ("暂不支持", GREY),
        State::Cancelled => ("已取消", GREY),
        State::Unchecked => ("未查新", GOLD),
        State::Failed(_) => ("查新失败", GOLD),
        State::UnknownInstalled => ("版本未核实", GOLD),
        State::InstalledAhead => ("本机高于上游", GOLD),
        State::Current => ("与上游一致", MINT),
        State::Newer => ("厂商有新版", BLUE),
    }
}

fn source_label(source: Source) -> &'static str {
    match source {
        Source::Npm => "npm",
        Source::GrokStable => "Grok 稳定版",
        Source::GoogleManifest => "Google",
    }
}

fn clean(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

fn version_tags(
    state: State,
    (installed, latest): (Option<&str>, Option<&str>),
    (recommended, alternate): (Option<&str>, Option<&str>),
) -> Vec<String> {
    let mut tags = vec![
        match clean(installed) {
            Some(v) => format!("已装 {v}"),
            None if state == State::Skipped => "预览区未安装".to_owned(),
            None if state == State::UnknownInstalled => "已装版本无法核实".to_owned(),
            None => "已装版本未知".to_owned(),
        },
        match clean(latest) {
            Some(v) => format!("厂商最新 {v}"),
            None if matches!(state, State::Failed(_)) => "未获取上游版本".to_owned(),
            None => "未查询上游".to_owned(),
        },
    ];
    for (label, value) in [("推荐", recommended), ("备选", alternate)] {
        if let Some(v) = clean(value) {
            tags.push(format!("{label} {v}"));
        }
    }
    if tags.len() == 2 {
        tags.push("暂无已核验版本".to_owned());
    }
    tags
}

#[cfg(test)]
mod tests {
    use super::{Source, State, action_label, source_label, status_meta, version_tags};

    #[test]
    fn failed_and_skipped_never_show_current() {
        let (ok_label, ok_color) = status_meta(State::Current);
        for state in [
            State::Failed("超时"),
            State::Skipped,
            State::Unchecked,
            State::Cancelled,
            State::Unsupported,
            State::UnknownInstalled,
            State::InstalledAhead,
        ] {
            let (label, color) = status_meta(state);
            assert!(label != ok_label && color != ok_color && !label.contains("最新"));
        }
        assert_eq!(action_label(Some(State::Failed("超时"))), "重试");
        assert_eq!(
            version_tags(
                State::Failed("超时"),
                (Some("1.0"), None),
                (Some(" "), None)
            ),
            ["已装 1.0", "未获取上游版本", "暂无已核验版本"]
        );
    }

    #[test]
    fn distinguishes_installed_upstream_and_candidates() {
        assert_eq!(action_label(None), "检查最新版本");
        assert_eq!(status_meta(State::Newer).0, "厂商有新版");
        assert_eq!(source_label(Source::Npm), "npm");
        assert_eq!(
            version_tags(State::Skipped, (None, None), (Some("1.1"), None)),
            ["预览区未安装", "未查询上游", "推荐 1.1"]
        );
        assert_eq!(
            version_tags(
                State::Newer,
                (Some("1.0"), Some("1.2")),
                (Some("1.1"), Some("0.9"))
            ),
            ["已装 1.0", "厂商最新 1.2", "推荐 1.1", "备选 0.9"]
        );
    }
}
