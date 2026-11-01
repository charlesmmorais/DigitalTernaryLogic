//! The project's `Circuits/` folder: `.dtl` files written by people or AI
//! models are compiled and added to the library as soon as they change.
//!
//! `Circuits/.imported.json` remembers the modification time of each file
//! already imported, so restarting the app does not re-import (and re-lay
//! out) chips that were since edited in the editor.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use dtl_core::netlist;
use dtl_core::project::chip_file_name;

use crate::app::Session;

/// Folder name inside a project.
pub const FOLDER: &str = "Circuits";
const STATE_FILE: &str = ".imported.json";
const SCAN_EVERY: Duration = Duration::from_millis(800);

/// Watches the folder.
pub struct Watcher {
    dir: PathBuf,
    imported: BTreeMap<String, u128>,
    last_scan: Option<Instant>,
}

fn stamp(t: SystemTime) -> u128 {
    t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

fn modified(path: &Path) -> Option<u128> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok().map(stamp)
}

impl Watcher {
    /// Watches `<project>/Circuits`, creating it if needed.
    pub fn new(project_dir: &Path) -> Watcher {
        let dir = project_dir.join(FOLDER);
        let _ = std::fs::create_dir_all(&dir);
        let imported = std::fs::read_to_string(dir.join(STATE_FILE))
            .ok()
            .and_then(|t| serde_json::from_str::<BTreeMap<String, String>>(&t).ok())
            .map(|m| {
                m.into_iter()
                    .filter_map(|(k, v)| v.parse().ok().map(|v| (k, v)))
                    .collect()
            })
            .unwrap_or_default();
        Watcher {
            dir,
            imported,
            last_scan: None,
        }
    }

    /// The watched folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn save_state(&self) {
        let map: BTreeMap<&String, String> = self.imported.iter().map(|(k, v)| (k, v.to_string())).collect();
        if let Ok(json) = serde_json::to_string_pretty(&map) {
            let _ = std::fs::write(self.dir.join(STATE_FILE), json);
        }
    }

    /// `.dtl` files whose contents changed since they were last imported.
    fn changed(&self) -> Vec<(String, PathBuf, u128)> {
        let mut out: Vec<(String, PathBuf, u128)> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dtl")))
            .filter_map(|p| {
                let name = p.file_name()?.to_str()?.to_string();
                let m = modified(&p)?;
                (self.imported.get(&name) != Some(&m)).then_some((name, p, m))
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Records a file written by the app itself, so it is not re-imported.
    pub fn mark(&mut self, path: &Path) {
        if let (Some(name), Some(m)) = (path.file_name().and_then(|n| n.to_str()), modified(path)) {
            self.imported.insert(name.to_string(), m);
            self.save_state();
        }
    }
}

/// Imports changed files. Call every frame; it only scans now and then.
pub fn poll(s: &mut Session) {
    if s.circuits.last_scan.is_some_and(|t| t.elapsed() < SCAN_EVERY) {
        return;
    }
    s.circuits.last_scan = Some(Instant::now());
    let changed = s.circuits.changed();
    if changed.is_empty() {
        return;
    }
    let mut imported = Vec::new();
    let mut errors = Vec::new();
    for (name, path, stamp) in changed {
        // Written but maybe not finished: wait for the next scan.
        let Ok(src) = std::fs::read_to_string(&path) else {
            continue;
        };
        if src.len() > netlist::MAX_SOURCE_BYTES {
            errors.push(format!("{name}: file is too large"));
        } else {
            match netlist::compile(&src, &s.project.library) {
                Ok(chips) => {
                    let group = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("CIRCUITS")
                        .to_string();
                    match s.project.save_chips_from_file(chips, &group) {
                        Ok(names) => imported.extend(names),
                        Err(e) => errors.push(format!("{name}: could not save: {e}")),
                    }
                }
                Err(es) => errors.extend(es.into_iter().map(|e| {
                    if e.line > 0 {
                        format!("{name}:{}: {}", e.line, e.message)
                    } else {
                        format!("{name}: {}", e.message)
                    }
                })),
            }
        }
        s.circuits.imported.insert(name, stamp);
    }
    s.circuits.save_state();
    if !errors.is_empty() {
        s.circuit_errors = errors;
    }
    if imported.is_empty() {
        return;
    }
    // Refresh what is on screen.
    let editing = s.editor.saved_name.clone();
    match editing {
        Some(n) if imported.iter().any(|c| c.eq_ignore_ascii_case(&n)) && !s.editor.dirty => {
            if let Some(c) = s.project.library.get(&n).cloned() {
                s.open_chip(c, Some(n));
            }
        }
        _ => s.rebuild_sim(),
    }
    s.notify(format!("Imported from {FOLDER}: {}", imported.join(", ")));
}

/// Writes the chip being edited to `Circuits/<NAME>.dtl`.
pub fn export_current(s: &mut Session) {
    let Some(name) = s.editor.saved_name.clone() else {
        s.notify("Save the chip first");
        return;
    };
    let Some(chip) = s.project.library.get(&name) else {
        return;
    };
    let text = netlist::to_text(chip, &s.project.library);
    let file = chip_file_name(&name).replace(".json", ".dtl");
    let path = s.circuits.dir().join(file);
    match std::fs::write(&path, text) {
        Ok(()) => {
            s.circuits.mark(&path);
            s.notify(format!("Exported {}", path.display()));
        }
        Err(e) => s.notify(format!("Export failed: {e}")),
    }
}

/// Asks for `.dtl` files and imports them: each is copied into the
/// `Circuits/` folder (replacing a file with the same name) and imported on
/// the next scan, with the usual error window and bottom-bar group.
pub fn import_files(s: &mut Session) {
    let Some(files) = rfd::FileDialog::new()
        .set_title("Import .dtl circuits")
        .add_filter("Ternary circuits", &["dtl"])
        .pick_files()
    else {
        return;
    };
    let mut copied = 0;
    for src in files {
        let Some(name) = src.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
            continue;
        };
        let dest = s.circuits.dir().join(&name);
        let same = std::fs::canonicalize(&src).ok() == std::fs::canonicalize(&dest).ok();
        if !same && let Err(e) = std::fs::copy(&src, &dest) {
            s.notify(format!("Could not import {name}: {e}"));
            continue;
        }
        // Import it even if it looks unchanged: the user asked for it.
        s.circuits.imported.remove(&name);
        copied += 1;
    }
    if copied > 0 {
        s.circuits.last_scan = None;
        poll(s);
    }
}

/// Opens the folder in the system file manager.
pub fn open_folder(s: &mut Session) {
    let dir = s.circuits.dir().to_path_buf();
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(e) = std::process::Command::new(program).arg(&dir).spawn() {
        s.notify(format!("Could not open {}: {e}", dir.display()));
    }
}
