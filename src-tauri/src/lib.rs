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

/// Every command the UI can call, as `module::command`. The app, the IPC
/// tests and `app_ping`'s `commands` list are all built from this one list.
macro_rules! with_commands {
    ($cb:ident) => {
        $cb!(
            app::app_ping,
            app::platform_capabilities,
            app::storage_volumes,
            app::space_insights,
            organize::space_insights_preview,
            app::computer_access_status,
            app::open_privacy_settings,
            app::settings_get,
            app::settings_set,
            app::operation_cancel,
            app::dev_simulate_job,
            files::folders_grant,
            files::folders_list,
            files::folders_revoke,
            files::files_scan,
            files::files_cancel,
            files::scans_latest,
            files::files_list,
            files::files_get_metadata,
            files::files_thumbnail,
            files::files_reveal,
            organize::categories_summary,
            organize::categorize_preview,
            organize::operation_apply,
            organize::operation_apply_selected,
            organize::history_list,
            organize::operation_detail,
            organize::plan_actions,
            organize::operation_undo,
            organize::history_prune,
            organize::overview_summary,
            organize::duplicates_find,
            organize::duplicates_list,
            organize::duplicates_preview,
            organize::duplicates_keep_group,
            organize::duplicates_unkeep_group,
            organize::regenerable_folders_list,
            organize::regenerable_folders_preview,
            organize::folder_duplicates_list,
            organize::folder_duplicates_preview,
            organize::rules_list,
            organize::rules_save,
            organize::rules_delete,
            organize::rules_preview,
            organize::rules_reorder,
            organize::rules_suggestions,
            sharing::device_self,
            sharing::devices_discover_start,
            sharing::devices_discover_stop,
            sharing::devices_list,
            sharing::devices_add_manual,
            sharing::devices_forget,
            sharing::pair_request,
            sharing::pair_respond,
            sharing::pair_cancel,
            sharing::transfer_pick_items,
            sharing::transfer_send,
            sharing::transfer_cancel,
            sharing::transfer_retry,
            sharing::transfer_resume,
            sharing::transfer_accept,
            sharing::transfer_decline,
            sharing::transfer_resolve_conflict,
            sharing::transfers_list,
            assist::suggestions_list,
            assist::suggestions_dismiss,
            assist::suggestions_restore,
            assist::cleanup_preview,
            assist::transfer_items,
            assist::transfer_item_thumbnail,
            assist::history_item_thumbnail
        )
    };
}

macro_rules! handler_list {
    ($($m:ident :: $f:ident),* $(,)?) => {
        tauri::generate_handler![$($crate::commands::$m::$f),*]
    };
}

macro_rules! name_list {
    ($($m:ident :: $f:ident),* $(,)?) => {
        &[$(stringify!($f)),*]
    };
}

/// Registered handlers (see `with_commands!`).
macro_rules! app_handlers {
    () => {
        with_commands!(handler_list)
    };
}

/// Names of every command, in registration order (`app_ping.commands`).
pub const COMMANDS: &[&str] = with_commands!(name_list);

#[cfg(test)]
mod ipc_tests;

/// Start the sharing node. Failure doesn't stop the app: file features still
/// work and sharing commands report the problem.
fn start_sharing<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    data_dir: &std::path::Path,
) -> Option<fp_net::Node> {
    let settings = state
        .store
        .settings_get(&state.default_settings)
        .unwrap_or_else(|_| state.default_settings.clone());
    let name = settings.device_name.clone();
    let downloads_dir = app
        .path()
        .download_dir()
        .unwrap_or_else(|_| data_dir.join("Received"));
    let port = std::env::var("FILEPORTER_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(fp_net::DEFAULT_PORT);
    // The keychain in release builds. Debug builds (rebuilt often, so macOS
    // would ask for keychain access after each build) and extra test
    // instances use a 0600 file unless FILEPORTER_KEYCHAIN=1.
    let use_keychain = std::env::var("FILEPORTER_KEYCHAIN")
        .map(|v| v == "1")
        .unwrap_or(!cfg!(debug_assertions) && std::env::var_os("FILEPORTER_DATA_DIR").is_none());
    let key_store = if use_keychain {
        fp_net::KeyStore::Keychain {
            service: format!("FilePorter device key ({})", data_dir.display()),
        }
    } else {
        fp_net::KeyStore::File
    };
    let cfg = fp_net::NodeConfig {
        data_dir: data_dir.to_path_buf(),
        key_store,
        store: state.store.clone(),
        events: std::sync::Arc::new(events::TauriSink(app.clone())),
        name,
        os_version: Some(platform::os_version()),
        port,
        downloads_dir,
        discovery: true,
        discoverable: settings.discoverable,
        trash: fp_net::Trash::System,
    };
    match tauri::async_runtime::block_on(fp_net::Node::start(cfg)) {
        Ok(node) => {
            commands::sharing::apply_transfer_settings(&state.store, &node, &settings);
            Some(node)
        }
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
            state
                .watch
                .start(std::sync::Arc::new(events::TauriSink(app.handle().clone())));
            app.manage(state);
            Ok(())
        })
        .invoke_handler(app_handlers!())
        .run(tauri::generate_context!())
        .expect("error while running FilePorter");
}
