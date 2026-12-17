//! The selfEcho engine and [`api`], the one interface every shell uses.

pub mod api;
mod engine;
mod ocr;

#[cfg(feature = "ffi")]
uniffi::setup_scaffolding!();
