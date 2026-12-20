use super::*;
impl Desk {
    pub(super) fn guide(&self, width: f32, cx: &Context<Self>) -> Div {
        let command = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl"
        };
        let back = if cfg!(target_os = "macos") {
            "⌘ + ["
        } else {
            "Alt + ←"
        };
        let steps = [
            (
                I::Layers,
                "编辑第一张画布",
                "进入画布后，按 T 插入文本、I 插入图像。拖动卡片右边的圆点可以连接下一步。再次连接可断开。",
                "进入画布",
                Target::Canvas,
            ),
            (
                I::ImagePlus,
                "裁剪一张图",
                "在画布中选中图片节点，载入示例原图，打开裁剪与宫格切片。拖动金色角点调整大小，完成后可撤销。",
                "进入画布",
                Target::Canvas,
            ),
            (
                I::FolderOpen,
                "保存与恢复",
                "先保存到新的 .xmcanvas 文件，再编辑并保存一次。项目文件夹里能找到上次的备份。打开备份后请另存。",
                "查看文件夹",
                Target::Projects,
            ),
            (
                I::Activity,
                "准备常用工具",
                "在检查页点选要使用的工具，查看去重后的准备顺序。点击检测本机，只会核对常见入口。当前预览不安装软件。",
                "查看检查页",
                Target::Page(Page::Inspect),
            ),
            (
                I::MessagesSquare,
                "查找对话",
                "在记录页打开内置示例，输入关键词。勾选正文搜索后，匹配范围会扩展到已载入的消息。",
                "查看记录",
                Target::Page(Page::History),
            ),
        ];
        stack()
            .gap(px(16.))
            .child(heading("上手指南"))
            .child(
                row()
                    .gap(px(12.))
                    .child(badge(format!("{command} + K"), GOLD))
                    .child(small("搜索工作台"))
                    .child(badge(back, BLUE))
                    .child(small("返回上一页"))
                    .child(badge("/", MINT))
                    .child(small("画布内查看快捷键")),
            )
            .children(steps.into_iter().enumerate().map(
                |(i, (icon, title, desc, label, target))| {
                    row()
                        .p(px(18.))
                        .gap(px(17.))
                        .rounded(px(12.))
                        .bg(rgb(RAIL))
                        .when(width > 750., |d| {
                            d.child(glyph(icon, 22.).text_color(rgb(GOLD)))
                        })
                        .child(
                            stack()
                                .min_w_0()
                                .flex_1()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("{}   {title}", i + 1)),
                                )
                                .child(small(desc).line_height(px(20.))),
                        )
                        .child(control(
                            go(("lesson", i), target, cx),
                            I::ArrowUpRight,
                            label,
                            false,
                        ))
                },
            ))
    }
}
