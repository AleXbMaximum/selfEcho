//! The selfEcho engine and [`api`], the one interface every shell uses.

pub mod api;
mod engine;
pub mod ocr_layout;

#[cfg(feature = "ffi")]
uniffi::setup_scaffolding!();
