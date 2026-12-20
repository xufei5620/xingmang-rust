//! Explicit choices are bound to one tool, one profile snapshot and line.
//! Only non-secret file identity is retained while a menu is open.
use super::{Material, Ownership, ownership::Origin};
use crate::{Result, Summary, post_install::Scope, prepare_checked, store};
use std::path::{Path, PathBuf};
use xingmang_account_core::Realm;
use xingmang_route_policy::Line;
use xingmang_storage::profile_tx::SnapshotPin;
use xingmang_tool_planner::Tool;

const CHANGED: &str = "账号或配置已经变化，请重新读取。";
const RECHECK: &str = "写入后未能确认配置，请先检查文件和备份。";

pub struct Selection {
    base: PathBuf,
    tool: Tool,
    pin: SnapshotPin,
    before: Summary,
}

impl Selection {
    pub fn start(base: &Path, tool: Tool) -> Result<Self> {
        if !super::supported(tool) {
            return Err(crate::UNSUPPORTED);
        }
        let files = store(base, tool)?.snapshot()?;
        Ok(Self {
            base: base.to_owned(),
            tool,
            pin: files.pin(),
            before: Summary::from(&files),
        })
    }
    pub fn before(&self) -> Summary {
        self.before
    }
    pub fn current(&self) -> Result<()> {
        if store(&self.base, self.tool)?.snapshot()?.pin() != self.pin {
            return Err(CHANGED);
        }
        Ok(())
    }
    pub fn known_id(&self, registry: &Ownership, scope: Scope) -> Result<Option<u64>> {
        let files = store(&self.base, self.tool)?.snapshot()?;
        if files.pin() != self.pin {
            return Err(CHANGED);
        }
        Ok(registry.current_id(scope, self.tool, &files))
    }

    pub fn apply(
        self,
        identity: Option<(&Ownership, Scope)>,
        realm: Realm,
        line: Line,
        material: Material,
        live: impl Fn() -> bool,
    ) -> Result<Summary> {
        if !live()
            || identity.is_some_and(|(_, scope)| scope.account.realm() != realm)
            || material.key_id.is_some() != identity.is_some()
            || material.model.is_none()
        {
            return Err(CHANGED);
        }
        self.current()?;
        let menu = material.menu.iter().map(String::as_str).collect::<Vec<_>>();
        let plan = prepare_checked(
            &self.base,
            self.tool,
            realm,
            line,
            &material.key,
            material.model.as_deref(),
            &menu,
        )?;
        if plan.expected.pin() != self.pin || !live() {
            return Err(CHANGED);
        }
        if !plan.unchanged() {
            plan.save_settings(&live)?;
        }
        let checked = plan.store.snapshot().map_err(|_| RECHECK)?;
        if !live()
            || !plan.files.matches(&checked)
            || (plan.unchanged() && checked != plan.expected)
        {
            return Err(RECHECK);
        }
        if let (Some((registry, scope)), Some(id)) = (identity, material.key_id) {
            registry
                .confirm(scope, self.tool, &checked, line, Origin::Selected(id))
                .ok_or(RECHECK)?;
            let _ = crate::instructions::seed_once(&self.base, self.tool, &live);
        }
        Ok(Summary::from(&checked))
    }
}
