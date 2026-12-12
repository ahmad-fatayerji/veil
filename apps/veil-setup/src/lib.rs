//! Veil's setup: installs, updates and uninstalls Veil for the current user.
//! `packaging/windows/IDENTITY.md` and the former `veil.nsi` are the contract.

pub mod cli;
pub mod layout;
pub mod engine;
pub mod log;
pub mod payload;
pub mod run;
pub mod ui;
