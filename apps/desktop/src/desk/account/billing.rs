//! Report requests carry a handle owned by this screen. Nothing is cached
//! on disk and a late result cannot switch this screen to a different user.
use super::view::panel;
use super::*;
use xingmang_account_service::{
    filters::Filters,
    reports::{Entries, Overview, ReadHandle, Reader, Spend},
};
use xingmang_billing_core::usage::UsageRange;

mod chart;
mod form;
mod list;
mod page;
#[cfg(feature = "ui-tests")]
pub(super) mod probe;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::desk) enum Action {
    Open,
    Back,
    Range(UsageRange),
    Chart,
    List,
    Refresh,
    Page(u64),
    Size(u64),
    Detail(usize),
    Filters,
    Apply,
    Reset,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Overview,
    List,
}

pub(super) struct Billing {
    task: Option<ReadHandle>,
    tab: Tab,
    detail: Option<usize>,
    form: Option<form::Editor>,
    range: UsageRange,
    size: u64,
    overview: Option<Box<Overview>>,
    entries: Option<Box<Entries>>,
}

impl Default for Billing {
    fn default() -> Self {
        Self {
            task: None,
            tab: Tab::Overview,
            detail: None,
            form: None,
            range: UsageRange::Days7,
            size: 20,
            overview: None,
            entries: None,
        }
    }
}

impl Billing {
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.form.as_ref().is_some_and(|f| f.composing(cx))
    }
    pub(super) fn editing(&self, w: &Window, cx: &App) -> bool {
        self.form.as_ref().is_some_and(|f| f.editing(w, cx))
    }
    pub(super) fn exit(&mut self) {
        self.form = None;
        self.detail = None;
        self.task = None;
        self.tab = Tab::Overview;
    }
    pub(super) fn loading(&self) -> bool {
        self.task.is_some()
    }
    fn custom_dates(&self) -> bool {
        self.tab == Tab::List
            && self
                .entries
                .as_ref()
                .is_some_and(|e| !e.filters.start.is_empty() || !e.filters.end.is_empty())
    }
    fn filters(&self) -> Filters {
        self.entries
            .as_ref()
            .map(|r| r.filters.clone())
            .unwrap_or_default()
    }
    fn page(&self) -> u64 {
        self.entries.as_ref().map_or(1, |r| r.page.page)
    }
    fn reload(&self) -> Request {
        match self.tab {
            Tab::Overview => Request::Overview(self.range),
            Tab::List => {
                Request::List(Box::new(self.filters()), self.range, self.page(), self.size)
            }
        }
    }
    fn allow(&self, action: Action) -> bool {
        if action == Action::Back {
            return true;
        }
        if self.task.is_some() || self.detail.is_some() {
            return false;
        }
        if self.form.is_some() {
            return matches!(action, Action::Apply | Action::Reset);
        }
        match action {
            Action::Detail(i) => {
                self.tab == Tab::List
                    && self
                        .entries
                        .as_ref()
                        .is_some_and(|r| i < r.page.records.len())
            }
            Action::Size(size) => self.tab == Tab::List && matches!(size, 10 | 20 | 50 | 100),
            Action::Page(p) => {
                self.tab == Tab::List
                    && self.entries.as_ref().is_some_and(|e| {
                        p > 0
                            && p <= e.page.total.div_ceil(self.size)
                            && p.abs_diff(e.page.page) == 1
                    })
            }
            Action::Filters | Action::Reset | Action::Chart => self.tab == Tab::List,
            Action::List => self.tab == Tab::Overview,
            Action::Range(_) | Action::Refresh => true,
            _ => false,
        }
    }
}

enum Request {
    Overview(UsageRange),
    List(Box<Filters>, UsageRange, u64, u64),
}
enum Ready {
    Overview(UsageRange, Box<Overview>),
    List(UsageRange, u64, Box<Entries>),
}

impl Request {
    fn perform(self, reader: Reader) -> Result<Ready, Failure> {
        Ok(match self {
            Self::Overview(r) => Ready::Overview(r, Box::new(reader.overview(r)?)),
            Self::List(f, r, page, size) => {
                Ready::List(r, size, Box::new(reader.entries(*f, r, page, size)?))
            }
        })
    }
}

impl Desk {
    pub(super) fn copy_request(&mut self, cx: &mut Context<Self>) {
        let a = &mut self.account;
        if a.profile().is_none() {
            return;
        }
        let b = &a.billing;
        let value = b
            .entries
            .as_ref()
            .and_then(|data| data.page.records.get(b.detail?))
            .and_then(|r| r.request_id.clone());
        if let Some(id) = value {
            cx.write_to_clipboard(ClipboardItem::new_string(id));
            a.notice = Some("已复制请求编号。");
        }
    }

    pub(super) fn billing_action(
        &mut self,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Failure> {
        let a = &mut self.account;
        let b = &mut a.billing;
        if a.page == Screen::Billing && !b.allow(action) {
            return Ok(());
        }
        let req = match action {
            Action::Back => {
                b.task = None;
                if b.detail.take().is_some() || b.form.take().is_some() {
                    return Ok(());
                }
                b.exit();
                a.page = Screen::Profile;
                return Ok(());
            }
            Action::Open => {
                if a.page != Screen::Profile {
                    return Err(Failure::Stale);
                }
                a.page = Screen::Billing;
                b.tab = Tab::Overview;
                Request::Overview(b.range)
            }
            Action::Chart => Request::Overview(b.range),
            Action::Refresh => b.reload(),
            Action::Range(range) => {
                if a.realm != Realm::Xingmang || (range == b.range && !b.custom_dates()) {
                    return Ok(());
                }
                if b.tab == Tab::List {
                    let mut filters = b.filters();
                    filters.start.clear();
                    filters.end.clear();
                    Request::List(Box::new(filters), range, 1, b.size)
                } else {
                    Request::Overview(range)
                }
            }
            Action::List => Request::List(Box::new(b.filters()), b.range, 1, b.size),
            Action::Page(page) => Request::List(Box::new(b.filters()), b.range, page, b.size),
            Action::Size(size) => Request::List(Box::new(b.filters()), b.range, 1, size),
            Action::Detail(i) => {
                b.detail = Some(i);
                return Ok(());
            }
            Action::Filters => {
                b.form = Some(form::Editor::new(a.realm, b.filters(), w, cx));
                return Ok(());
            }
            Action::Reset => Request::List(Box::default(), b.range, 1, b.size),
            Action::Apply => {
                let filters = b.form.as_ref().ok_or(Failure::Stale)?.read(cx);
                Request::List(Box::new(filters), b.range, 1, b.size)
            }
        };
        let (handle, reader) = a.session.as_ref().ok_or(Failure::SessionLost)?.reports()?;
        b.task = Some(handle);
        a.generation = a.generation.wrapping_add(1);
        let generation = a.generation;
        if a.online {
            cx.spawn_in(w, async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { req.perform(reader) })
                    .await;
                let _ = this.update_in(cx, |s, w, c| s.finish_billing(generation, result, w, c));
            })
            .detach();
        } else {
            self.finish_billing(generation, req.perform(reader), w, cx);
        }
        Ok(())
    }

    fn finish_billing(
        &mut self,
        generation: u64,
        result: Result<Ready, Failure>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let a = &mut self.account;
        if self.nav.page() != Page::Account
            || a.page != Screen::Billing
            || generation != a.generation
            || a.billing.task.take().is_none()
        {
            return;
        }
        let owner = a.profile().map(|p| p.account);
        let b = &mut a.billing;
        match result {
            Ok(Ready::Overview(range, info)) if Some(info.owner) == owner => {
                if b.range != range {
                    b.entries = None;
                }
                b.tab = Tab::Overview;
                b.range = range;
                b.overview = Some(info);
            }
            Ok(Ready::List(range, size, entries)) if Some(entries.owner) == owner => {
                if range != b.range {
                    b.overview = None;
                }
                b.form = None;
                b.detail = None;
                b.range = range;
                b.tab = Tab::List;
                b.size = size;
                b.entries = Some(entries);
            }
            Err(Failure::SessionLost) => {
                a.session = None;
                a.flow.sign_out();
                a.reset_form(Screen::Login, w, cx);
                a.notice = Some(Failure::SessionLost.message());
            }
            Err(e) => a.notice = Some(e.message()),
            _ => a.notice = Some(Failure::Stale.message()),
        }
        self.scrolls[Page::Account as usize].scroll_to_item(0);
        cx.notify();
    }
}

fn digits(value: u64) -> String {
    let raw = value.to_string();
    let mut out = String::new();
    for (i, c) in raw.chars().enumerate() {
        if i != 0 && (raw.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c);
    }
    out
}
fn wallet(micros: Option<i64>) -> String {
    let Some(n) = micros else { return "—".into() };
    let cents = (n.unsigned_abs() + 5_000) / 10_000;
    let sign = if n < 0 && cents != 0 { "-" } else { "" };
    format!("{sign}${}.{:02}", digits(cents / 100), cents % 100)
}
pub(super) fn cost(value: Option<f64>) -> String {
    let Some(n) = value.filter(|n| n.is_finite() && *n >= 0.0) else {
        return "—".into();
    };
    if n == 0. || n >= 0.01 {
        let cents = (n * 100.).round() as u64;
        return format!("${}.{:02}", digits(cents / 100), cents % 100);
    }
    if n < 1e-8 {
        return "< $0.00000001".into();
    }
    let fixed = format!("{n:.8}");
    let decimals = fixed
        .trim_end_matches('0')
        .len()
        .saturating_sub(2)
        .clamp(4, 8);
    format!("${n:.decimals$}")
}

#[cfg(test)]
mod tests {
    use super::{cost, wallet};
    #[test]
    fn amounts_distinguish_small_missing_negative_and_zero() {
        assert_eq!(cost(None), "—");
        assert_eq!(cost(Some(0.)), "$0.00");
        assert_eq!(cost(Some(0.001)), "$0.0010");
        assert_eq!(cost(Some(1e-8)), "$0.00000001");
        assert_eq!(cost(Some(1e-9)), "< $0.00000001");
        assert_eq!(wallet(Some(-1_230_000_000)), "-$1,230.00");
        assert_eq!(wallet(None), "—");
    }
}
