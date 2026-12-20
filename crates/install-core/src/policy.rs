use crate::{Operation, Tool};

/// 来自本地服务的判定，不保存账号、额度或凭据。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Eligibility {
    Restoring,
    SignedOut,
    Empty,
    Unknown,
    Allowed,
}

impl Eligibility {
    /// 余额或订阅读取失败传 None。不支持订阅时传 Some(false)。
    pub fn signed_in(positive_balance: Option<bool>, usable_subscription: Option<bool>) -> Self {
        match (positive_balance, usable_subscription) {
            (Some(true), _) | (Some(false), Some(true)) => Self::Allowed,
            (Some(false), Some(false)) => Self::Empty,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Policy {
    pub install_enabled: bool,
    pub launch_enabled: bool,
    pub eligibility: Eligibility,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Block {
    WaitForSession,
    SignIn,
    Recharge,
    InstallDisabled,
    LaunchDisabled,
    Unsupported,
    ManualOnly,
    NodeRequired,
    ConflictingInstall,
}

impl Policy {
    pub fn check(self, operation: &Operation) -> Result<(), Block> {
        match operation {
            Operation::Launch { .. } if !self.launch_enabled => Err(Block::LaunchDisabled),
            Operation::Launch { .. } | Operation::Uninstall { reinstall: false } => Ok(()),
            _ if !self.install_enabled => Err(Block::InstallDisabled),
            _ => match self.eligibility {
                Eligibility::Restoring => Err(Block::WaitForSession),
                Eligibility::SignedOut => Err(Block::SignIn),
                Eligibility::Empty => Err(Block::Recharge),
                Eligibility::Unknown | Eligibility::Allowed => Ok(()),
            },
        }
    }

    pub fn allows_bucket(self) -> bool {
        self.install_enabled && self.eligibility == Eligibility::Allowed
    }
}

/// major 只接受完整版本解析出的主版本。缺失或无法识别时由宿主传 None。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Node {
    pub major: Option<u32>,
    pub npm: bool,
}

impl Node {
    pub fn ready(self) -> bool {
        self.npm && matches!(self.major, Some(20..))
    }
}

pub(crate) fn npm_cli(tool: Tool) -> bool {
    matches!(tool, Tool::Claude | Tool::Codex | Tool::Grok)
}

/// 与旧版 isExactCliVersion 一致，保留完整预发布标识和构建号用于去重。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExactVersion(String);

impl ExactVersion {
    pub fn parse(value: &str) -> Option<Self> {
        fn suffix(s: &str) -> bool {
            s.len() <= 127
                && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
        }

        let (release, build) = value
            .split_once('+')
            .map_or((value, None), |(v, b)| (v, Some(b)));
        let (numbers, pre) = release
            .split_once('-')
            .map_or((release, None), |(v, p)| (v, Some(p)));
        let mut parts = numbers.split('.');
        let valid = (0..3).all(|_| {
            parts
                .next()
                .is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        }) && parts.next().is_none();
        (valid && pre.is_none_or(suffix) && build.is_none_or(suffix))
            .then(|| Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_version_is_not_an_npm_specifier() {
        let release = "0.158.0-beta.1+build.2";
        assert_eq!(ExactVersion::parse(release).unwrap().as_str(), release);
        for bad in [
            "latest",
            "dev",
            "^1.2.3",
            ">=1.2.3",
            "1.2",
            "",
            "1..3",
            "1.2.3.4",
            "1.2.3+",
            "1.2.3\n",
            " 1.2.3",
            "1.2.3-x;test",
            "1.2.3-@tag",
            "1.2.3+x+y",
        ] {
            assert!(ExactVersion::parse(bad).is_none(), "{bad:?}");
        }
        assert!(ExactVersion::parse(&format!("1.2.3-{}", "a".repeat(127))).is_some());
        assert!(ExactVersion::parse(&format!("1.2.3+{}", "a".repeat(128))).is_none());
    }

    #[test]
    fn only_confirmed_credit_or_subscription_allows_bucket() {
        use Eligibility::*;
        for (balance, subscription, expected) in [
            (Some(true), None, Allowed),
            (Some(false), Some(true), Allowed),
            (Some(false), Some(false), Empty),
            (Some(false), None, Unknown),
            (None, Some(true), Unknown),
        ] {
            assert_eq!(Eligibility::signed_in(balance, subscription), expected);
        }
    }

    #[test]
    fn node_and_npm_must_both_be_usable() {
        for (major, npm, ready) in [
            (None, true, false),
            (Some(19), true, false),
            (Some(20), false, false),
            (Some(20), true, true),
            (Some(22), true, true),
        ] {
            assert_eq!(Node { major, npm }.ready(), ready);
        }
    }
}
