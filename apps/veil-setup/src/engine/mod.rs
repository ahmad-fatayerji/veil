//! Install, update and uninstall, with no UI. Every path and the registry
//! root come from a `Layout`, so tests run against isolated roots.

pub mod detect;
pub mod identity;

#[cfg(test)]
pub(crate) mod testing;
