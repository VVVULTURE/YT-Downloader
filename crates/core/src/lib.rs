//! Shared logic of YT Downloader.
//!
//! Without features this crate is pure (models, validation, search scoring,
//! format selection) and also compiles to wasm for the web frontend. The
//! `engine` feature adds what needs processes, files and the network.

pub mod error;
pub mod format;
pub mod input;
pub mod model;
pub mod protocol;
pub mod score;

#[cfg(feature = "engine")]
pub mod engine;
#[cfg(feature = "engine")]
pub mod settings;
#[cfg(feature = "engine")]
pub mod updater;

pub use error::{Error, ErrorKind};
pub use model::{DownloadRequest, MediaFormat, Mode};
