//! Fanout core: storage, secrets, settings, and logging for the desktop publisher.
//!
//! This crate has no Tauri dependency so it can be tested headless on every OS.

pub mod accounts;
pub mod adapters;
pub mod catalog;
pub mod credentials;
pub mod db;
pub mod error;
pub mod ids;
pub mod jobs;
pub mod logging;
pub mod media;
pub mod oauth;
pub mod platform;
pub mod redact;
pub mod runner;
pub mod secrets;
pub mod settings;
pub mod videos;

pub use error::{CoreError, CoreResult};
