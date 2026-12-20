//! Offline decisions for the two account realms. All times are host-supplied
//! milliseconds on one timeline, persisted timestamps use Unix milliseconds.
//! Watch only enabled realms, poll at the returned deadlines, and feed each
//! result back with its original probe. The host owns transport and storage.
#![forbid(unsafe_code)]

mod health;
mod history;
mod requests;
mod routes;

pub use health::*;
pub use history::{Change, ChangeReason, Conclusions, Save};
pub use requests::*;
pub use routes::{Hold, Probe, Recheck, Routes};
pub use xingmang_account_core::Realm;

const MINUTE: u64 = 60_000;
const REALMS: [Realm; 2] = [Realm::Xingmang, Realm::Legacy];

fn slot(realm: Realm) -> usize {
    match realm {
        Realm::Xingmang => 0,
        Realm::Legacy => 1,
    }
}

/// Stable names shared by persisted settings and route decisions.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Line {
    Primary,
    Direct,
}

impl Line {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "primary" => Some(Self::Primary),
            "direct" => Some(Self::Direct),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Direct => "direct",
        }
    }

    pub const fn preferred(realm: Realm) -> Self {
        match realm {
            Realm::Xingmang => Self::Direct,
            Realm::Legacy => Self::Primary,
        }
    }

    pub const fn other(self) -> Self {
        match self {
            Self::Primary => Self::Direct,
            Self::Direct => Self::Primary,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Preference {
    #[default]
    Auto,
    Fixed(Line),
}

impl Preference {
    /// A missing setting is automatic. An unknown explicit setting is invalid.
    pub fn parse(value: Option<&str>) -> Option<Self> {
        match value {
            None | Some("auto") => Some(Self::Auto),
            Some(id) => Line::parse(id).map(Self::Fixed),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fixed(line) => line.name(),
        }
    }
}

/// A snapshot never changes underneath an in-flight request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Route {
    pub realm: Realm,
    pub preference: Preference,
    pub line: Line,
    pub settled: bool,
}

impl Route {
    pub fn restart_required(self, saved: Preference) -> bool {
        self.preference != saved
    }

    /// None means leave the existing tool configuration untouched.
    pub fn tool_line(self, xingmang_tool_line: Line) -> Option<Line> {
        match (self.preference, self.realm) {
            (Preference::Fixed(line), _) => Some(line),
            (_, Realm::Xingmang) => Some(xingmang_tool_line),
            (_, Realm::Legacy) => self.settled.then_some(self.line),
        }
    }
}
