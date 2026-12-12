//! Event emission. The trait lives in fp-core so the core crates can emit
//! without Tauri; this module adapts it to the Tauri window.

pub use fp_core::events::{emit, EventSink};

/// Sends events to every window of the app.
pub struct TauriSink<R: tauri::Runtime>(pub tauri::AppHandle<R>);

impl<R: tauri::Runtime> EventSink for TauriSink<R> {
    fn emit_json(&self, event: &str, payload: serde_json::Value) {
        use tauri::Emitter;
        if let Err(e) = self.0.emit(event, payload) {
            tracing::warn!(event, error = %e, "failed to emit event");
        }
    }
}

#[cfg(test)]
pub mod testing {
    pub use fp_core::events::Recorder;
}
