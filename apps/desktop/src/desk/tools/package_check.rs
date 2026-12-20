use super::*;
use std::cmp::Ordering;
use xingmang_desktop_install::preview::Info;

const MIB: f64 = 1024.0 * 1024.0;
const STEPS: [&str; 4] = ["检查版本", "下载", "核验", "清理"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum StepState {
    Done,
    Active,
    Pending,
    Cancelling,
}

pub(super) fn confirm(t: Tool, info: Option<&Info>, cx: &Context<Desk>) -> Div {
    let title = t.title();
    let detail = if cfg!(target_os = "macos") {
        "将访问厂商并下载完整安装包到临时目录，解压后核对发布者与版本，完成后清理临时文件。"
    } else {
        "从厂商下载完整安装包到临时目录，核对发布者与版本后清理文件。"
    };
    let size_row = info
        .and_then(|item| item.bytes)
        .filter(|&bytes| bytes > 0)
        .map(|bytes| {
            let size = format_mib(bytes);
            wrap_row(6.0).child(badge(format!("最近查询大小 {size}"), BLUE))
        });
    let notes = stack()
        .gap(px(4.0))
        .child(small("不会执行或安装该软件，也不会读写其他软件的配置。"))
        .child(small("安装包可能有几百 MB，请留意网络流量和剩余磁盘空间。"));
    let actions = wrap_row(9.0)
        .child(control(
            interactive("tool-confirm", Desk::approve_tool, cx),
            I::Check,
            "下载并验证",
            true,
        ))
        .child(control(
            interactive("tool-dismiss", Desk::dismiss_tool, cx),
            I::X,
            "取消",
            false,
        ));
    home::frame()
        .gap(px(15.0))
        .child(heading(format!("验证 {title} 官方安装包")))
        .child(div().child(detail))
        .children(size_row)
        .child(notes)
        .child(rule())
        .child(actions)
}

pub(super) fn progress(stage: official::Stage, cancelled: bool, cx: &Context<Desk>) -> Div {
    let idx = step_index(&stage);
    let states = step_states(idx, cancelled);
    let (badge_text, badge_tone) = status_badge(&stage, cancelled);
    let (stage_label, note, note_tone) = stage_copy(&stage, cancelled);

    let header = wrap_row(8.0)
        .child(badge(badge_text, badge_tone))
        .child(small(stage_label));
    let steps = row().flex_wrap().gap(px(8.0)).children(
        STEPS
            .into_iter()
            .zip(states)
            .map(|(label, state)| step_cell(label, state)),
    );
    let transfer = match stage {
        official::Stage::Downloading(done, total) => Some(download_bar(done, total, cancelled)),
        official::Stage::CheckingVersion
        | official::Stage::Extracting
        | official::Stage::Outdated { .. }
        | official::Stage::Verifying
        | official::Stage::Cleaning => None,
    };
    let can_cancel = !cancelled
        && !matches!(
            stage,
            official::Stage::Cleaning | official::Stage::Outdated { .. }
        );
    let cancel_row = can_cancel.then(|| {
        let cancel = interactive("cancel-package", Desk::cancel_package, cx);
        wrap_row(8.0)
            .child(control(cancel, I::X, "取消验证", false))
            .child(small("取消后会在当前步骤可中断时停止，并清理临时文件。"))
    });

    stack()
        .gap(px(10.0))
        .child(header)
        .child(steps)
        .children(transfer)
        .child(small(note).text_color(rgb(note_tone)))
        .children(cancel_row)
}

pub(super) fn wrap_row(space: f32) -> Div {
    row().flex_wrap().items_center().gap(px(space))
}

pub(super) fn format_mib(bytes: u64) -> String {
    let mib = bytes as f64 / MIB;
    if bytes > 0 && mib < 0.1 {
        "< 0.1 MiB".to_string()
    } else {
        format!("{mib:.1} MiB")
    }
}

fn step_index(stage: &official::Stage) -> usize {
    match stage {
        official::Stage::CheckingVersion => 0,
        official::Stage::Downloading(_, _) => 1,
        official::Stage::Extracting
        | official::Stage::Verifying
        | official::Stage::Outdated { .. } => 2,
        official::Stage::Cleaning => 3,
    }
}

fn step_states(idx: usize, cancelled: bool) -> [StepState; 4] {
    std::array::from_fn(|i| match (cancelled, i.cmp(&idx)) {
        (true, Ordering::Equal) => StepState::Cancelling,
        (_, Ordering::Greater) => StepState::Pending,
        (_, Ordering::Less) => StepState::Done,
        (false, Ordering::Equal) => StepState::Active,
    })
}

fn status_badge(stage: &official::Stage, cancelled: bool) -> (&'static str, u32) {
    if cancelled {
        ("正在取消", GOLD)
    } else if matches!(stage, official::Stage::Cleaning) {
        ("收尾中", BLUE)
    } else {
        ("验证中", BLUE)
    }
}

fn stage_copy(stage: &official::Stage, cancelled: bool) -> (&'static str, &'static str, u32) {
    let label = match stage {
        official::Stage::CheckingVersion => "检查官方版本",
        official::Stage::Downloading(_, _) => "下载安装包",
        official::Stage::Extracting => "解压安装包",
        official::Stage::Verifying => "核对发布者与版本",
        official::Stage::Outdated { .. } => "安装包版本偏旧",
        official::Stage::Cleaning => "清理临时文件",
    };
    let (note, tone) = match (stage, cancelled) {
        (official::Stage::Cleaning, true) => ("已停止验证，正在清理临时目录中的文件。", GOLD),
        (_, true) => ("已请求取消，将在当前步骤可中断时停止并清理临时文件。", GOLD),
        (official::Stage::CheckingVersion, false) => ("正在向厂商确认安装包地址与版本信息。", GREY),
        (official::Stage::Downloading(done, total), false) => {
            if *total > 0 && *done >= *total {
                ("安装包已下载完成，即将进入核对阶段。", BLUE)
            } else {
                ("正在下载到临时目录，核对完成后会清理，不会安装。", GREY)
            }
        }
        (official::Stage::Extracting, false) => {
            ("正在临时目录解压安装包，准备核对发布者与版本。", GREY)
        }
        (official::Stage::Outdated { .. }, false) => {
            ("安装包版本低于厂商公布的版本，正在停止验证。", GOLD)
        }
        (official::Stage::Verifying, false) => ("正在核对发布者签名与版本，不会执行软件。", GREY),
        (official::Stage::Cleaning, false) => ("核对已结束，正在清理临时目录中的文件。", BLUE),
    };
    (label, note, tone)
}

pub(super) fn step_cell(label: &'static str, state: StepState) -> Div {
    let (bar, text) = match state {
        StepState::Done => (rgb(MINT), rgb(MINT)),
        StepState::Active => (rgb(BLUE), rgb(TEXT)),
        StepState::Pending => (tint(GREY, 0.24), rgb(GREY)),
        StepState::Cancelling => (rgb(GOLD), rgb(GOLD)),
    };
    stack()
        .flex_1()
        .min_w(px(64.0))
        .gap(px(4.0))
        .child(div().w_full().h(px(4.0)).rounded(px(2.0)).bg(bar))
        .child(small(label).text_color(text))
}

pub(super) fn download_bar(done: u64, total: u64, cancelled: bool) -> Div {
    let fill = if cancelled { GOLD } else { BLUE };
    if total == 0 {
        let downloaded = if done == 0 {
            "正在等待厂商数据".to_string()
        } else {
            let size = format_mib(done);
            format!("已下载 {size}")
        };
        return stack()
            .gap(px(6.0))
            .child(
                wrap_row(8.0)
                    .justify_between()
                    .child(small(downloaded).text_color(rgb(TEXT)))
                    .child(small("总大小未知").text_color(rgb(GREY))),
            )
            .child(
                div()
                    .w_full()
                    .h(px(6.0))
                    .rounded(px(3.0))
                    .bg(tint(GREY, 0.22)),
            );
    }
    let ratio = download_ratio(done, total);
    let percent = download_percent(done, total);
    let done_mib = done as f64 / MIB;
    let total_mib = total as f64 / MIB;
    let summary = format!("{done_mib:.1} / {total_mib:.1} MiB");
    let track = div()
        .w_full()
        .h(px(6.0))
        .rounded(px(3.0))
        .overflow_hidden()
        .bg(tint(GREY, 0.22))
        .when(ratio > 0.0, |bar| {
            bar.child(
                div()
                    .h(px(6.0))
                    .w(gpui::relative(ratio))
                    .rounded(px(3.0))
                    .bg(rgb(fill)),
            )
        });
    stack()
        .gap(px(6.0))
        .child(
            wrap_row(8.0)
                .justify_between()
                .child(small(summary).text_color(rgb(TEXT)))
                .child(small(format!("{percent}%")).text_color(rgb(fill))),
        )
        .child(track)
}

fn download_ratio(done: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    (done.min(total) as f64 / total as f64).clamp(0.0, 1.0) as f32
}

fn download_percent(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    if done >= total {
        return 100;
    }
    let pct = u128::from(done) * 100 / u128::from(total);
    pct.min(99) as u8
}

fn tint(hex: u32, alpha: f32) -> Rgba {
    rgba(hex << 8 | (alpha * 255.0).round() as u32)
}

#[cfg(test)]
mod tests {
    use super::{StepState, download_percent, download_ratio, step_states};

    #[test]
    fn percent_is_never_complete_before_the_last_byte() {
        assert_eq!(download_percent(10, 0), 0);
        assert_eq!(download_percent(1, 3), 33);
        assert_eq!(download_percent(u64::MAX - 1, u64::MAX), 99);
        assert_eq!(download_percent(300, 300), 100);
        assert_eq!(download_ratio(101, 100), 1.);
        assert!(matches!(
            step_states(1, true),
            [
                StepState::Done,
                StepState::Cancelling,
                StepState::Pending,
                StepState::Pending
            ]
        ));
    }
}
