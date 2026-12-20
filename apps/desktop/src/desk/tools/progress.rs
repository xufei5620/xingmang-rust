use super::*;
const ROLLBACK_WARNING: u32 = 0xffaaa0;
const MIB: f64 = 1024.0 * 1024.0;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StepState {
    Done,
    Active,
    Pending,
    Cancelling,
    Reverting,
}
#[derive(Clone, Copy, Debug)]
struct Transfer {
    done: u64,
    total: u64,
    ratio: f32,
}
struct Model {
    labels: [&'static str; 4],
    states: [StepState; 4],
    transfer: Option<Transfer>,
    source: Option<&'static str>,
    note: &'static str,
    tone: u32,
}

fn step_index(stage: Stage) -> Option<usize> {
    match stage {
        Stage::Preparing | Stage::NodeRuntime | Stage::NpmReference => Some(0),
        Stage::NpmResolve(_) => Some(1),
        Stage::Copying(_) | Stage::Downloading(_, _) => Some(1),
        Stage::NpmVerify
        | Stage::NpmOffline
        | Stage::NpmStage
        | Stage::Extracting
        | Stage::Checking => Some(2),
        Stage::Activating | Stage::Testing => Some(3),
        Stage::Reverting => None,
    }
}
fn step_states(stage: Stage, cancelling: bool) -> [StepState; 4] {
    let Some(idx) = step_index(stage) else {
        return [StepState::Reverting; 4];
    };
    std::array::from_fn(|i| match (cancelling, i.cmp(&idx)) {
        (true, std::cmp::Ordering::Equal) => StepState::Cancelling,
        (true, _) | (false, std::cmp::Ordering::Greater) => StepState::Pending,
        (false, std::cmp::Ordering::Less) => StepState::Done,
        (false, std::cmp::Ordering::Equal) => StepState::Active,
    })
}
fn transfer_of(stage: Stage, total: Option<u64>) -> Option<Transfer> {
    let done = match stage {
        Stage::Copying(d) | Stage::Downloading(_, d) => d,
        _ => return None,
    };
    let total = total.filter(|&t| t > 0)?;
    Some(Transfer {
        done,
        total,
        ratio: (done.min(total) as f64 / total as f64) as f32,
    })
}

fn build_model(stage: Stage, local: bool, total: Option<u64>, cancelling: bool) -> Model {
    let transfer = transfer_of(stage, total);
    let source = match stage {
        Stage::Downloading(o, _) | Stage::NpmResolve(o) => Some(o.label()),
        Stage::Copying(_) => Some(if local {
            "本地安装包"
        } else {
            "官方源"
        }),
        _ => None,
    };
    let (note, tone) = match stage {
        Stage::Reverting => ("这次安装没有完成，正在恢复之前的版本。", ROLLBACK_WARNING),
        _ if cancelling => ("当前步骤结束后将停止安装。", GOLD),
        Stage::Preparing | Stage::NodeRuntime | Stage::NpmReference => {
            ("正在核对运行环境和依赖。", GREY)
        }
        Stage::NpmResolve(_) => ("正在从选定的来源获取依赖。", GREY),
        Stage::Copying(_) | Stage::Downloading(_, _) => match transfer {
            Some(t) if t.done >= t.total => ("安装包已就绪，接下来会校验文件。", BLUE),
            Some(_) => (
                if local {
                    "文件读完后会自动校验。"
                } else {
                    "下载完成后会自动校验文件。"
                },
                GREY,
            ),
            None => ("正在获取安装文件。", GREY),
        },
        Stage::NpmVerify
        | Stage::NpmOffline
        | Stage::NpmStage
        | Stage::Extracting
        | Stage::Checking => ("正在校验文件和依赖。", GREY),
        Stage::Activating => ("校验通过，正在切换到新版本。", BLUE),
        Stage::Testing => ("正在启动工具，核对安装后的版本。", BLUE),
    };
    let labels = [
        "准备",
        if local { "读取文件" } else { "下载" },
        "核验",
        "切换与复检",
    ];
    Model {
        labels,
        states: step_states(stage, cancelling),
        transfer,
        source,
        note,
        tone,
    }
}

fn format_mib(t: Transfer) -> String {
    format!(
        "{:.1} / {:.1} MiB",
        t.done as f64 / MIB,
        t.total as f64 / MIB
    )
}
fn tint(hex: u32, a: f32) -> Rgba {
    let mut c = rgb(hex);
    c.a = a;
    c
}

fn step_cell(label: &'static str, state: StepState) -> Div {
    let (bar, text) = match state {
        StepState::Done => (rgb(MINT), rgb(MINT)),
        StepState::Active => (rgb(BLUE), rgb(TEXT)),
        StepState::Pending => (tint(GREY, 0.24), rgb(GREY)),
        StepState::Cancelling => (rgb(GOLD), rgb(GOLD)),
        StepState::Reverting => (tint(ROLLBACK_WARNING, 0.65), rgb(ROLLBACK_WARNING)),
    };
    let mut cap = small(label).text_size(px(12.)).text_color(text);
    if matches!(
        state,
        StepState::Active | StepState::Cancelling | StepState::Reverting
    ) {
        cap = cap.font_weight(FontWeight::SEMIBOLD);
    }
    stack()
        .flex_1()
        .min_w(px(0.))
        .gap(px(4.))
        .child(div().w_full().h(px(4.)).rounded_full().bg(bar))
        .child(cap)
}

pub(super) fn render(stage: Stage, local: bool, total: Option<u64>, cancelling: bool) -> Div {
    let m = build_model(stage, local, total, cancelling);
    let steps = row().w_full().gap(px(4.)).children(
        m.labels
            .into_iter()
            .zip(m.states)
            .map(|(l, s)| step_cell(l, s)),
    );
    let mut root = stack()
        .w_full()
        .gap(px(8.))
        .p(px(8.))
        .rounded(px(8.))
        .bg(tint(TEXT, 0.04))
        .border_1()
        .border_color(tint(SUBTLE, 0.4))
        .child(steps);
    if let Some(t) = m.transfer {
        let fill = rgb(if cancelling { GOLD } else { BLUE });
        let mut meta = row()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .flex_wrap();
        if let Some(src) = m.source {
            meta = meta.child(small(src).text_size(px(12.)).text_color(rgb(GREY)));
        }
        meta = meta.child(
            small(format_mib(t))
                .text_size(px(13.))
                .text_color(rgb(TEXT))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap(),
        );
        let bar = div()
            .w_full()
            .h(px(6.))
            .rounded_full()
            .overflow_hidden()
            .bg(tint(GREY, 0.24))
            .child(div().h_full().w(relative(t.ratio)).rounded_full().bg(fill));
        root = root.child(meta).child(bar);
    }
    let mut foot = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .flex_wrap();
    if let (None, Some(src)) = (m.transfer, m.source) {
        foot = foot.child(small(src).text_size(px(12.)).text_color(rgb(TEXT)));
    }
    root.child(foot.child(small(m.note).text_size(px(12.)).text_color(rgb(m.tone))))
}

#[cfg(test)]
mod tests {
    use super::{GOLD, ROLLBACK_WARNING, Stage, StepState, build_model, format_mib, step_index};
    const MIB: u64 = 1024 * 1024;
    #[test]
    fn stage_order_and_mode_labels() {
        for s in [Stage::Preparing, Stage::NodeRuntime, Stage::NpmReference] {
            assert_eq!(step_index(s), Some(0));
        }
        for s in [
            Stage::NpmVerify,
            Stage::NpmOffline,
            Stage::NpmStage,
            Stage::Extracting,
            Stage::Checking,
        ] {
            assert_eq!(step_index(s), Some(2));
        }
        for s in [Stage::Activating, Stage::Testing] {
            assert_eq!(step_index(s), Some(3));
        }
        assert_eq!(
            (step_index(Stage::Copying(0)), step_index(Stage::Reverting)),
            (Some(1), None)
        );
        let (loc, net) = (
            build_model(Stage::Copying(0), true, None, false),
            build_model(Stage::Copying(0), false, None, false),
        );
        assert_eq!(
            (loc.labels[1], loc.source, net.labels[1], net.source),
            ("读取文件", Some("本地安装包"), "下载", Some("官方源"))
        );
        assert_eq!(
            build_model(Stage::Testing, false, None, false).states,
            [
                StepState::Done,
                StepState::Done,
                StepState::Done,
                StepState::Active
            ]
        );
    }
    #[test]
    fn shows_selected_registry_and_unknown_length_without_a_fake_percentage() {
        use super::distribution::Origin;
        let resolving = build_model(Stage::NpmResolve(Origin::Mirror), false, Some(1), false);
        assert_eq!(resolving.states[1], StepState::Active);
        assert_eq!(resolving.source, Some(Origin::Mirror.label()));
        assert!(resolving.transfer.is_none());
        let fetching = build_model(Stage::Downloading(Origin::Google, 60), false, None, false);
        assert_eq!(fetching.source, Some(Origin::Google.label()));
        assert!(fetching.transfer.is_none());
    }
    #[test]
    fn reverting_and_cancelling_never_done() {
        for cancel in [false, true] {
            let m = build_model(Stage::Reverting, false, Some(8 * MIB), cancel);
            assert!(
                m.transfer.is_none()
                    && m.states == [StepState::Reverting; 4]
                    && m.tone == ROLLBACK_WARNING
            );
        }
        let m = build_model(Stage::Testing, false, Some(8 * MIB), true);
        let c = build_model(Stage::Copying(4 * MIB), true, Some(8 * MIB), true);
        assert!(
            !m.states.contains(&StepState::Done)
                && m.states[3] == StepState::Cancelling
                && m.tone == GOLD
        );
        assert!(
            !c.states.contains(&StepState::Done)
                && c.states[1] == StepState::Cancelling
                && c.transfer.is_some()
        );
    }
    #[test]
    fn transfer_mib_and_bounds() {
        for (s, tot) in [
            (Stage::Checking, Some(10 * MIB)),
            (Stage::Copying(MIB), None),
            (Stage::Copying(MIB), Some(0)),
        ] {
            let m = build_model(s, false, tot, false);
            assert!(m.transfer.is_none() && !m.note.contains('%'));
        }
        let half = build_model(Stage::Copying(5 * MIB), false, Some(10 * MIB), false);
        let t = half.transfer.expect("valid transfer");
        assert!(
            (t.ratio - 0.5).abs() < 1e-6
                && format_mib(t) == "5.0 / 10.0 MiB"
                && half.states[0] == StepState::Done
                && half.states[1] == StepState::Active
        );
        let over = build_model(Stage::Copying(12 * MIB), true, Some(10 * MIB), false);
        assert!(
            (over.transfer.expect("clamped").ratio - 1.0).abs() < 1e-6
                && over.states[1] == StepState::Active
                && over.states[2] == StepState::Pending
        );
    }
}
