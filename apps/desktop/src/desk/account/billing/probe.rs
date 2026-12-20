use super::*;
use crate::{
    desk::checks::{Report, click, key},
    probe::draw,
};

pub(in crate::desk::account) fn exercise(
    desk: &Entity<Desk>,
    report: &mut Report<'_>,
    w: &mut Window,
    c: &mut App,
) -> gpui::Result<()> {
    let go = |a, w: &mut Window, c: &mut App| {
        desk.update(c, |s, c| s.account_do(Do::Billing(a), w, c));
        draw(w, c);
    };
    let primary = desk.read(c).account.realm == Realm::Xingmang;
    let narrow = w.viewport_size().width < px(1010.);
    let at = |wide: (f32, f32), compact: (f32, f32), w: &mut Window, c: &mut App| {
        let (x, y) = if narrow { compact } else { wide };
        click(x, y, w, c);
    };
    at((901., 172.), (435., 159.), w, c);
    report.capture("overview", w, c)?;
    let a = &desk.read(c).account;
    let state = &a.billing;
    report.test(
        a.page == Screen::Billing
            && state
                .overview
                .as_ref()
                .is_some_and(|o| o.owner == a.profile().unwrap().account),
        "load an account-bound overview",
    )?;
    if primary {
        report.test(
            state.overview.as_ref().unwrap().plan.is_some(),
            "active plan presented",
        )?;
        for (range, points) in [
            (UsageRange::Hours24, None),
            (UsageRange::Days30, Some(5)),
            (UsageRange::Days7, Some(7)),
        ] {
            go(Action::Range(range), w, c);
            let b = &desk.read(c).account.billing;
            report.test(b.overview.as_ref().is_some_and(|o|matches!(&o.spend,Spend::Trend(r) if
                r.range==range && points.is_none_or(|v|v==r.bars.len()) && r.totals.requests>0 && r.cost.is_some()
                && r.daily_average.is_none()==(range==UsageRange::Hours24))),"change the overview period")?;
        }
    } else {
        go(Action::Range(UsageRange::Days30), w, c);
        report.test(
            desk.read(c)
                .account
                .billing
                .overview
                .as_ref()
                .is_some_and(|o| matches!(&o.spend, Spend::AllTime { .. })),
            "legacy stays in all-time view",
        )?;
    }
    at((458., 149.), (333., 137.), w, c);
    report.capture("calls", w, c)?;
    let b = &desk.read(c).account.billing;
    report.test(
        b.tab == Tab::List
            && b.entries
                .as_ref()
                .is_some_and(|d| d.page.records.len() == 20 && d.page.total > 20),
        "paged calls for the selected account",
    )?;
    go(Action::Size(10), w, c);
    go(Action::Page(2), w, c);
    let b = &desk.read(c).account.billing;
    report.test(b.size == 10 && b.page() == 2, "page size and next page")?;
    go(Action::Size(50), w, c);
    report.test(
        desk.read(c).account.billing.page() == 1,
        "size change resets to first page",
    )?;
    go(Action::Size(100), w, c);
    report.test(
        desk.read(c)
            .account
            .billing
            .entries
            .as_ref()
            .is_some_and(|d| d.page.records.len() > 50),
        "read the full active week",
    )?;
    go(Action::Size(20), w, c);
    at((477., 435.), (281., 420.), w, c);
    report.capture("receipt", w, c)?;
    let b = &desk.read(c).account.billing;
    report.test(
        b.detail == Some(0)
            && b.entries.as_ref().unwrap().page.records[0]
                .request_id
                .is_some(),
        "receipt offers a usable request ID",
    )?;
    key("escape", w, c);
    report.test(
        desk.read(c).account.billing.detail.is_none(),
        "escape returns from receipt",
    )?;
    go(Action::Filters, w, c);
    report.capture("filters", w, c)?;
    let change = |s: &'static str, index: usize, w: &mut Window, c: &mut App| {
        let input = desk
            .read(c)
            .account
            .billing
            .form
            .as_ref()
            .unwrap()
            .field(index);
        input.update(c, |i, c| i.set_value(s, w, c));
        draw(w, c);
    };
    change("2026-02-30", 2, w, c);
    go(Action::Apply, w, c);
    let a = &desk.read(c).account;
    report.test(
        a.notice == Some(Failure::InvalidUsageFilter.message()) && a.billing.form.is_some(),
        "invalid date keeps the filters editable",
    )?;
    change("", 2, w, c);
    change("不存在的模型", 0, w, c);
    go(Action::Apply, w, c);
    report.test(
        desk.read(c)
            .account
            .billing
            .entries
            .as_ref()
            .is_some_and(|d| d.page.total == 0 && !d.filters.is_empty()),
        "distinguish a filtered empty page",
    )?;
    go(Action::Reset, w, c);
    go(Action::Filters, w, c);
    change("星图", 0, w, c);
    go(Action::Apply, w, c);
    report.test(
        desk.read(c)
            .account
            .billing
            .entries
            .as_ref()
            .is_some_and(|d| {
                d.page.total > 0
                    && d.page
                        .records
                        .iter()
                        .all(|r| r.model.as_ref().unwrap().contains("星图"))
            }),
        "model text finds matching calls",
    )?;
    go(Action::Reset, w, c);
    if primary {
        go(Action::Filters, w, c);
        change("2020-02-29", 2, w, c);
        change("2020-02-29", 3, w, c);
        go(Action::Apply, w, c);
        report.test(
            desk.read(c).account.billing.custom_dates(),
            "accept a custom leap day",
        )?;
        go(Action::Range(UsageRange::Days7), w, c);
        let b = &desk.read(c).account.billing;
        report.test(
            !b.custom_dates() && b.entries.as_ref().is_some_and(|r| r.page.total > 0),
            "reselect the same preset after custom dates",
        )?;
        go(Action::Range(UsageRange::Days30), w, c);
        report.test(
            desk.read(c).account.billing.overview.is_none(),
            "a different list range cannot reuse a stale chart",
        )?;
    }
    go(Action::Chart, w, c);
    go(Action::Refresh, w, c);
    key("escape", w, c);
    let a = &desk.read(c).account;
    report.test(
        a.page == Screen::Profile && a.profile().is_some(),
        "leave overview without losing session",
    )?;
    Ok(())
}
