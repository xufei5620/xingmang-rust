use super::*;

impl Studio {
    pub(in crate::studio) fn list_drafts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.recovery.loading {
            return;
        }
        let Some(store) = self.recovery.store.clone() else {
            return;
        };
        self.recovery.loading = true;
        cx.spawn_in(w, async move |this, cx| {
            let items = cx
                .background_executor()
                .spawn(async move { store.list() })
                .await;
            let _ = this.update_in(cx, |s, _, c| {
                let r = &mut s.recovery;
                r.loaded = true;
                r.loading = false;
                match items {
                    Ok(mut list) => {
                        list.retain(|d| r.active.as_ref().is_none_or(|a| a.id() != d.id()));
                        r.listing = list;
                        r.list_fault = None;
                    }
                    Err(e) => r.list_fault = Some(e.to_string()),
                }
                c.notify()
            });
        })
        .detach()
    }

    fn selected_draft(&self, index: usize) -> Option<(Drafts, Draft)> {
        let r = &self.recovery;
        if r.loading || r.list_fault.is_some() {
            return None;
        }
        let entry = r.listing.get(index)?;
        if r.active.as_ref().is_some_and(|a| a.id() == entry.id()) {
            return None;
        }
        Some((r.store.clone()?, entry.clone()))
    }
    pub(in crate::studio) fn check_draft(&self, index: usize) -> bool {
        self.selected_draft(index).is_some()
    }
    pub(in crate::studio) fn remove_draft(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((store, draft)) = self.selected_draft(index) else {
            self.files.dialog = Dialog::Recovery(None);
            self.list_drafts(w, cx);
            return;
        };
        self.files.dialog = Dialog::Busy("正在删除选中的恢复草稿…");
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { store.discard(&draft) })
                .await;
            let _ = this.update_in(cx, |s, w, c| {
                match result {
                    Ok(()) => {
                        s.files.dialog = Dialog::Recovery(None);
                        s.recovery.listing.remove(index);
                        s.list_drafts(w, c);
                    }
                    Err(e) => {
                        s.files.dialog = Dialog::Report {
                            title: "未删除恢复草稿",
                            lines: vec![e.to_string(), "请重新打开草稿列表并核对条目。".into()],
                            save_copy: false,
                        };
                        s.recovery.loaded = false;
                    }
                }
                c.notify()
            });
        })
        .detach()
    }
    pub(in crate::studio) fn load_draft(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((store, draft)) = self.selected_draft(index) else {
            self.files.dialog = Dialog::Recovery(None);
            self.list_drafts(w, cx);
            return;
        };
        self.files.dialog = Dialog::Busy("正在检查恢复草稿…");
        cx.spawn_in(w, async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let bytes = store.read(&draft).map_err(|e| e.to_string())?;
                    Loaded::recovered(&bytes)
                })
                .await;
            let _ = this.update_in(cx, |s, w, c| s.accept_loaded(loaded, w, c));
        })
        .detach();
    }
}
