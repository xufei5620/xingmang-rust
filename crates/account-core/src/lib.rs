//! Offline account entry, form validation and sign-in transitions.
//! The host owns credentials, network requests and persistence.
#![forbid(unsafe_code)]

mod codes;
mod failure;
mod input;
mod login;
mod mail;
mod registration;

pub use codes::*;
pub use failure::*;
pub use input::*;
pub use login::*;
pub use mail::*;
pub use registration::*;

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

/// Account identifiers are local to one of these two realms.
#[derive(Debug, Clone, Copy, Hash, Eq, PartialEq)]
pub enum Realm {
    Xingmang,
    Legacy,
}

impl Realm {
    /// Interpret old settings only. A missing or retired site is not
    /// permission to send a login request to a different realm.
    pub fn from_legacy_site(site: Option<&str>) -> Self {
        match site {
            Some("solov-api") => Self::Legacy,
            _ => Self::Xingmang,
        }
    }

    pub fn supports_registration(self) -> bool {
        self == Self::Xingmang
    }

    pub fn supports_video(self) -> bool {
        self == Self::Xingmang
    }

    pub fn entry(self, requested: Entry) -> Entry {
        match (self, requested) {
            (Self::Legacy, Entry::Register) => Entry::Login,
            (Self::Legacy, Entry::Recover) => Entry::Website,
            _ => requested,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Entry {
    Login,
    Register,
    Recover,
    Website,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Package {
    Bound(Realm),
    /// Explicit opt-in for the old unscoped service. No package defaults to this.
    Compatibility,
}

impl Package {
    pub fn home(self) -> Realm {
        match self {
            Self::Bound(realm) => realm,
            Self::Compatibility => Realm::Xingmang,
        }
    }

    pub fn accepts(self, realm: Realm) -> bool {
        self == Self::Compatibility || self == Self::Bound(realm)
    }

    fn require(self, realm: Realm) -> Result<(), Failure> {
        self.accepts(realm).then_some(()).ok_or(Failure::WrongRealm)
    }
}

#[derive(Clone, Copy, Hash, Eq, PartialEq)]
pub struct AccountId {
    realm: Realm,
    user_id: u64,
}

impl AccountId {
    pub fn new(realm: Realm, user_id: u64) -> Option<Self> {
        // Older exported identifiers passed through JavaScript Number.
        (1..=(1_u64 << 53) - 1)
            .contains(&user_id)
            .then_some(Self { realm, user_id })
    }

    pub fn realm(self) -> Realm {
        self.realm
    }

    pub fn user_id(self) -> u64 {
        self.user_id
    }
}

impl fmt::Debug for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountId")
            .field("realm", &self.realm)
            .finish_non_exhaustive()
    }
}

/// The host interns normalized input into unique local handles. Never use an
/// account number or a lossy hash as an alias. No email is kept by the flow.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct Alias(pub u64);

/// Identifies one specific prompt or pending operation, never a credential.
/// Unique across instances so a late callback cannot match a reopened form.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Ticket(u64);

impl Ticket {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(
            NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .expect("exhausted form operation identifiers"),
        )
    }
}
