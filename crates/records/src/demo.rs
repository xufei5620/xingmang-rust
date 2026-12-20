use crate::{Record, dedup_sort, parse};

pub(super) const SOURCES: [&str; 3] = [CODEX, CLAUDE, GROK];

/// Synthetic examples for exploring the viewer before selecting any backups.
pub fn demo() -> Vec<Record> {
    let mut records: Vec<_> = SOURCES
        .into_iter()
        .map(|source| parse(source.as_bytes()).expect("内置对话示例应当可以读取"))
        .collect();
    dedup_sort(&mut records);
    records
}

const CODEX: &str = r#"
{"type":"session_meta","timestamp":"2026-04-16T08:30:00Z","payload":{"cwd":"海边手记"}}
{"type":"turn_context","payload":{"model":"codex-demo"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"给海边的明信片写一句话"}]}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"寄给你一阵带着海盐味的风。"}]}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"再添一点傍晚的颜色。"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":"橘红的晚霞铺在海面上，灯塔刚刚亮起。"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"能写得更像朋友间的问候吗？"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":"今天的晚霞很美，真想和你一起看。"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"把海风也留下吧。"}}
{"type":"response_item","timestamp":"2026-04-16T08:35:00Z","payload":{"type":"message","role":"assistant","content":"海风把晚霞吹到了岸边，你那里的天空也这么好看吗？"}}
"#;

const CLAUDE: &str = r#"
{"type":"user","cwd":"阳台花园","timestamp":"2026-04-15T12:10:00Z","message":{"role":"user","content":"帮我排一页薄荷观察日记"}}
{"type":"assistant","timestamp":"2026-04-15T12:11:00Z","message":{"role":"assistant","model":"claude-demo","content":[{"type":"text","text":"左侧画一片新叶，右侧记下日期、天气和今天闻到的香气。"}]}}
"#;

const GROK: &str = r#"
{"type":"user","cwd":"小小书屋","timestamp":"2026-04-12T05:20:00Z","content":[{"type":"input_text","text":"为周末读书会取个名字"}]}
{"type":"assistant","timestamp":"2026-04-12T05:21:00Z","model_id":"grok-demo","content":"叫「翻到春天」吧。每个人带一段最近喜欢的文字来读。"}
"#;
