//! Logging to a daily-rotated file in the OS log directory (plus stdout in
//! debug builds). Never log filenames or absolute paths directly; use
//! `fp_core::redact::path`.

use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

const DEFAULT_FILTER: &str = if cfg!(debug_assertions) {
    "info,fileporter_lib=debug,fp_store=debug"
} else {
    "info"
};

/// Returns the writer guard, which must be kept alive. Returns `None` (and
/// logs to stderr only) if the log directory can't be created.
pub fn init(log_dir: &Path) -> Option<WorkerGuard> {
    let filter = EnvFilter::try_from_env("FILEPORTER_LOG")
        .unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));
    let stdout = cfg!(debug_assertions).then(|| fmt::layer().with_target(false));

    let (file_layer, guard) = match std::fs::create_dir_all(log_dir) {
        Ok(()) => {
            let appender = tracing_appender::rolling::daily(log_dir, "fileporter.log");
            let (writer, guard) = tracing_appender::non_blocking(appender);
            (
                Some(fmt::layer().with_ansi(false).with_writer(writer)),
                Some(guard),
            )
        }
        Err(e) => {
            eprintln!("FilePorter: can't create log directory: {e}");
            (None, None)
        }
    };

    // `try_init` so tests or a second call don't panic.
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(stdout)
        .with(file_layer)
        .try_init();
    guard
}
