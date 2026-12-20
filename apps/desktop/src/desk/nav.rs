use std::collections::VecDeque;
use xingmang_tool_planner::Tool;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Page {
    #[default]
    Home,
    Create,
    History,
    Guide,
    Inspect,
    Account,
    Manage,
}

impl Page {
    pub(super) const ALL: [Self; 7] = [
        Self::Home,
        Self::Create,
        Self::History,
        Self::Guide,
        Self::Inspect,
        Self::Account,
        Self::Manage,
    ];

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Home => "首页",
            Self::Create => "创作",
            Self::History => "记录",
            Self::Guide => "教程",
            Self::Inspect => "检查",
            Self::Account => "账号",
            Self::Manage => "安装与配置",
        }
    }

    fn keywords(self) -> &'static str {
        match self {
            Self::Home => "概览 工具管理 安装卸载 准备 home dashboard tools",
            Self::Create => "工作区 无限画布 作品库 项目 create studio canvas",
            Self::History => "历史记录 最近访问 history recent",
            Self::Guide => "帮助中心 使用指南 新手入门 guide tutorial help",
            Self::Account if cfg!(feature = "legacy-account") => {
                "账户 个人中心 登录 隐私政策 用户协议 余额 account sign in"
            }
            Self::Account => {
                "账户 个人中心 登录 注册 隐私政策 用户协议 验证器 余额 account sign in register"
            }
            Self::Manage => "管理工具 密钥 线路 备份 恢复 安装包 install config cli",
            Self::Inspect => "环境检测 健康检查 诊断 自检 inspect health diagnostics check",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Target {
    Page(Page),
    Canvas,
    Open,
    Import,
    New,
    Projects,
    Detect,
    Tool(Tool),
    Manage(Tool),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Hit {
    pub title: &'static str,
    pub hint: &'static str,
    pub target: Target,
}

fn tool_keywords(tool: Tool) -> &'static str {
    match tool {
        Tool::Claude | Tool::Codex | Tool::Grok => "命令行 终端 cli",
        Tool::AntigravityCli => "命令行 终端 cli agy",
        Tool::ClaudeDesktop | Tool::CodexDesktop | Tool::AntigravityDesktop => "桌面端 desktop",
        Tool::WorkBuddy => "桌面端 腾讯 desktop work buddy",
    }
}

impl Target {
    fn entry(self) -> (Hit, &'static str) {
        let (title, hint, keywords) = match self {
            Self::Page(page) => (page.title(), "前往页面", page.keywords()),
            Self::Canvas => ("显示画布", "回到当前画布", "无限画布 canvas show"),
            Self::Open => (
                "打开画布",
                "选择本地工程",
                "打开工程 打开项目 open canvas xmcanvas",
            ),
            Self::Import => (
                "导入旧工程",
                "选择旧画布或工作流 JSON",
                "导入画布 导入工作流 import legacy canvas workflow",
            ),
            Self::New => ("新建画布", "创建空白工程", "新建项目 新建工程 new canvas"),
            Self::Projects => (
                "项目文件夹",
                "浏览本地画布和备份",
                "项目目录 浏览项目 projects folder canvas",
            ),
            Self::Detect => (
                "检查本机工具入口",
                "查找本地工具",
                "重新检测 检查工具 检测工具 扫描 detect check scan tools",
            ),
            Self::Tool(tool) => (tool.title(), "查看准备步骤", tool_keywords(tool)),
            Self::Manage(tool) => (tool.title(), "安装与配置", tool_keywords(tool)),
        };
        (
            Hit {
                title,
                hint,
                target: self,
            },
            keywords,
        )
    }
}

const HISTORY_LIMIT: usize = 64;

#[derive(Default)]
pub(super) struct Navigation {
    page: Page,
    history: VecDeque<Page>,
    // 后退也会改变最近访问顺序，不能只读后退栈。
    recent: Vec<Page>,
}

impl Navigation {
    pub(super) fn page(&self) -> Page {
        self.page
    }

    pub(super) fn visit(&mut self, page: Page) {
        if page == self.page {
            return;
        }
        if self.history.len() == HISTORY_LIMIT {
            self.history.pop_front();
        }
        self.history.push_back(self.page);
        self.enter(page);
    }

    pub(super) fn back(&mut self) -> bool {
        let Some(page) = self.history.pop_back() else {
            return false;
        };
        self.enter(page);
        true
    }

    fn enter(&mut self, page: Page) {
        self.recent.retain(|&p| p != page);
        self.recent.insert(0, self.page);
        self.page = page;
    }

    /// tools 由首页按平台和架构筛选，搜索不再补入其他工具。
    pub(super) fn matches(&self, query: &str, tools: &[Tool]) -> Vec<Hit> {
        use Target::{Canvas, Detect, Import, New, Open, Projects};

        let query = query.trim();
        let (commands, pages, text) = if let Some(text) = query.strip_prefix(['>', '＞']) {
            (true, false, text)
        } else if let Some(text) = query.strip_prefix(['/', '／']) {
            (false, true, text)
        } else {
            (true, true, query)
        };
        let text = text.trim_start().to_ascii_lowercase();
        let words: Vec<_> = text.split_whitespace().collect();
        let mut targets = Vec::new();
        if commands {
            targets.extend([Canvas, Open, Detect]);
        }
        if pages && words.is_empty() {
            targets.extend(self.recent.iter().copied().map(Target::Page));
        }
        if commands {
            targets.extend([New, Import, Projects]);
        }
        if pages {
            targets.extend(Page::ALL.map(Target::Page));
        }
        if commands {
            targets.extend(tools.iter().copied().map(Target::Tool));
        }

        let mut hits: Vec<Hit> = Vec::new();
        for target in targets {
            if hits.iter().any(|hit| hit.target == target) {
                continue;
            }
            let (hit, keywords) = target.entry();
            if !words.is_empty() {
                let mut index = format!("{} {} {keywords}", hit.title, hit.hint);
                index.make_ascii_lowercase();
                if !words.iter().all(|word| index.contains(*word)) {
                    continue;
                }
            }
            hits.push(hit);
        }
        if !words.is_empty() {
            hits.sort_by_cached_key(|hit| {
                let title = hit.title.to_ascii_lowercase();
                (
                    title != text,
                    !words.iter().all(|word| title.contains(*word)),
                )
            });
        }
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_skips_refreshes_and_keeps_only_the_latest_visits() {
        let mut nav = Navigation::default();
        assert_eq!(nav.page(), Page::Home);
        assert!(!nav.back());
        for _ in 0..HISTORY_LIMIT {
            nav.visit(Page::Guide);
            nav.visit(Page::Guide);
            nav.visit(Page::Home);
        }
        for i in 0..HISTORY_LIMIT {
            assert!(nav.back());
            assert_eq!(
                nav.page(),
                if i % 2 == 0 { Page::Guide } else { Page::Home }
            );
        }
        assert!(!nav.back());
    }

    #[test]
    fn empty_search_includes_recent_pages_once_even_after_back() {
        let mut nav = Navigation::default();
        nav.visit(Page::Create);
        nav.visit(Page::Guide);
        assert!(nav.back());
        let hits = nav.matches("  ", &[]);
        assert_eq!(hits[0].target, Target::Canvas);
        assert_eq!(hits[3].target, Target::Page(Page::Guide));
        assert_eq!(hits[4].target, Target::Page(Page::Home));
        assert_eq!(hits.len(), 6 + Page::ALL.len());
    }

    #[test]
    fn filters_accept_both_widths_and_match_all_terms_across_fields() {
        let nav = Navigation::default();
        for prefix in ["/", "／"] {
            let pages = nav.matches(prefix, &[Tool::Claude]);
            assert_eq!(
                pages.iter().map(|h| h.target).collect::<Vec<_>>(),
                Page::ALL.map(Target::Page)
            );
            assert_eq!(
                nav.matches(&format!(" {prefix} 安装卸载 HOME"), &[])[0].target,
                Target::Page(Page::Home)
            );
        }
        for prefix in [">", "＞"] {
            let commands = nav.matches(prefix, &[Tool::Claude]);
            assert!(
                commands
                    .iter()
                    .all(|h| !matches!(h.target, Target::Page(_)))
            );
            let hits = nav.matches(&format!("{prefix}  画布  JSON"), &[]);
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].target, Target::Import);
        }
        assert_eq!(
            nav.matches("检查", &[])[0].target,
            Target::Page(Page::Inspect)
        );
    }

    #[test]
    fn tools_are_visible_unique_and_only_offer_preparation() {
        let nav = Navigation::default();
        let tools = [Tool::Codex, Tool::Codex, Tool::ClaudeDesktop];
        assert!(nav.matches("codex 桌面", &tools).is_empty());
        assert!(nav.matches("grok", &tools).is_empty());
        let hits = nav.matches("＞ 命令行 CoDeX", &tools);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].target, Target::Tool(Tool::Codex));
        assert_eq!(hits[0].hint, "查看准备步骤");
    }
}
