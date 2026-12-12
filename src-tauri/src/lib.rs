//! FilePorter Tauri app: wires the core crates to Tauri commands and events.
//!
//! This crate stays thin. Domain logic lives in `fp-*` crates so it can be
//! tested without a window.

mod commands;
mod events;
mod jobs;
mod logging;
mod platform;
mod services;
mod state;

use tauri::Manager;

use crate::state::AppState;

/// Every command the UI can call. A macro so the app and the IPC tests
/// register exactly the same list.
macro_rules! app_handlers {
    () => {
        tauri::generate_handler![
            $crate::commands::app::app_ping,
            $crate::commands::app::platform_capabilities,
            $crate::commands::app::settings_get,
            $crate::commands::app::settings_set,
            $crate::commands::app::operation_cancel,
            $crate::commands::app::dev_simulate_job,
            $crate::commands::files::folders_grant,
            $crate::commands::files::folders_list,
            $crate::commands::files::folders_revoke,
            $crate::commands::files::files_scan,
            $crate::commands::files::files_cancel,
            $crate::commands::files::scans_latest,
            $crate::commands::files::files_list,
            $crate::commands::files::files_get_metadata,
            $crate::commands::files::files_reveal,
            $crate::commands::organize::categories_summary,
            $crate::commands::organize::categorize_preview,
            $crate::commands::organize::operation_apply,
            $crate::commands::organize::history_list,
            $crate::commands::organize::operation_detail,
            $crate::commands::organize::operation_undo,
            $crate::commands::sharing::devices_discover_start,
            $crate::commands::sharing::devices_discover_stop,
            $crate::commands::sharing::devices_list,
            $crate::commands::sharing::devices_add_manual,
            $crate::commands::sharing::devices_forget,
            $crate::commands::sharing::pair_request,
            $crate::commands::sharing::pair_respond,
            $crate::commands::sharing::pair_cancel,
            $crate::commands::sharing::transfer_pick_items,
            $crate::commands::sharing::transfer_send,
            $crate::commands::sharing::transfer_cancel,
            $crate::commands::sharing::transfer_retry,
            $crate::commands::sharing::transfer_accept,
            $crate::commands::sharing::transfer_decline,
            $crate::commands::sharing::transfer_resolve_conflict,
            $crate::commands::sharing::transfers_list,
        ]
    };
}

#[cfg(test)]
mod ipc_tests;

/// Start the sharing node. Failure doesn't stop the app: file features still
/// work and sharing commands report the problem.
fn start_sharing<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    data_dir: &std::path::Path,
) -> Option<fp_net::Node> {
    let name = state
        .store
        .settings_get(&state.default_settings)
        .map(|s| s.device_name)
        .unwrap_or_else(|_| state.default_settings.device_name.clone());
    let downloads_dir = app
        .path()
        .download_dir()
        .unwrap_or_else(|_| data_dir.join("Received"));
    let port = std::env::var("FILEPORTER_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(fp_net::DEFAULT_PORT);
    let cfg = fp_net::NodeConfig {
        data_dir: data_dir.to_path_buf(),
        store: state.store.clone(),
        events: std::sync::Arc::new(events::TauriSink(app.clone())),
        name,
        os_version: Some(platform::os_version()),
        port,
        downloads_dir,
        discovery: true,
        trash: fp_net::Trash::System,
    };
    match tauri::async_runtime::block_on(fp_net::Node::start(cfg)) {
        Ok(node) => Some(node),
        Err(e) => {
            tracing::error!(error = %e.message, "sharing not started");
            None
        }
    }
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // FILEPORTER_DATA_DIR runs a second, independent instance on the
            // same computer (own identity, database and logs), for testing
            // sharing locally.
            let data_override =
                std::env::var_os("FILEPORTER_DATA_DIR").map(std::path::PathBuf::from);
            let data_dir = match &data_override {
                Some(d) => d.clone(),
                None => app.path().app_data_dir()?,
            };
            let log_dir = match &data_override {
                Some(d) => d.join("logs"),
                None => app.path().app_log_dir()?,
            };
            let guard = logging::init(&log_dir);
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                contract = fp_core::CONTRACT_VERSION,
                "FilePorter starting"
            );

            let mut state = AppState::open(&data_dir, guard)?;
            state.node = start_sharing(app.handle(), &state, &data_dir);
            app.manage(state);
            Ok(())
        })
        .invoke_handler(app_handlers!())
        .run(tauri::generate_context!())
        .expect("error while running FilePorter");
}
