use super::package_check::{StepState, download_bar, format_mib, step_cell, wrap_row};
use super::*;
use std::cmp::Ordering;
use xingmang_desktop_install::official::{Receipt as Verified, Stage as Phase};

const STEPS: [&str; 5] = ["检查", "下载", "复核", "安装", "清理"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Unavailable,
    Preview,
    NeedProbe,
    Occupied,
    NeedPackage,
    NeedAccount,
    Ready,
}
pub(super) fn action(mode: Mode, cx: &Context<Desk>) -> Div {
    let (status, tone, hint) = mode_copy(mode, cfg!(target_os = "macos"));
    let mut top = wrap_row(8.0).justify_between().child(badge(status, tone));
    if can_request_install(mode) {
        let install = interactive("first-install-request", Desk::request_desktop_add, cx);
        top = top.child(control(install, I::Check, "安装到本机", true));
    }
    stack().gap(px(4.0)).child(top).child(small(hint))
}

pub(super) fn confirm(tool: Tool, receipt: &Verified, cx: &Context<Desk>) -> Div {
    let title = tool.title();
    let is_macos = cfg!(target_os = "macos");
    let heading_row = heading(format!("安装 {title} 到本机"));
    let meta = wrap_row(6.0)
        .child(badge("真实安装", MINT))
        .child(badge(format!("版本 {}", receipt.version), BLUE))
        .child(badge(
            format!("重新下载 {}", format_mib(receipt.bytes)),
            GREY,
        ));
    let detail = div().child(confirm_detail(is_macos));
    let notes = stack()
        .gap(px(5.0))
        .children(install_notes(is_macos, tool).into_iter().map(small));
    let actions = wrap_row(9.0)
        .child(control(
            interactive("first-install-confirm", Desk::approve_tool, cx),
            I::Check,
            "确认安装到本机",
            true,
        ))
        .child(control(
            interactive("first-install-dismiss", Desk::dismiss_tool, cx),
            I::X,
            "取消",
            false,
        ));
    home::frame()
        .gap(px(14.0))
        .child(heading_row)
        .child(meta)
        .child(detail)
        .child(notes)
        .child(rule())
        .child(actions)
}

pub(super) fn progress(
    tool: Tool,
    phase: Phase,
    sealed: bool,
    cancelling: bool,
    cx: &Context<Desk>,
) -> Div {
    let title = tool.title();
    let states = step_states(phase, sealed, cancelling);
    let (badge_text, badge_tone) = status_badge(phase, sealed, cancelling);
    let (stage_label, note, note_tone) = stage_copy(phase, sealed, cancelling);

    let title_row = heading(format!("安装 {title}"));
    let status_row = wrap_row(8.0)
        .child(badge(badge_text, badge_tone))
        .child(small(stage_label));
    let steps = row().flex_wrap().gap(px(6.0)).children(
        STEPS
            .into_iter()
            .zip(states)
            .map(|(label, state)| step_cell(label, state)),
    );
    let transfer = match (sealed, phase) {
        (false, Phase::Downloading(done, total)) => Some(download_bar(done, total, cancelling)),
        _ => None,
    };
    let cancel_row = can_cancel(phase, sealed, cancelling).then(|| {
        let cancel = interactive("first-install-cancel", Desk::cancel_package, cx);
        stack()
            .gap(px(6.0))
            .child(rule())
            .child(wrap_row(8.0).child(control(cancel, I::X, "取消安装", false)))
            .child(small(
                "检查、下载、解包与验签阶段可随时取消，取消后会清理临时文件。",
            ))
    });

    home::frame()
        .gap(px(12.0))
        .child(title_row)
        .child(status_row)
        .child(steps)
        .children(transfer)
        .child(small(note).text_color(rgb(note_tone)))
        .children(cancel_row)
}
fn can_request_install(mode: Mode) -> bool {
    mode == Mode::Ready
}

fn can_cancel(phase: Phase, sealed: bool, cancelling: bool) -> bool {
    !sealed
        && !cancelling
        && matches!(
            phase,
            Phase::CheckingVersion
                | Phase::Downloading(_, _)
                | Phase::Extracting
                | Phase::Verifying
        )
}

fn mode_copy(mode: Mode, is_macos: bool) -> (&'static str, u32, &'static str) {
    match mode {
        Mode::Unavailable => ("仅验证", GREY, "当前系统暂不提供此应用的首次安装。"),
        Mode::Preview => (
            "练习模式",
            GREY,
            "可检测应用并验证官方安装包。本预览不会安装桌面应用。",
        ),
        Mode::NeedAccount => (
            "需要登录",
            GOLD,
            "请先登录星芒账号，安装前会检查余额或订阅。",
        ),
        Mode::NeedProbe => (
            "首次安装",
            BLUE,
            "请先点「检测本机」，确认这台电脑尚未安装该应用。",
        ),
        Mode::Occupied => ("已检测到应用", GREY, "保留当前程序，不执行覆盖安装。"),
        Mode::NeedPackage => (
            "需验证安装包",
            BLUE,
            "请先验证官方安装包，再核对要安装的版本。",
        ),
        Mode::Ready => (
            "可全新安装",
            MINT,
            if is_macos {
                "确认后安装到个人应用程序目录。"
            } else {
                "确认后仅为 Windows 当前用户安装。"
            },
        ),
    }
}

fn confirm_detail(macos: bool) -> &'static str {
    if macos {
        "应用将安装到个人应用程序目录（~/Applications）。"
    } else {
        "只为 Windows 当前用户安装，无需管理员权限。"
    }
}
const NOTES: [&str; 4] = [
    "将重新下载同一份官方安装包，占用流量和磁盘空间。版本、签名或文件内容有变化时会停止。",
    "不会覆盖已安装的应用。星芒不会关闭其他程序，也不会自动打开新应用。",
    "这一步只安装程序，不会写入星芒密钥或切换现有账号。",
    "交给系统安装前可取消。开始安装后请等待系统确认结果。",
];

fn install_notes(macos: bool, tool: Tool) -> [&'static str; 4] {
    let mut notes = NOTES;
    if !macos && tool == Tool::AntigravityDesktop {
        notes[1] = "将运行 Google 的静默安装程序，可能创建快捷方式、注册更新程序或打开应用。";
    }
    notes
}

fn step_states_at(idx: usize, attention: bool) -> [StepState; 5] {
    std::array::from_fn(|i| match (attention, i.cmp(&idx)) {
        (true, Ordering::Equal) => StepState::Cancelling,
        (_, Ordering::Greater) => StepState::Pending,
        (_, Ordering::Less) => StepState::Done,
        (false, Ordering::Equal) => StepState::Active,
    })
}

fn step_states(phase: Phase, sealed: bool, cancelling: bool) -> [StepState; 5] {
    match phase {
        Phase::Outdated { .. } => step_states_at(2, true),
        Phase::Cleaning if sealed => [
            StepState::Pending,
            StepState::Pending,
            StepState::Pending,
            StepState::Pending,
            StepState::Active,
        ],
        Phase::Cleaning => [
            StepState::Pending,
            StepState::Pending,
            StepState::Pending,
            StepState::Pending,
            StepState::Cancelling,
        ],
        _ if sealed => step_states_at(3, false),
        Phase::CheckingVersion => step_states_at(0, cancelling),
        Phase::Downloading(_, _) => step_states_at(1, cancelling),
        Phase::Extracting | Phase::Verifying => step_states_at(2, cancelling),
    }
}

fn status_badge(phase: Phase, sealed: bool, cancelling: bool) -> (&'static str, u32) {
    match phase {
        Phase::Outdated { .. } => ("版本不符", GOLD),
        Phase::Cleaning if sealed => ("收尾中", BLUE),
        Phase::Cleaning if cancelling => ("正在取消", GOLD),
        Phase::Cleaning => ("正在清理", GOLD),
        _ if sealed => ("系统安装中", BLUE),
        _ if cancelling => ("正在取消", GOLD),
        Phase::CheckingVersion
        | Phase::Downloading(_, _)
        | Phase::Extracting
        | Phase::Verifying => ("准备安装", BLUE),
    }
}

fn stage_copy(phase: Phase, sealed: bool, cancelling: bool) -> (&'static str, &'static str, u32) {
    match phase {
        Phase::Cleaning => ("清理临时文件", "请等待系统返回结果。", GREY),
        Phase::Outdated { .. } => ("已停止", "安装包版本低于厂商清单要求。", GOLD),
        _ if sealed => (
            "正在安装并复检",
            "已交给系统安装，无法取消。请不要重复安装。",
            GOLD,
        ),
        _ if cancelling => ("正在停止", "正在清理本次下载的临时文件。", GOLD),
        Phase::CheckingVersion => ("准备安装", "复核当前账号、安装位置和官方版本。", GREY),
        Phase::Downloading(_, _) => ("重新下载", "下载完成后会对照已验证的文件摘要。", GREY),
        Phase::Extracting => ("解压安装包", "应用仍在临时目录中。", GREY),
        Phase::Verifying => ("核对安装包", "检查发行者、版本和文件内容。", GREY),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Mode, Phase, StepState, can_cancel, can_request_install, confirm_detail, stage_copy,
        step_states,
    };
    #[test]
    fn only_verified_and_unoccupied_online_installations_have_a_second_step() {
        for mode in [
            Mode::Unavailable,
            Mode::NeedProbe,
            Mode::Preview,
            Mode::Occupied,
            Mode::NeedPackage,
            Mode::NeedAccount,
        ] {
            assert!(!can_request_install(mode));
        }
        assert!(can_request_install(Mode::Ready));
        assert!(confirm_detail(true).contains("~/Applications"));
        assert!(confirm_detail(false).contains("当前用户"));
        use super::{Tool, install_notes};
        assert!(install_notes(false, Tool::AntigravityDesktop)[1].contains("静默安装"));
        assert!(!install_notes(true, Tool::AntigravityDesktop)[1].contains("静默安装"));
        assert!(!install_notes(false, Tool::CodexDesktop)[1].contains("静默安装"));
    }
    #[test]
    fn cleanup_and_native_handoff_never_offer_cancel_or_claim_success() {
        for phase in [
            Phase::CheckingVersion,
            Phase::Downloading(4, 7),
            Phase::Extracting,
            Phase::Verifying,
        ] {
            assert!(can_cancel(phase, false, false));
            assert!(!can_cancel(phase, true, false));
            assert!(!can_cancel(phase, false, true));
            assert!(stage_copy(phase, true, false).1.contains("无法取消"));
            assert_eq!(step_states(phase, true, false)[3], StepState::Active);
        }
        for sealed in [true, false] {
            assert!(!can_cancel(Phase::Cleaning, sealed, false));
            assert!(
                !stage_copy(Phase::Cleaning, sealed, false)
                    .1
                    .contains("成功")
            );
        }
    }
}
