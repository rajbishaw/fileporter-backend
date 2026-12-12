//! Moving files to the Trash / Recycle Bin.

use std::path::Path;

/// Move an existing file to the Trash / Recycle Bin (used for Replace, so
/// the user's file can be restored).
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    #[allow(unused_mut)]
    let mut ctx = trash::TrashContext::default();
    #[cfg(target_os = "macos")]
    {
        // NSFileManager, not Finder scripting: no automation permission prompt.
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        ctx.set_delete_method(DeleteMethod::NsFileManager);
    }
    ctx.delete(path).map_err(|e| e.to_string())
}
