//! Drives the external download engine (yt-dlp, FFmpeg, a JavaScript runtime)
//! behind a Rust interface: one request in, finished files and events out.

mod output;
mod process;
mod run;
mod selfcheck;
mod toolchain;

pub use run::{JobOptions, Outcome, probe_heights, run};
pub use selfcheck::self_check;
pub use tokio_util::sync::CancellationToken;
pub use toolchain::{JsRuntime, Toolchain};
