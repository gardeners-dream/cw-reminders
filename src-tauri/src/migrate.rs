//! Moving on from the 1.x (Electron) versions. The installer removes the old
//! program itself; this tidies what it left in the user's folders. Nothing
//! here ever touches reminders.json or the inbox.

use std::path::{Path, PathBuf};

/// Before this version first writes the reminders file, keep a copy of it as the old version left it.
pub fn keep_v1_copy(file: &Path) {
    let copy = file.with_file_name("reminders.before-v2.json");
    if file.exists() && !copy.exists() {
        let _ = std::fs::copy(file, copy);
    }
}

/// Browser caches the Electron versions kept in the data folder. This version
/// stores nothing there except reminders.json and the inbox. Listed by name so
/// that nothing else can ever be removed.
const BROWSER_LEFTOVERS: [&str; 38] = [
    "Cache", "Code Cache", "Crashpad", "DIPS", "DIPS-wal", "DIPS-shm", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "Dictionaries",
    "Extension State", "GPUCache", "GPUPersistentCache", "Local Storage", "Session Storage", "Shared Dictionary", "SharedStorage",
    "SharedStorage-wal", "Trust Tokens", "Trust Tokens-journal", "blob_storage", "declarative_performance_observer.db",
    "declarative_performance_observer.db-journal", "Network", "Local State", "Preferences", "lockfile", "WebStorage", "shared_proto_db",
    "VideoDecodeStats", "Service Worker", "Partitions", "DevToolsActivePort", "component_crx_cache",
    "GrShaderCache", "ShaderCache", "GraphiteDawnCache", ".updaterId",
];

pub fn remove_browser_leftovers(data_dir: &Path) -> usize {
    let mut removed = 0;
    for name in BROWSER_LEFTOVERS {
        let p = data_dir.join(name);
        let gone = if p.is_dir() { std::fs::remove_dir_all(&p).is_ok() } else { p.is_file() && std::fs::remove_file(&p).is_ok() };
        removed += gone as usize;
    }
    removed
}

fn local_app_data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Runs a little after start, once the installer has finished and the old app is gone.
pub fn clean_up_version_1(data_dir: &Path) {
    let Some(local) = local_app_data() else { return };
    let old_program = local.join("Programs").join("sticky-reminders");
    if old_program.join("Sticky Reminders.exe").exists() {
        if !old_program.join("resources").join("app.asar").exists() {
            return; // not what we expected to find: leave it alone
        }
        // The installer couldn't remove it (files in use at the time). Try again; if the
        // old version is somehow still running this fails harmlessly and its caches stay.
        if std::fs::remove_dir_all(&old_program).is_err() {
            return;
        }
    }
    remove_browser_leftovers(data_dir);
    // The old updater's download folder (it kept a copy of the last installer).
    let _ = std::fs::remove_dir_all(local.join("sticky-reminders-updater"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_browser_caches_are_removed() {
        let dir = std::env::temp_dir().join(format!("sr-migrate-{}", crate::core::new_id()));
        std::fs::create_dir_all(dir.join("inbox")).unwrap();
        std::fs::create_dir_all(dir.join("Cache").join("Cache_Data")).unwrap();
        std::fs::create_dir_all(dir.join("Local Storage").join("leveldb")).unwrap();
        std::fs::create_dir_all(dir.join("My own folder")).unwrap();
        for f in ["reminders.json", "inbox/1-abc.json", "Cache/Cache_Data/data_0", "Preferences", "DIPS", "reminders.json.corrupt-1", "notes.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        keep_v1_copy(&dir.join("reminders.json"));
        std::fs::write(dir.join("reminders.json"), "changed").unwrap();
        keep_v1_copy(&dir.join("reminders.json")); // only ever the first time
        assert_eq!(std::fs::read_to_string(dir.join("reminders.before-v2.json")).unwrap(), "x");

        assert_eq!(remove_browser_leftovers(&dir), 4);
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["My own folder", "inbox", "notes.txt", "reminders.before-v2.json", "reminders.json", "reminders.json.corrupt-1"]);
        assert!(dir.join("inbox").join("1-abc.json").exists());
        assert_eq!(remove_browser_leftovers(&dir), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
