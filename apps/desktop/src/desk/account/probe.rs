//! Hidden-window checks use the same controls and transitions as the application.
//! "ui-tests" makes the HTTPS client unavailable to the controller.
use super::*;
use crate::{
    desk::checks::{Report, click, key},
    probe::draw,
};

pub(in crate::desk) fn exercise(
    desk: &Entity<Desk>,
    report: &mut Report<'_>,
    w: &mut Window,
    c: &mut App,
) -> gpui::Result<()> {
    let go = |cmd, w: &mut Window, c: &mut App| {
        desk.update(c, |s, c| s.account_do(cmd, w, c));
        draw(w, c);
    };
    click(34., 335., w, c);
    report.test(
        desk.read(c).nav.page() == Page::Account,
        "pointer reaches account page",
    )?;
    let narrow = w.viewport_size().width < px(1010.);
    report.capture("login", w, c)?;
    let a = &desk.read(c).account;
    report.test(
        !a.online && !a.editable() && a.page == Screen::Login && a.session.is_none(),
        "offline account opens without real inputs",
    )?;
    let legacy = a.realm == Realm::Legacy;
    go(Do::Verify, w, c);
    report.test(
        desk.read(c).account.notice.is_none(),
        "hidden factor action ignored",
    )?;
    let (x, y) = if narrow { (510., 293.) } else { (840., 328.) };
    click(x, y, w, c);
    report.test(
        desk.read(c).account.ask && !desk.read(c).account.agreed,
        "login asks before continuing",
    )?;
    report.capture("consent", w, c)?;
    go(Do::Legal(Legal::Terms), w, c);
    let a = &desk.read(c).account;
    report.test(
        a.page == Screen::Legal(Legal::Terms) && !a.document.is_empty(),
        "open legal document without leaving consent",
    )?;
    report.capture("terms", w, c)?;
    go(Do::Confirm, w, c);
    report.test(
        desk.read(c).account.page == Screen::Legal(Legal::Terms),
        "no acceptance through the legal page",
    )?;
    key("escape", w, c);
    report.test(
        desk.read(c).account.page == Screen::Login && desk.read(c).account.ask,
        "escape returns to consent",
    )?;
    go(Do::Decline, w, c);
    let a = &desk.read(c).account;
    report.test(
        !a.ask && !a.agreed && a.session.is_none(),
        "decline does not start login",
    )?;
    go(Do::Agree, w, c);
    go(Do::Login, w, c);
    if !legacy {
        let a = &desk.read(c).account;
        report.test(
            a.page == Screen::Factor && a.profile().is_none() && a.step.is_some(),
            "factor challenge has no profile",
        )?;
        report.capture("factor", w, c)?;
        go(Do::Backup, w, c);
        report.test(desk.read(c).account.backup, "switch to recovery code")?;
        go(Do::Verify, w, c);
    }
    let a = &desk.read(c).account;
    report.test(
        a.page == Screen::Profile
            && a.profile().is_some_and(|p| p.account.realm() == a.realm)
            && a.step.is_none(),
        "profile checked against correct account realm",
    )?;
    report.capture("profile", w, c)?;
    billing::probe::exercise(desk, report, w, c)?;
    go(Do::Refresh, w, c);
    report.test(
        desk.read(c).account.profile().is_some(),
        "reload sample profile",
    )?;
    go(Do::Logout, w, c);
    let a = &desk.read(c).account;
    report.test(
        a.profile().is_none() && !a.agreed && a.page == Screen::Login,
        "logout clears session and agreement",
    )?;
    go(Do::OpenRegister, w, c);
    if legacy {
        report.test(
            desk.read(c).account.page == Screen::Login,
            "historical client does not offer registration",
        )?;
        return Ok(());
    }
    let a = &desk.read(c).account;
    report.test(
        a.page == Screen::Register && a.policy.is_some_and(|p| p.email_verification),
        "signup loads address verification requirement",
    )?;
    report.capture("registration", w, c)?;
    // Mount native fields only in this isolated synthetic test.
    desk.update(c, |s, c| {
        s.account.probe_inputs = true;
        c.notify()
    });
    draw(w, c);
    Ok(())
}

// Each edit is an independent window event, as on a keyboard. GPUI flushes
// subscriptions after the window update that emitted the input event ends.
pub(in crate::desk) fn registration(
    main: AnyWindowHandle,
    desk: &Entity<Desk>,
    report: &mut Report<'_>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    if cx.update(|c| desk.read(c).account.realm == Realm::Legacy) {
        return Ok(());
    }
    let (email, user, password, code) = cx.update(|c| {
        let field = &desk.read(c).account.fields;
        (
            field.email.clone(),
            field.username.clone(),
            field.password.clone(),
            field.code.clone(),
        )
    });
    let fill = |field: &Entity<InputState>, text: &'static str, cx: &mut AsyncApp| {
        main.update(cx, |_, w, c| {
            field.update(c, |f, c| f.replace_all(text, w, c));
            draw(w, c);
        })
    };
    fill(&email, "first@example.test", cx)?;
    fill(&email, "edit@example.test", cx)?;
    report.test(
        cx.update(|c| user.read(c).value().as_ref() == "edit"),
        "username follows email until manual edit",
    )?;
    fill(&user, "changed", cx)?;
    fill(&user, "", cx)?;
    fill(&email, "again@example.test", cx)?;
    report.test(
        cx.update(|c| user.read(c).value().as_ref() == "again"),
        "clearing manual username restores tracking",
    )?;
    fill(&user, "preview", cx)?;
    fill(&email, "next@example.test", cx)?;
    report.test(
        cx.update(|c| user.read(c).value().as_ref() == "preview"),
        "manual username survives email change",
    )?;
    fill(&password, "sample-only", cx)?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        let go = |cmd, w: &mut Window, c: &mut App| {
            desk.update(c, |s, c| s.account_do(cmd, w, c));
            draw(w, c);
        };
        go(Do::Legal(Legal::Privacy), w, c);
        go(Do::Return, w, c);
        let a = &desk.read(c).account;
        report.test(
            a.page == Screen::Register
                && a.fields.email == email
                && !a.fields.password.read(c).value().is_empty(),
            "return from privacy keeps registration draft",
        )?;
        go(Do::Register, w, c);
        report.test(
            desk.read(c).account.notice.is_some() && !desk.read(c).account.ask,
            "no submission before code",
        )?;
        go(Do::SendCode, w, c);
        let wait = desk.read(c).account.countdown();
        report.test(
            wait > 0 && wait <= 60,
            "only confirmed send starts cooldown",
        )?;
        go(Do::SendCode, w, c);
        let a = &desk.read(c).account;
        report.test(
            a.countdown() <= wait && a.notice.is_some_and(|s| s.contains("倒计时")),
            "second send blocked during countdown",
        )?;
        Ok(())
    })??;
    fill(&code, "123456", cx)?;
    main.update(cx, |_, w, c| -> gpui::Result<()> {
        let go = |cmd, w: &mut Window, c: &mut App| {
            desk.update(c, |s, c| s.account_do(cmd, w, c));
            draw(w, c);
        };
        go(Do::Register, w, c);
        report.test(desk.read(c).account.ask, "signup requires consent")?;
        go(Do::Confirm, w, c);
        let a = &desk.read(c).account;
        report.test(
            a.page == Screen::Profile && a.profile().is_some() && a.fields.password != password,
            "signup follows verified login and releases previous fields",
        )?;
        go(Do::Logout, w, c);
        let a = &desk.read(c).account;
        report.test(
            a.fields
                .inputs()
                .iter()
                .all(|f| f.read(c).value().is_empty()),
            "no residual text after logout",
        )?;
        go(Do::OpenRegister, w, c);
        report.test(
            desk.read(c).account.countdown() > 0,
            "returning to signup keeps cooldown",
        )?;
        key("escape", w, c);
        report.test(
            desk.read(c).account.page == Screen::Login,
            "escape dismisses sign-up",
        )?;
        desk.update(c, |s, c| {
            s.account.probe_inputs = false;
            c.notify()
        });
        Ok(())
    })?
}
