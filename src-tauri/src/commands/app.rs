//! App-level commands: ping, capabilities, settings, cancellation, dev job.

use std::time::Instant;

use fp_core::dto::{
    CancelRequest, Capabilities, ComputerAccessStatus, JobStarted, OpenPrivacySettingsRequest,
    OperationStatus, Os, PingResponse, Settings, SettingsPatch, SimulateJobRequest,
    SpaceInsightsSummary, UpdateInfo, VolumeStorageSummary,
};
use fp_core::events::{self, OpCompleted, OpPhase, OpProgress};
use fp_core::{ids, AppError, AppResult, ErrorCode};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use super::blocking;
use crate::jobs::Throttle;
use crate::platform;
use crate::state::AppState;

// ----------------------------------------------------------------- app

pub fn ping_response(state: &AppState) -> PingResponse {
    PingResponse {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        contract_version: fp_core::CONTRACT_VERSION.to_string(),
        protocol_version: fp_core::PROTOCOL_VERSION,
        os: Os::current(),
        os_version: platform::os_version(),
        db_ready: state.store.schema_version().is_ok(),
        commands: Some(crate::COMMANDS.iter().map(|c| (*c).to_string()).collect()),
    }
}

#[tauri::command]
pub async fn app_ping(state: State<'_, AppState>) -> AppResult<PingResponse> {
    tracing::debug!("app_ping: UI connected");
    Ok(ping_response(&state))
}

#[tauri::command]
pub async fn platform_capabilities() -> AppResult<Capabilities> {
    Ok(platform::capabilities())
}

// ------------------------------------------------------------- updates

/// Whether this copy updates itself. Not in development or test builds,
/// and not when installed from the Microsoft Store, which updates the app
/// itself (Store apps live under `...\WindowsApps\`).
fn self_updating() -> bool {
    if cfg!(any(debug_assertions, feature = "e2e")) {
        return false;
    }
    if cfg!(windows) {
        let in_store = std::env::current_exe()
            .map(|p| {
                p.components()
                    .any(|c| c.as_os_str().eq_ignore_ascii_case("WindowsApps"))
            })
            .unwrap_or(false);
        return !in_store;
    }
    true
}

fn update_error(e: tauri_plugin_updater::Error) -> AppError {
    tracing::warn!(error = %e, "update failed");
    AppError::internal("Couldn't update FilePorter. Try again later, or download the new version from the website.")
}

async fn find_update<R: Runtime>(
    app: &AppHandle<R>,
) -> AppResult<Option<tauri_plugin_updater::Update>> {
    use tauri_plugin_updater::UpdaterExt;
    if !self_updating() {
        return Ok(None);
    }
    let updater = app.updater().map_err(update_error)?;
    updater.check().await.map_err(update_error)
}

/// Checks the latest release for a newer, signed version. `null` when this
/// is the newest, or when updates come from elsewhere (Microsoft Store,
/// development builds).
#[tauri::command]
pub async fn app_update_check<R: Runtime>(app: AppHandle<R>) -> AppResult<Option<UpdateInfo>> {
    let Some(update) = find_update(&app).await? else {
        return Ok(None);
    };
    tracing::info!(version = %update.version, "update available");
    Ok(Some(UpdateInfo {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        notes: update.body.clone().filter(|b| !b.trim().is_empty()),
    }))
}

/// Downloads the newer version, checks its signature, installs it and
/// restarts FilePorter. Doesn't return on success. Nothing changes if the
/// download or the signature check fails.
#[tauri::command]
pub async fn app_update_install<R: Runtime>(app: AppHandle<R>) -> AppResult<()> {
    let Some(update) = find_update(&app).await? else {
        return Err(AppError::not_found("FilePorter is already up to date."));
    };
    tracing::info!(version = %update.version, "installing update");
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(update_error)?;
    // Windows: the installer has already closed the app. macOS: the new
    // app is in place; start it.
    app.restart();
}

#[tauri::command]
pub async fn storage_volumes() -> AppResult<VolumeStorageSummary> {
    blocking(|| {
        fp_fs::disk::volumes()
            .map_err(|e| AppError::internal(format!("Could not list local volumes: {e}")))
    })
    .await
}

#[tauri::command]
pub async fn space_insights() -> AppResult<SpaceInsightsSummary> {
    blocking(|| Ok(fp_fs::insights::measure())).await
}

#[tauri::command]
pub async fn computer_access_status() -> AppResult<ComputerAccessStatus> {
    blocking(platform::computer_access_status).await
}

#[tauri::command]
pub async fn open_privacy_settings(req: OpenPrivacySettingsRequest) -> AppResult<()> {
    platform::open_privacy_settings(req.pane)
}

// ------------------------------------------------------------ settings

#[tauri::command]
pub async fn settings_get(state: State<'_, AppState>) -> AppResult<Settings> {
    let store = state.store.clone();
    let defaults = state.default_settings.clone();
    blocking(move || Ok(store.settings_get(&defaults)?)).await
}

pub fn validate_settings_patch(patch: &mut SettingsPatch) -> AppResult<()> {
    if let Some(map) = patch.category_extensions.as_mut() {
        *map = fp_fs::categorize::normalize_overrides(map).map_err(|(ext, msg)| {
            AppError::invalid_input(msg).with_details(
                serde_json::json!({ "field": "categoryExtensions", "extension": ext }),
            )
        })?;
    }
    if patch.history_retention_days.is_some_and(|d| d > 36_500) {
        return Err(AppError::invalid_input(
            "Keep History for at most 100 years, or 0 for forever.",
        )
        .with_details(serde_json::json!({ "field": "historyRetentionDays" })));
    }
    if let Some(id) = patch.default_receive_folder_id.as_mut() {
        *id = id.trim().to_string();
    }
    if let Some(name) = patch.device_name.as_mut() {
        *name = name.trim().to_string();
        if name.is_empty() || name.chars().count() > 63 {
            return Err(AppError::invalid_input(
                "Device name must be 1–63 characters.",
            ));
        }
        if name.chars().any(char::is_control) {
            return Err(AppError::invalid_input(
                "Device name can't contain control characters.",
            ));
        }
    }
    Ok(())
}

/// Trim the exclusion lists, drop empty entries, and refuse absolute folders
/// outside the granted folders.
fn validate_exclusions(
    store: &fp_store::Store,
    ex: &mut fp_core::dto::DuplicateExclusions,
) -> AppResult<()> {
    let clean = |v: &mut Vec<String>| {
        for s in v.iter_mut() {
            *s = s.trim().to_string();
        }
        v.retain(|s| !s.is_empty());
        v.dedup();
    };
    clean(&mut ex.folders);
    clean(&mut ex.patterns);
    let roots: Vec<std::path::PathBuf> = store
        .folders_list()?
        .into_iter()
        .map(|f| fp_fs::paths::canonicalize(&f.path).unwrap_or(f.path))
        .collect();
    for f in &ex.folders {
        let p = std::path::Path::new(f);
        let bad = if p.is_absolute() {
            // The folder may not exist yet: resolve what does.
            let c = fp_fs::paths::resolve_lenient(p);
            !roots.iter().any(|r| fp_fs::paths::is_within(&c, r))
        } else {
            f.split(['/', '\\']).any(|s| s == "..")
        };
        if bad {
            return Err(AppError::new(
                ErrorCode::PathNotAllowed,
                "Exclude folders inside the folders you've given FilePorter access to.",
            )
            .with_details(
                serde_json::json!({ "field": "duplicateExclusions.folders", "folder": f }),
            ));
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn settings_set(state: State<'_, AppState>, req: SettingsPatch) -> AppResult<Settings> {
    let mut patch = req;
    validate_settings_patch(&mut patch)?;
    let store = state.store.clone();
    let defaults = state.default_settings.clone();
    let watch = state.watch.clone();
    let saved = blocking(move || {
        if let Some(ex) = patch.duplicate_exclusions.as_mut() {
            validate_exclusions(&store, ex)?;
        }
        // The default receive folder must be a granted folder.
        if let Some(id) = patch.default_receive_folder_id.as_deref() {
            if !id.is_empty() && store.folder_get(id)?.is_none() {
                return Err(AppError::not_found(
                    "That folder is no longer in FilePorter. Add it again or pick another.",
                ));
            }
        }
        let saved = store.settings_update(&defaults, patch)?;
        watch.refresh();
        Ok(saved)
    })
    .await?;
    if let Some(node) = &state.node {
        node.set_name(&saved.device_name);
        node.set_discoverable(saved.discoverable);
        crate::commands::sharing::apply_transfer_settings(&state.store, node, &saved);
    }
    Ok(saved)
}

// ---------------------------------------------------------- operations

/// Cancel any running job by `operationId`. Idempotent: cancelling a job that
/// already finished succeeds and changes nothing.
#[tauri::command]
pub async fn operation_cancel(state: State<'_, AppState>, req: CancelRequest) -> AppResult<()> {
    let found = state.jobs.cancel(&req.operation_id);
    tracing::debug!(operation_id = %req.operation_id, found, "cancel requested");
    Ok(())
}

// ----------------------------------------------------------------- dev

/// Debug-only fake job for UI integration (progress, cancel, partial failure).
#[tauri::command]
pub async fn dev_simulate_job<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    req: SimulateJobRequest,
) -> AppResult<JobStarted> {
    if !cfg!(debug_assertions) {
        return Err(AppError::new(
            ErrorCode::NotFound,
            "This command is only available in debug builds.",
        ));
    }
    if req.steps == 0 || req.steps > 1000 || req.step_ms > 5000 {
        return Err(AppError::invalid_input(
            "steps must be 1–1000 and stepMs at most 5000.",
        ));
    }

    let operation_id = ids::new_id(ids::OPERATION);
    let token = state.jobs.start(&operation_id);
    let id = operation_id.clone();

    tauri::async_runtime::spawn(async move {
        let started = Instant::now();
        let mut throttle = Throttle::default();
        let (mut done, mut failed) = (0u32, 0u32);
        let mut status = OperationStatus::Completed;

        for step in 1..=req.steps {
            tokio::select! {
                _ = token.cancelled() => { status = OperationStatus::Cancelled; break; }
                _ = tokio::time::sleep(std::time::Duration::from_millis(req.step_ms.into())) => {}
            }
            if req.fail_at == Some(step) {
                failed += 1;
            } else {
                done += 1;
            }
            if throttle.ready() || step == req.steps {
                let _ = app.emit(
                    events::OP_PROGRESS,
                    OpProgress {
                        operation_id: id.clone(),
                        phase: OpPhase::Moving,
                        completed: step,
                        total: Some(req.steps),
                        bytes_done: None,
                        bytes_total: None,
                    },
                );
            }
        }

        if status == OperationStatus::Completed && failed > 0 {
            status = OperationStatus::Partial;
        }
        let detail = match status {
            OperationStatus::Cancelled => {
                format!("Cancelled after {} of {} steps.", done + failed, req.steps)
            }
            OperationStatus::Partial => {
                format!("{done} done. {failed} skipped: file in use by another app.")
            }
            _ => format!("{done} steps completed."),
        };
        let error = (failed > 0)
            .then(|| AppError::new(ErrorCode::FileInUse, "Another app is using this file."));
        let app_state = app.state::<AppState>();
        app_state.jobs.finish(&id);
        tracing::debug!(operation_id = %id, ?status, elapsed_ms = started.elapsed().as_millis() as u64, "simulated job finished");
        let _ = app.emit(
            events::OP_COMPLETED,
            OpCompleted {
                operation_id: id,
                status,
                succeeded: done,
                failed,
                skipped: 0,
                detail,
                error,
            },
        );
    });

    Ok(JobStarted { operation_id })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn state() -> AppState {
        AppState::with_store(Arc::new(fp_store::Store::open_in_memory().unwrap()), None)
    }

    #[test]
    fn ping_reports_versions_and_db() {
        let p = ping_response(&state());
        assert_eq!(p.contract_version, fp_core::CONTRACT_VERSION);
        assert!(p.db_ready);
        assert_eq!(p.os, Os::current());
    }

    #[test]
    fn device_name_is_validated_and_trimmed() {
        let mut ok = SettingsPatch {
            device_name: Some("  Studio iMac ".into()),
            ..Default::default()
        };
        validate_settings_patch(&mut ok).unwrap();
        assert_eq!(ok.device_name.as_deref(), Some("Studio iMac"));

        let mut empty = SettingsPatch {
            device_name: Some("   ".into()),
            ..Default::default()
        };
        assert_eq!(
            validate_settings_patch(&mut empty).unwrap_err().code,
            ErrorCode::InvalidInput
        );

        let mut long = SettingsPatch {
            device_name: Some("x".repeat(64)),
            ..Default::default()
        };
        assert!(validate_settings_patch(&mut long).is_err());
    }
}
