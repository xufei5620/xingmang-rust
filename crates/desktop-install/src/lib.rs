//! Desktop installers use the platform host for privileged operations and
//! the common post-install policy for account, generation and profile checks.
#![deny(unsafe_code)]

pub mod desktop_macos;
pub mod mac_bundle;
pub mod preview;
