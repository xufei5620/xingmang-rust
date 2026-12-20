//! Common colors and layout primitives shared by both native windows.
use crate::paint::*;
use gpui::*;
use gpui_component::Icon;
use gpui_kit::assets::IconName as I;

pub(crate) const SUBTLE: u32 = 0x7f91a9;
pub(crate) const ACTIVE: u32 = 0x3a332a;
pub(crate) const ROLL: u32 = 0x283447;
pub(crate) fn row() -> Div {
    div().flex().items_center()
}
pub(crate) fn stack() -> Div {
    div().flex().flex_col()
}
pub(crate) fn dot(col: u32, r: f32) -> Div {
    div()
        .size(px(r))
        .rounded(px(r / 2.))
        .flex_shrink_0()
        .bg(rgb(col))
}
pub(crate) fn split() -> Div {
    div()
        .h(px(19.))
        .w(px(1.))
        .mx(px(4.))
        .bg(rgb(BORDER))
        .flex_shrink_0()
}
pub(crate) fn rule() -> Div {
    div().h(px(1.)).w_full().bg(rgb(BORDER)).flex_shrink_0()
}
pub(crate) fn gap() -> Div {
    div().flex_1().min_w_0()
}
pub(crate) fn small(t: impl IntoElement) -> Div {
    div().text_size(px(12.)).text_color(rgb(GREY)).child(t)
}
pub(crate) fn glyph(icon: I, s: f32) -> Icon {
    Icon::new(icon).size(px(s))
}
