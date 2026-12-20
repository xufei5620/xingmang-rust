//! 可选的回退提示。记录不含路径，不授权安装，也不会打开上一版的目录。
//! 安装标记换过、任一版本退出可信清单或记录不再精确匹配时，提示自动失效。

use super::{BUSY, NONE, Result, Slots, Spec, decode, fingerprint, remove, running, tools};
use crate::{Channel, Tool};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};
use xingmang_install_core::version_history::{Catalog, History, InstallOrigin};

fn millis(time: SystemTime) -> Result<u64> {
    let elapsed = time.duration_since(UNIX_EPOCH).map_err(|_| BUSY)?;
    elapsed.as_millis().try_into().map_err(|_| BUSY)
}

impl Slots<'_> {
    // 从本次已提交的标记和两份内置清单重建唯一可接受的记录。以原子切换标记的
    // 最后写入时间为准，修改历史文件不能延长期限。相同内容的替换文件也会失效。
    fn receipt(&self, from: &Spec, to: &Spec) -> Result<Option<(History, Vec<u8>)>> {
        if from.tool != to.tool || self.tool != self.root.join("apps").join(to.id()) {
            return Err(BUSY);
        }
        let active = decode(self.previous.as_deref())?.ok_or(BUSY)?;
        let path = self.tool.join("state");
        let marker = tools::open_source(&path)?;
        let (volume, index) = tools::identity(&marker)?;
        let stamp = marker
            .metadata()
            .and_then(|m| m.modified())
            .map_err(|_| BUSY)?;
        self.check_identity(&self.tool.join(active))?;
        tools::same_file(&path, &marker)?;

        let mut history = History::default();
        if !history.record(
            to.tool,
            Some(&from.version),
            Some(&to.version),
            true,
            millis(stamp)?,
        ) {
            return Ok(None);
        }
        let mut bytes = format!(
            "XM-REVERT-1\n{active}\n{volume}:{index}\n{}\n{}\n",
            from.tree, to.tree
        )
        .into_bytes();
        bytes.extend(history.encode());
        Ok(Some((history, bytes)))
    }

    /// 仅在 finalize 成功后调用。from 只接受锁内确认过摘要的另一频道。
    /// 调用方忽略记录错误，不能因此撤销一次已成功的安装。
    pub(crate) fn remember(&self, from: Option<&Spec>, to: &Spec) -> Result<()> {
        if self.staging.is_some() {
            return Err(BUSY);
        }
        let Some(from) = from else {
            return self.forget_history();
        };
        let Some((_, after)) = self.receipt(from, to)? else {
            return self.forget_history();
        };
        let folder = self.tool.join("history");
        tools::ensure_private(&folder)?;
        let before = tools::marker(&folder)?;
        self.check_identity(&self.previous()?.ok_or(BUSY)?)?;
        tools::switch(&folder, before.as_deref(), &after)
    }

    /// 首装、修复、降级、卸载后使原有提示失效。没有历史时无需建目录。
    pub(crate) fn forget_history(&self) -> Result<()> {
        self.lock.check(self.root)?;
        let active = tools::marker(&self.tool)?;
        if self.staging.is_some() || (active != self.previous && active.as_deref() != Some(NONE)) {
            return Err(BUSY);
        }
        let folder = self.tool.join("history");
        if tools::check_directory(&folder).is_ok()
            && let Some(old) = tools::marker(&folder)?
            && old != NONE
        {
            tools::switch(&folder, Some(&old), NONE)?;
        }
        Ok(())
    }

    // 校验时已经持有安装锁，不能再次尝试获取同一把锁。
    pub(crate) fn confirm_rollback(&self, current: &Spec, target: &Spec) -> Result<()> {
        if self.eligible(target, current, millis(SystemTime::now())?)? {
            Ok(())
        } else {
            Err("回退记录已失效，请重新检查当前版本。")
        }
    }

    fn eligible(&self, from: &Spec, to: &Spec, now: u64) -> Result<bool> {
        let Some((history, expected)) = self.receipt(from, to)? else {
            return Ok(false);
        };
        let available = [from.version.as_str()];
        let catalog = Catalog::new(to.tool, &available, None);
        let previous = history.revert(&catalog, Some(&to.version), InstallOrigin::Managed, now);
        Ok(previous == Some(from.version.as_str())
            && tools::marker(&self.tool.join("history"))? == Some(expected))
    }
}

/// 在已装状态复检通过后查询。只给菜单建议，确认后仍须重新验证并走正常安装。
/// 只读查询不建目录、不恢复未完成切换、不执行 CLI。取消照常上报。
pub fn rollback_channel(
    root: &Path,
    tool: Tool,
    current: Channel,
    cancel: &AtomicBool,
) -> Result<Option<Channel>> {
    running(cancel)?;
    let other = match current {
        Channel::Recommended => Channel::Alternate,
        Channel::Alternate => Channel::Recommended,
    };
    let inspect = || -> Result<bool> {
        let to = Spec::selected(tool, current)?;
        let from = Spec::selected(tool, other)?;
        tools::check_directory(&root.join("apps").join(to.id()).join("history"))?;
        let lock_path = root.join(".tools.lock");
        let existing = tools::open_source(&lock_path)?;
        let slots = remove::current(root, &to)?;
        tools::same_file(&lock_path, &existing)?;
        if !slots.eligible(&from, &to, millis(SystemTime::now())?)? {
            return Ok(false);
        }
        // 上次复检的锁已经释放，只在有候选记录时再核对现用版本的文件与发布者。
        fingerprint::verify(&slots.previous()?.ok_or(BUSY)?, &to, cancel)?;
        slots.eligible(&from, &to, millis(SystemTime::now())?)
    };
    let eligible = inspect().unwrap_or(false);
    running(cancel)?;
    Ok(eligible.then_some(other))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use xingmang_install_core::version_history::REVERT_WINDOW_MS;

    fn specs() -> (Spec, Spec) {
        let get = |channel| Spec::target_spec(Tool::Codex, "windows", "x86_64", channel).unwrap();
        (get(Channel::Recommended), get(Channel::Alternate))
    }

    // 仅模拟临时目录的标记提交，不运行程序。空目录不会通过对外查询的发布者校验。
    fn commit<'a>(root: &'a Path, prior: Option<&Spec>, target: &Spec) -> Slots<'a> {
        let mut slots = Slots::open(root, target).unwrap();
        slots.prepare().unwrap();
        slots.activate().unwrap();
        assert!(slots.remember(prior, target).is_err());
        slots.finalize().unwrap();
        slots.remember(prior, target).unwrap();
        slots
    }

    fn stamp(slots: &Slots<'_>) -> u64 {
        millis(
            fs::metadata(slots.tool.join("state"))
                .unwrap()
                .modified()
                .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn read_does_not_create_directories_or_offer_unverified_bundles() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let query =
            |cancel: &AtomicBool| rollback_channel(root, Tool::Codex, Channel::Alternate, cancel);
        let running = AtomicBool::new(false);
        assert_eq!(query(&running), Ok(None));
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
        let (old, new) = specs();
        let first = commit(root, None, &old);
        assert!(!first.tool.join("history").exists());
        drop(first);
        drop(commit(root, Some(&old), &new));
        assert_eq!(query(&running), Ok(None));
        assert_eq!(query(&AtomicBool::new(true)), Err(crate::CANCELLED));
    }

    #[test]
    fn exact_receipt_expires_and_rejects_a_replaced_active_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let (old, new) = specs();
        drop(commit(tmp.path(), None, &old));
        let slots = commit(tmp.path(), Some(&old), &new);
        let now = stamp(&slots);
        let eligible = |at| slots.eligible(&old, &new, at).unwrap();
        assert!(eligible(now + REVERT_WINDOW_MS));
        assert!(!eligible(now + REVERT_WINDOW_MS + 1));
        assert!(!eligible(now - 1));
        let (mut changed, _) = specs();
        changed.tree = "different archive contents";
        assert!(!slots.eligible(&changed, &new, now).unwrap());
        let id = slots.previous.as_deref().unwrap();
        tools::switch(&slots.tool, Some(id), id).unwrap();
        assert!(!eligible(now));
    }

    #[test]
    fn corruption_reinstallation_downgrade_and_removal_disable_old_suggestions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (old, new) = specs();
        drop(commit(root, None, &old));
        let slots = commit(root, Some(&old), &new);
        let folder = slots.tool.join("history");
        let bytes = tools::marker(&folder).unwrap().unwrap();
        tools::switch(&folder, Some(&bytes), b"broken").unwrap();
        assert!(!slots.eligible(&old, &new, stamp(&slots)).unwrap());
        drop(slots);
        let fresh = commit(root, None, &new);
        assert_eq!(tools::marker(&folder).unwrap().as_deref(), Some(NONE));
        tools::switch(&folder, Some(NONE), &bytes).unwrap();
        assert!(!fresh.eligible(&old, &new, stamp(&fresh)).unwrap());
        drop(fresh);
        drop(commit(root, Some(&new), &old));
        assert_eq!(tools::marker(&folder).unwrap().as_deref(), Some(NONE));
        let slots = commit(root, Some(&old), &new);
        tools::switch(&slots.tool, slots.previous.as_deref(), NONE).unwrap();
        slots.forget_history().unwrap();
        assert_eq!(tools::marker(&folder).unwrap().as_deref(), Some(NONE));
    }
}
