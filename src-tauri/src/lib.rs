//! FilePorter Tauri app: wires the core crates to Tauri commands and events.
//!
//! This crate stays thin. Domain logic lives in `fp-*` crates so it can be
//! tested without a window.

mod commands;
mod jobs;
mod logging;
mod platform;
mod state;

use tauri::Manager;

use crate::state::AppState;

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let log_dir = app.path().app_log_dir()?;
            let guard = logging::init(&log_dir);
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                contract = fp_core::CONTRACT_VERSION,
                "FilePorter starting"
            );

            let state = AppState::open(&data_dir, guard)?;
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_ping,
            commands::platform_capabilities,
            commands::settings_get,
            commands::settings_set,
            commands::operation_cancel,
            commands::files_cancel,
            commands::dev_simulate_job,
        ])
        .run(tauri::generate_context!())
        .expect("error while running FilePorter");
}
