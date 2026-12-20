//! Static viewer for the usage snapshot. A tier is highlighted only by
//! the service's unambiguous match. Conditions are never evaluated.
use super::{Fields, amount, bounded, label};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UsageBillingMode {
    Token,
    PerRequest,
    Image,
    Tiered,
    #[default]
    Unknown,
}

impl UsageBillingMode {
    pub(super) fn parse(mode: Option<&str>) -> Self {
        match mode {
            Some("tiered_expr") => Self::Tiered,
            Some("token" | "per_token") => Self::Token,
            Some("per_request") => Self::PerRequest,
            Some("image") => Self::Image,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsagePricing {
    pub mode: UsageBillingMode,
    pub per_call_usd: Option<f64>,
    pub unit_prices: Option<UsageUnitPrices>,
    pub matched_tier: Option<String>,
    pub tiers: Vec<UsageTier>,
}

/// USD per million tokens, before any group/user multiplier.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UsageUnitPrices {
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_creation: Option<f64>,
    pub cache_creation_5m: Option<f64>,
    pub cache_creation_1h: Option<f64>,
    pub image_input: Option<f64>,
    pub image_output: Option<f64>,
    pub audio_input: Option<f64>,
    pub audio_output: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageTier {
    pub label: String,
    pub conditions: Vec<UsageCondition>,
    pub prices: UsageUnitPrices,
    pub matched: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageCondition {
    pub variable: &'static str,
    pub operator: &'static str,
    pub value: f64,
}

fn normalized(input: &str) -> String {
    input
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

fn product(base: f64, ratio: Option<f64>) -> Option<f64> {
    let ratio = ratio?;
    let result = bounded(base * ratio)?;
    (result != 0.0 || base == 0.0 || ratio == 0.0).then_some(result)
}

pub(super) fn pricing(other: &Fields<'_>) -> UsagePricing {
    let mut result = UsagePricing {
        mode: UsageBillingMode::parse(other.get::<String>("billing_mode").as_deref()),
        ..UsagePricing::default()
    };
    if result.mode == UsageBillingMode::Tiered {
        result.matched_tier = other.label("matched_tier", 128);
        result.tiers = other
            .get::<String>("expr_b64")
            .and_then(|encoded| tiers(&encoded))
            .unwrap_or_default();
        if let Some(name) = result.matched_tier.as_deref() {
            let key = normalized(name);
            let mut matches = result
                .tiers
                .iter_mut()
                .filter(|t| normalized(&t.label) == key);
            if let Some(tier) = matches.next()
                && matches.next().is_none()
            {
                tier.matched = true;
                result.unit_prices = Some(tier.prices);
            }
        }
        return result;
    }

    // The server uses zero or a negative sentinel for token billing.
    result.per_call_usd = other.amount("model_price").filter(|p| *p > 0.0);
    if result.per_call_usd.is_some() {
        result.mode = UsageBillingMode::PerRequest;
        return result;
    }
    if result.mode == UsageBillingMode::PerRequest
        || other.get::<f64>("model_price").is_some_and(|p| p > 0.0)
    {
        return result;
    }
    let Some(input) = product(2.0, other.amount("model_ratio")) else {
        return result;
    };
    if result.mode == UsageBillingMode::Unknown {
        result.mode = UsageBillingMode::Token;
    }
    let rate = |name| product(input, other.amount(name));
    let audio_input = rate("audio_ratio");
    result.unit_prices = Some(UsageUnitPrices {
        input: Some(input),
        output: rate("completion_ratio"),
        cache_read: rate("cache_ratio"),
        cache_creation: rate("cache_creation_ratio"),
        cache_creation_5m: rate("cache_creation_ratio_5m"),
        cache_creation_1h: rate("cache_creation_ratio_1h"),
        image_input: rate("image_ratio"),
        image_output: None,
        audio_input,
        audio_output: audio_input
            .and_then(|base| product(base, other.amount("audio_completion_ratio"))),
    });
    result
}

const MAX_EXPR: usize = 32_768;
const MAX_TIERS: usize = 32;
const MAX_CONDITIONS: usize = 8;

fn tiers(encoded: &str) -> Option<Vec<UsageTier>> {
    if encoded.len() > MAX_EXPR.div_ceil(3) * 4 {
        return None;
    }
    let bytes = STANDARD.decode(encoded).ok()?;
    if bytes.len() > MAX_EXPR {
        return None;
    }
    let expression = std::str::from_utf8(&bytes).ok()?.trim();
    let body = expression
        .strip_prefix("v1:")
        .or_else(|| expression.strip_prefix("v2:"))
        .unwrap_or(expression);
    let mut parser = Parser {
        rest: body,
        tiers: Vec::new(),
    };
    parser.chain(0)?;
    parser.rest.trim().is_empty().then_some(parser.tiers)
}

// Only the editor's linear allowlist is accepted. Total work is bounded by
// the decoded byte limit, 32 nested branches, 8 conditions and 9 unique terms.
struct Parser<'a> {
    rest: &'a str,
    tiers: Vec<UsageTier>,
}

impl<'a> Parser<'a> {
    fn take(&mut self, symbol: &str) -> Option<()> {
        self.rest = self.rest.trim_start().strip_prefix(symbol)?;
        Some(())
    }

    fn word(&mut self) -> &'a str {
        self.rest = self.rest.trim_start();
        let len = self
            .rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let (word, rest) = self.rest.split_at(len);
        self.rest = rest;
        word
    }

    fn number(&mut self) -> Option<f64> {
        let input = self.rest.trim_start();
        let mut len = input
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b'.')
            .count();
        if input[len..].starts_with(['e', 'E']) {
            len += 1;
            if input[len..].starts_with(['+', '-']) {
                len += 1;
            }
            len += input[len..].bytes().take_while(u8::is_ascii_digit).count();
        }
        let (literal, rest) = input.split_at(len);
        self.rest = rest;
        if literal.starts_with('.') && literal.as_bytes().get(1)?.is_ascii_digit() {
            amount(&format!("0{literal}"))
        } else {
            amount(literal)
        }
    }

    fn chain(&mut self, depth: usize) -> Option<()> {
        if depth > MAX_TIERS {
            return None;
        }
        if self.take("(").is_some() {
            self.chain(depth + 1)?;
            return self.take(")");
        }
        if self.rest.trim_start().starts_with("tier") {
            return self.tier(Vec::new());
        }
        let initial = self.rest;
        let mut conditions = Vec::new();
        loop {
            let variable = self.word();
            let Some(operator) = ["<=", ">=", "<", ">"]
                .into_iter()
                .find(|op| self.take(op).is_some())
            else {
                if !conditions.is_empty() {
                    return None;
                }
                self.rest = initial;
                // A zero-only unlabelled fallback is emitted for a conditional
                // with no default. It is not a customer-visible pricing tier.
                self.linear(true)?;
                return Some(());
            };
            if conditions.len() >= MAX_CONDITIONS {
                return None;
            }
            let variable = match variable {
                "p" => "input",
                "c" => "output",
                "len" => "length",
                _ => return None,
            };
            conditions.push(UsageCondition {
                variable,
                operator,
                value: self.number()?,
            });
            if self.take("&&").is_none() {
                break;
            }
        }
        self.take("?")?;
        self.tier(conditions)?;
        self.take(":")?;
        self.chain(depth + 1)
    }

    fn tier(&mut self, conditions: Vec<UsageCondition>) -> Option<()> {
        if self.tiers.len() >= MAX_TIERS {
            return None;
        }
        self.take("tier")?;
        self.take("(")?;
        let mut strings = serde_json::Deserializer::from_str(self.rest).into_iter::<String>();
        let name = strings.next()?.ok()?;
        self.rest = &self.rest[strings.byte_offset()..];
        if name.chars().count() > 128 || name.chars().any(char::is_control) {
            return None;
        }
        let name = if name.trim().is_empty() {
            String::new()
        } else {
            label(&name, 128)?
        };
        self.take(",")?;
        let prices = self.linear(false)?;
        self.take(")")?;
        self.tiers.push(UsageTier {
            label: name,
            conditions,
            prices,
            matched: false,
        });
        Some(())
    }

    fn linear(&mut self, unlabelled: bool) -> Option<UsageUnitPrices> {
        let mut result = UsageUnitPrices::default();
        loop {
            let slot = match self.word() {
                "p" => &mut result.input,
                "c" => &mut result.output,
                "cr" => &mut result.cache_read,
                "cc" => &mut result.cache_creation,
                "cc1h" => &mut result.cache_creation_1h,
                "img" => &mut result.image_input,
                "img_o" => &mut result.image_output,
                "ai" => &mut result.audio_input,
                "ao" => &mut result.audio_output,
                _ => return None,
            };
            self.take("*")?;
            let value = self.number()?;
            if slot.replace(value).is_some() || (unlabelled && value != 0.0) {
                return None;
            }
            if self.take("+").is_none() {
                return Some(result);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn parse(value: Value) -> UsagePricing {
        let raw = serde_json::to_string(&value).unwrap();
        pricing(&serde_json::from_str(&raw).unwrap())
    }

    #[test]
    fn distinguishes_zero_token_rates_from_per_call_prices_and_absent_rates() {
        let result = parse(json!({"model_price": -1, "model_ratio": 1.5,
            "completion_ratio": 5, "cache_creation_ratio_1h": 2, "audio_ratio": 3,
            "audio_completion_ratio": 4, "group_ratio": 0.5, "user_group_ratio": 0.25}));
        let prices = result.unit_prices.unwrap();
        assert_eq!(prices.input, Some(3.0));
        assert_eq!(prices.output, Some(15.0));
        assert_eq!(prices.cache_creation_1h, Some(6.0));
        assert_eq!(prices.audio_output, Some(36.0));
        assert_eq!(prices.cache_read, None);
        let zero = parse(json!({"model_price": 0, "model_ratio": 0}));
        assert_eq!(zero.mode, UsageBillingMode::Token);
        assert_eq!(zero.unit_prices.unwrap().input, Some(0.0));
        assert_eq!(
            parse(json!({"model_price": 0})).mode,
            UsageBillingMode::Unknown
        );
        let per_call = parse(json!({"model_price": 0.05, "model_ratio": 2}));
        assert_eq!(per_call.per_call_usd, Some(0.05));
        assert_eq!(per_call.unit_prices, None);
    }

    #[test]
    fn only_highlights_a_unique_server_match_and_never_guesses_prices() {
        let expression = r#"v2:(p <= 2e5 && c >= 1.5e+3 ? tier("标准", p * 3 + c * 15 + img * 3 + img_o * 30 + ai * 10 + ao * 40) : tier("Long", p * 6 + c * 22.5 + cr * .5))"#;
        let result = parse(
            json!({"billing_mode": "tiered_expr", "matched_tier": "lo NG",
            "expr_b64": STANDARD.encode(expression), "model_ratio": 999}),
        );
        assert_eq!(result.tiers.len(), 2);
        assert_eq!(result.tiers[0].label, "标准");
        assert_eq!(result.tiers[0].conditions[1].value, 1500.0);
        assert_eq!(result.tiers[0].prices.image_output, Some(30.0));
        assert!(result.tiers[1].matched);
        assert_eq!(result.unit_prices.unwrap().cache_read, Some(0.5));
        assert!(!format!("{result:?}").contains("tier("));
        for formula in [
            r#"p < 10 ? tier("base", p * 1) : tier(" Base ", p * 2)"#,
            r#"len > 100 ? tier("other", p * 2) : p * 0 + c * 0"#,
            r#"tier("base", p * 2) + unsupported()"#,
        ] {
            let result = parse(
                json!({"billing_mode": "tiered_expr", "matched_tier": "base",
                "expr_b64": STANDARD.encode(formula), "model_ratio": 999}),
            );
            assert!(result.unit_prices.is_none());
            assert!(!result.tiers.iter().any(|t| t.matched));
        }
    }

    #[test]
    fn rejects_invalid_dynamic_grammar_or_oversized_tiers_as_a_whole() {
        for source in [
            r#"tier("base", p * 2) * 100"#,
            r#"v3:tier("base", p * 2)"#,
            r#"tier("base", p * 1 + p * 9)"#,
            r#"tier("base", p * -2)"#,
            r#"tier("base", p * 1e999)"#,
            r#"tier("base", p * 1e-999)"#,
            r#"tier("base", p * 1e)"#,
            r#"tier("base", p * 1 + unknown * 9)"#,
            r#"tier("sk-PRIVATE", p * 1)"#,
            r#"tier("https://PRIVATE.test", p * 1)"#,
            r#"len < 10 ? tier("short", p * 1) : p * 999"#,
        ] {
            assert!(tiers(&STANDARD.encode(source)).is_none());
        }
        for text in [
            "(".repeat(40) + r#"tier("a", p * 1)"# + &")".repeat(40),
            r#"p < 1 ? tier("x", p * 1) : "#.repeat(33) + r#"tier("other", p * 2)"#,
            "p < 1 && ".repeat(8) + r#"p < 1 ? tier("x", p * 1) : p * 0"#,
            " ".repeat(MAX_EXPR + 1),
        ] {
            assert!(tiers(&STANDARD.encode(text)).is_none());
        }
        assert!(tiers("%%%").is_none());
        assert!(tiers(&STANDARD.encode([0xff, 0xfe])).is_none());
    }
}
