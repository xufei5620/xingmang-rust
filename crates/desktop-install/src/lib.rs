//! Desktop installers use the platform host for privileged operations and
//! the common post-install policy for account, generation and profile checks.
#![deny(unsafe_code)]

pub mod desktop_macos;
pub mod desktop_windows;
pub mod first_install;
pub mod inventory;
#[cfg(any(target_os = "macos", test))]
mod mac_add;
pub mod mac_bundle;
pub mod mac_inventory;
pub mod mac_swap;
pub mod mac_zip;
pub mod official;
pub mod preview;
pub mod win_packages;
