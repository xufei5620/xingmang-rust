//! Offline picker for one tool. Hosts provide only display metadata and Unix seconds.
//! Restart on configuration changes. Even a same-user sign-in must call switch_account.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use xingmang_account_core::AccountId;

const MAX_KEYS: usize = 10_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyStatus {
    Enabled,
    Disabled,
    Expired,
    Exhausted,
}

/// Only the already public suffix is accepted. Neither a mask nor a name proves ownership.
#[derive(Clone)]
pub struct KeySummary {
    account: AccountId,
    id: u64,
    name: String,
    group: String,
    masked: String,
    status: KeyStatus,
    expires_at: Option<u64>,
}

impl KeySummary {
    pub fn new(
        account: AccountId,
        id: u64,
        name: &str,
        group: &str,
        public_suffix: &str,
        status: KeyStatus,
        expires_at: Option<u64>,
    ) -> Option<Self> {
        if !(1..(1_u64 << 53)).contains(&id)
            || public_suffix.len() > 4
            || !public_suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            || [name, group].iter().any(|s| {
                s.len() > 512
                    || s.trim().is_empty()
                    || s.encode_utf16().count() > 128
                    || s.chars().any(char::is_control)
                    || s.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                        .any(|word| word.to_ascii_lowercase().starts_with("sk-"))
                    || s.to_ascii_lowercase().contains("bearer ")
            })
        {
            return None;
        }
        Some(Self {
            account,
            id,
            name: name.trim().into(),
            group: group.trim().into(),
            masked: format!("••••••••{public_suffix}"),
            status,
            expires_at,
        })
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn group(&self) -> &str {
        &self.group
    }

    pub fn masked(&self) -> &str {
        &self.masked
    }

    pub fn available(&self, now: u64) -> bool {
        self.status == KeyStatus::Enabled && self.expires_at.is_none_or(|end| now < end)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyChoice {
    Current,
    Automatic,
    Other(u64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageProgress {
    Stale,
    More,
    Complete,
    Incomplete,
}

/// Echo the original Arc to the picker. Its identity is unique even across reopened dialogs.
pub struct PageRequest {
    pub account: AccountId,
    pub page: usize,
}

pub struct KeyPage {
    pub page: usize,
    pub page_size: usize,
    pub total: usize,
    pub rows: Vec<KeySummary>,
}

#[derive(Default)]
pub struct KeyOptions {
    account: Option<AccountId>,
    current: Option<KeySummary>,
    preferred: Option<KeyChoice>,
    pending: Option<Arc<PageRequest>>,
    shape: Option<(usize, usize)>,
    ids: HashSet<u64>,
    rows: Vec<KeySummary>,
    incomplete: bool,
}

impl KeyOptions {
    pub fn new(account: AccountId, current: Option<KeySummary>, now: u64) -> Self {
        let current = current.filter(|row| row.account == account && row.available(now));
        let preferred = if current.is_some() {
            KeyChoice::Current
        } else {
            KeyChoice::Automatic
        };
        Self {
            account: Some(account),
            current,
            preferred: Some(preferred),
            ..Self::default()
        }
    }

    pub fn switch_account(&mut self, account: AccountId, current: Option<KeySummary>, now: u64) {
        *self = Self::new(account, current, now);
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn begin_refresh(&mut self) -> Option<Arc<PageRequest>> {
        let account = self.account?;
        self.rows.clear();
        self.ids.clear();
        self.shape = None;
        self.incomplete = false;
        self.pending = Some(Arc::new(PageRequest { account, page: 1 }));
        self.pending()
    }

    pub fn pending(&self) -> Option<Arc<PageRequest>> {
        self.pending.clone()
    }

    fn owns(&self, request: &Arc<PageRequest>) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(p, request))
    }

    pub fn failed(&mut self, request: &Arc<PageRequest>) -> PageProgress {
        if !self.owns(request) {
            return PageProgress::Stale;
        }
        self.pending = None;
        self.rows.clear();
        self.ids.clear();
        self.incomplete = true;
        PageProgress::Incomplete
    }

    pub fn accept_page(
        &mut self,
        request: &Arc<PageRequest>,
        page: KeyPage,
        now: u64,
    ) -> PageProgress {
        if !self.owns(request) {
            return PageProgress::Stale;
        }
        let shape = (page.total, page.page_size);
        if page.page != request.page
            || !(1..=100).contains(&page.page_size)
            || page.total > MAX_KEYS
            || self.shape.is_some_and(|previous| previous != shape)
            || page.rows.len()
                != page
                    .total
                    .saturating_sub(self.rows.len())
                    .min(page.page_size)
            || page
                .rows
                .iter()
                .any(|row| row.account != request.account || !self.ids.insert(row.id))
        {
            return self.failed(request);
        }
        self.shape = Some(shape);
        self.rows.extend(page.rows);
        if self.rows.len() < page.total {
            self.pending = Some(Arc::new(PageRequest {
                account: request.account,
                page: request.page + 1,
            }));
            return PageProgress::More;
        }
        self.pending = None;
        self.ids.clear();
        // Only an exact identifier in a complete account snapshot can update a known key.
        if let Some(current) = &self.current {
            self.current = self.rows.iter().find(|row| row.id == current.id).cloned();
        }
        // A disappeared ID must not silently become selected again on a later refresh.
        self.preferred = self.selected(now);
        PageProgress::Complete
    }

    pub fn current(&self) -> Option<&KeySummary> {
        self.current.as_ref()
    }

    /// Keep a previously selected ID as the representative when duplicate names change order.
    pub fn alternatives(&self, now: u64) -> Vec<&KeySummary> {
        if self.pending.is_some() {
            return Vec::new();
        }
        let mut seen = HashMap::new();
        let mut options = Vec::new();
        for row in self.rows.iter().filter(|row| row.available(now)) {
            let pair = (row.name(), row.group());
            if self.current.as_ref().is_some_and(|c| {
                row.id == c.id || (c.available(now) && pair == (c.name(), c.group()))
            }) {
                continue;
            }
            let position = *seen.entry(pair).or_insert(options.len());
            if position == options.len() {
                options.push(row);
            } else if self.preferred == Some(KeyChoice::Other(row.id)) {
                options[position] = row;
            }
        }
        options
    }

    fn allowed(&self, choice: KeyChoice, now: u64) -> bool {
        match choice {
            KeyChoice::Automatic => self.account.is_some(),
            KeyChoice::Current => self.current.as_ref().is_some_and(|row| row.available(now)),
            KeyChoice::Other(id) => self.alternatives(now).iter().any(|row| row.id == id),
        }
    }

    pub fn select(&mut self, choice: KeyChoice, now: u64) -> bool {
        if !self.allowed(choice, now) {
            return false;
        }
        self.preferred = Some(choice);
        true
    }

    pub fn selected(&self, now: u64) -> Option<KeyChoice> {
        self.preferred.filter(|&choice| self.allowed(choice, now))
    }

    pub fn notice(&self, now: u64) -> Option<&'static str> {
        if self.incomplete {
            Some("密钥列表未能刷新完整，请重试。")
        } else if self.pending.is_none() && self.account.is_some() && self.selected(now).is_none() {
            Some("原来选的密钥已不可用，请重新选择。")
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xingmang_account_core::Realm;

    fn owner() -> AccountId {
        AccountId::new(Realm::Xingmang, 7).unwrap()
    }

    fn key(id: u64, group: &str) -> KeySummary {
        KeySummary::new(owner(), id, "简报", group, "1234", KeyStatus::Enabled, None).unwrap()
    }

    fn page(page: usize, total: usize, rows: Vec<KeySummary>) -> KeyPage {
        KeyPage {
            page,
            page_size: 2,
            total,
            rows,
        }
    }

    #[test]
    fn waits_for_all_rows_before_grouping_and_never_matches_by_suffix() {
        let mut picker = KeyOptions::new(owner(), Some(key(1, "A")), 0);
        assert_eq!(picker.selected(0), Some(KeyChoice::Current));
        let first = picker.begin_refresh().unwrap();
        let rows = vec![key(1, "A"), key(2, "B")];
        assert_eq!(
            picker.accept_page(&first, page(1, 4, rows), 0),
            PageProgress::More
        );
        assert!(picker.alternatives(0).is_empty());
        let second = picker.pending().unwrap();
        assert_eq!(second.page, 2);
        assert_eq!(picker.failed(&first), PageProgress::Stale);
        let rows = vec![key(3, " B "), key(4, "C")];
        assert_eq!(
            picker.accept_page(&second, page(2, 4, rows), 0),
            PageProgress::Complete
        );
        let options = picker.alternatives(0);
        assert_eq!(
            options.iter().map(|row| row.id()).collect::<Vec<_>>(),
            [2, 4]
        );
        assert_eq!(options[0].masked(), "••••••••1234");
        assert!(!picker.select(KeyChoice::Other(3), 0));
        assert!(picker.select(KeyChoice::Other(2), 0));
    }

    #[test]
    fn invalidated_selection_never_silently_falls_back() {
        let mut picker = KeyOptions::new(owner(), None, 0);
        assert_eq!(picker.selected(0), Some(KeyChoice::Automatic));
        for (a, b) in [(1, 2), (2, 1), (2, 3)] {
            let ticket = picker.begin_refresh().unwrap();
            picker.accept_page(&ticket, page(1, 2, vec![key(a, "A"), key(b, "A")]), 0);
            if a == 1 {
                assert!(picker.select(KeyChoice::Other(1), 0));
            } else if b == 1 {
                assert_eq!(picker.selected(0), Some(KeyChoice::Other(1)));
            }
        }
        assert_eq!(picker.selected(0), None);
        assert!(picker.notice(0).unwrap().contains("重新选择"));
        let ticket = picker.begin_refresh().unwrap();
        picker.accept_page(&ticket, page(1, 1, vec![key(1, "A")]), 0);
        assert_eq!(picker.selected(0), None);
        assert!(picker.select(KeyChoice::Automatic, 0));
    }

    #[test]
    fn disabled_and_expiring_rows_are_checked_at_selection_time() {
        let mut picker = KeyOptions::new(owner(), None, 0);
        for status in [
            KeyStatus::Disabled,
            KeyStatus::Expired,
            KeyStatus::Exhausted,
        ] {
            let mut first = key(1, "A");
            first.status = status;
            let mut second = key(2, "A");
            second.expires_at = Some(2);
            let ticket = picker.begin_refresh().unwrap();
            picker.accept_page(&ticket, page(1, 2, vec![first, second]), 0);
            assert!(!picker.select(KeyChoice::Other(1), 1));
            assert!(picker.select(KeyChoice::Other(2), 1));
            assert_eq!(picker.selected(2), None);
        }
    }

    #[test]
    fn rejects_incomplete_inconsistent_and_replayed_pages() {
        let mut picker = KeyOptions::new(owner(), None, 0);
        for bad in [
            page(2, 3, vec![]),
            page(2, 4, vec![key(3, "B")]),
            page(2, 3, vec![key(1, "C")]),
        ] {
            let first = picker.begin_refresh().unwrap();
            picker.accept_page(&first, page(1, 3, vec![key(1, "A"), key(2, "B")]), 0);
            let second = picker.pending().unwrap();
            assert_eq!(
                picker.accept_page(&second, bad, 0),
                PageProgress::Incomplete
            );
            assert!(picker.alternatives(0).is_empty());
            assert!(picker.notice(0).unwrap().contains("未能刷新完整"));
            assert_eq!(picker.failed(&second), PageProgress::Stale);
        }
        let ticket = picker.begin_refresh().unwrap();
        assert_eq!(
            picker.accept_page(&ticket, page(1, 0, vec![]), 0),
            PageProgress::Complete
        );
        assert!(picker.notice(0).is_none());
    }

    #[test]
    fn invalidates_across_refresh_relogin_realm_change_and_logout() {
        let mut picker = KeyOptions::new(owner(), None, 0);
        let old = picker.begin_refresh().unwrap();
        let next = picker.begin_refresh().unwrap();
        assert_eq!(picker.failed(&old), PageProgress::Stale);
        picker.switch_account(owner(), None, 0);
        assert_eq!(picker.failed(&next), PageProgress::Stale);
        let old = picker.begin_refresh().unwrap();
        picker.switch_account(
            AccountId::new(Realm::Legacy, 7).unwrap(),
            Some(key(1, "A")),
            0,
        );
        let next = picker.begin_refresh().unwrap();
        assert!(picker.current().is_none());
        assert_eq!(
            picker.accept_page(&old, page(1, 0, vec![]), 0),
            PageProgress::Stale
        );
        assert_eq!(
            picker.accept_page(&next, page(1, 1, vec![key(1, "A")]), 0),
            PageProgress::Incomplete
        );
        picker.clear();
        assert!(picker.begin_refresh().is_none());
        assert_eq!(picker.selected(0), None);
    }

    #[test]
    fn only_bounded_display_metadata_is_accepted() {
        for (name, suffix) in [("a\n", "1234"), ("ok", "longer"), ("ok", "💡"), (" ", "")] {
            assert!(
                KeySummary::new(owner(), 1, name, "A", suffix, KeyStatus::Enabled, None).is_none()
            );
        }
    }
}
