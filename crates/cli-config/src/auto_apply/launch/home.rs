//! Keep only the confirmed, managed part of global instructions in the
//! account-specific launch home. Unknown user documents stay in place.
use super::{LaunchProfile, Path, Realm, Result, Tool, Zeroizing};
use crate::standing::{self, Change};
pub use terminal::TerminalHome;
use xingmang_storage::profile_tx::{
    Profile,
    preferences::{Item, Preference},
    standing_io::{Document, Purpose},
    terminal,
};

const CHANGED: &str = "工具说明有变化，请检查并保存长期嘱咐后再试。";

struct Advice {
    document: Document,
    preference: Preference,
    text: Option<Zeroizing<String>>,
}

pub struct HomePlan {
    kind: Profile,
    advice: Option<Advice>,
}
impl HomePlan {
    pub fn capture(profile: &LaunchProfile, base: &Path) -> Result<Self> {
        let (kind, tool) = match profile.tool() {
            Tool::Claude => (Profile::Claude, Tool::Claude),
            Tool::Grok => (Profile::Grok, Tool::Grok),
            Tool::Codex => (Profile::Codex, Tool::Codex),
            Tool::AntigravityCli => {
                return Ok(Self {
                    kind: Profile::Antigravity,
                    advice: None,
                });
            }
            _ => return Err(CHANGED),
        };
        let document = Document::read(base, kind, Purpose::Standing)?;
        let preference = Preference::capture(base, Item::Instructions)?;
        let saved = preference.value().unwrap_or_default();
        if standing::validate(saved)? != saved
            || !matches!(standing::plan(document.bytes(), saved)?, Change::Unchanged)
        {
            return Err(CHANGED);
        }
        let language = standing::managed_language_present(tool, document.bytes())
            .then_some(standing::LANGUAGE);
        let text = match standing::plan(language.map(str::as_bytes), saved)? {
            Change::Write(value) => Some(value),
            Change::Unchanged => language.map(str::to_owned),
            _ => return Err(CHANGED),
        }
        .map(Zeroizing::new);
        Ok(Self {
            kind,
            advice: Some(Advice {
                document,
                preference,
                text,
            }),
        })
    }

    pub fn has_instructions(&self) -> bool {
        self.advice.as_ref().is_some_and(|a| a.text.is_some())
    }
    pub fn check(&self) -> Result<()> {
        if let Some(a) = &self.advice {
            a.preference.check()?;
            a.document.check()?;
        }
        Ok(())
    }
    pub fn prepare(
        &self,
        profile: &LaunchProfile,
        base: &Path,
        current: impl Fn() -> bool,
    ) -> Result<TerminalHome> {
        let realm = match profile.realm() {
            Realm::Xingmang => "xm",
            Realm::Legacy => "legacy",
        };
        let advice = self
            .advice
            .as_ref()
            .and_then(|a| a.text.as_ref().map(|t| (a.document.name(), t.as_str())));
        terminal::prepare(
            base,
            self.kind,
            realm,
            profile.scope.account.user_id(),
            profile.pin(),
            advice,
            || current() && self.check().is_ok(),
        )
    }
}
