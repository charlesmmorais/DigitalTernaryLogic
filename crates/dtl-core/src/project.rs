//! Projects on disk.
//!
//! Same layout as Digital Logic Sim:
//!
//! ```text
//! <projects dir>/<project name>/ProjectDescription.json
//! <projects dir>/<project name>/Chips/<chip name>.json
//! ```

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::builtins;
use crate::chip_type::ChipType;
use crate::description::{ChipCollection, ChipDescription, DTL_VERSION, ProjectDescription, StarredItem};
use crate::library::ChipLibrary;

/// Largest chip or project file accepted when loading (16 MiB).
pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Default folder holding all projects. `DTL_PROJECTS_DIR` overrides it.
///
/// - Windows: `Documents\DigitalTernaryLogic\Projects` in the user's profile.
///   Not `%APPDATA%`: Windows gives packaged apps (an MSIX-installed AI client
///   that launches the MCP server, for example) a private copy of AppData, so
///   projects written there would be invisible to the editor.
/// - Elsewhere: `$XDG_DATA_HOME/DigitalTernaryLogic/Projects`, or
///   `~/.local/share/DigitalTernaryLogic/Projects`.
pub fn default_projects_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("DTL_PROJECTS_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    let base = if cfg!(windows) {
        std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Documents"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
    };
    base.unwrap_or_else(|| PathBuf::from("."))
        .join("DigitalTernaryLogic")
        .join("Projects")
}

/// Where earlier versions kept projects on Windows (`%APPDATA%`).
fn legacy_projects_dir() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("DigitalTernaryLogic").join("Projects"))
}

fn copy_dir(from: &Path, to: &Path, depth: usize) -> io::Result<()> {
    if depth > 8 {
        return Ok(());
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let dest = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &dest, depth + 1)?;
        } else if kind.is_file() && !dest.exists() {
            fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

/// Copies projects from the folder earlier versions used into `target`,
/// when `target` is the default folder and lacks them. The old folder is left
/// as it was. Returns the names of the projects copied.
pub fn migrate_legacy_projects(target: &Path) -> Vec<String> {
    let Some(old) = legacy_projects_dir() else {
        return Vec::new();
    };
    if target != default_projects_dir() || old == target || !old.is_dir() {
        return Vec::new();
    }
    let mut copied = Vec::new();
    for name in Project::list(&old) {
        let dest = target.join(&name);
        if dest.exists() {
            continue;
        }
        if copy_dir(&old.join(&name), &dest, 0).is_ok() {
            copied.push(name);
        }
    }
    copied
}

const PROJECT_FILE: &str = "ProjectDescription.json";
const CHIPS_DIR: &str = "Chips";
/// Name of the library collection that receives newly saved chips.
pub const USER_COLLECTION: &str = "OTHER";
/// Library group for chips imported one per file.
pub const IMPORTED_COLLECTION: &str = "CIRCUITS";

/// A loaded project: settings, library and folder.
#[derive(Clone, Debug)]
pub struct Project {
    /// Settings and library layout.
    pub description: ProjectDescription,
    /// Built-in and player chips.
    pub library: ChipLibrary,
    dir: PathBuf,
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// File name for a chip. Characters Windows rejects, and `%`, are
/// percent-encoded, so any chip name maps to one safe file in `Chips/`.
pub fn chip_file_name(name: &str) -> String {
    let mut s = String::with_capacity(name.len() + 5);
    for c in name.chars() {
        if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '%') || c.is_control() {
            s.push_str(&format!("%{:02X}", c as u32));
        } else {
            s.push(c);
        }
    }
    s.push_str(".json");
    s
}

fn read_limited(path: &Path) -> io::Result<String> {
    let len = fs::metadata(path)?.len();
    if len > MAX_FILE_BYTES {
        return Err(invalid(format!(
            "{} is larger than {MAX_FILE_BYTES} bytes",
            path.display()
        )));
    }
    fs::read_to_string(path)
}

fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let json = serde_json::to_string_pretty(value).map_err(|e| invalid(e.to_string()))?;
    // Write to a temporary file first so a crash never leaves half a file.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)
}

/// Returns a valid chip name, or why it is not one.
pub fn validate_chip_name(name: &str, library: &ChipLibrary, editing: Option<&str>) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Name cannot be empty".into());
    }
    if trimmed.len() > 64 {
        return Err("Name is too long".into());
    }
    if library.is_builtin(trimmed) {
        return Err("Name is used by a built-in chip".into());
    }
    let renaming_self = editing.is_some_and(|e| e.eq_ignore_ascii_case(trimmed));
    if library.contains(trimmed) && !renaming_self {
        return Err("A chip with this name already exists".into());
    }
    Ok(())
}

impl Project {
    /// Creates a new, empty project in `projects_dir/name`.
    pub fn create(projects_dir: &Path, name: &str) -> io::Result<Project> {
        let dir = projects_dir.join(sanitize_dir(name)?);
        if dir.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "a project with this name already exists",
            ));
        }
        fs::create_dir_all(dir.join(CHIPS_DIR))?;
        let mut collections: Vec<ChipCollection> = builtins::default_collections()
            .into_iter()
            .map(|(n, chips)| ChipCollection {
                name: n.to_string(),
                chips: chips.iter().map(|t| t.name().to_string()).collect(),
                is_toggled_open: false,
            })
            .collect();
        collections.push(ChipCollection {
            name: USER_COLLECTION.into(),
            chips: Vec::new(),
            is_toggled_open: false,
        });
        let starred = ["IN/OUT", "MIN", "MAX", "NEG", "PTI", "NTI"]
            .iter()
            .map(|n| StarredItem {
                name: (*n).into(),
                is_collection: *n == "IN/OUT",
            })
            .collect();
        let description = ProjectDescription {
            project_name: name.to_string(),
            dtl_version_last_saved: DTL_VERSION.into(),
            prefs_main_pin_names_display_mode: 0,
            prefs_chip_pin_names_display_mode: 1,
            prefs_grid_display_mode: 1,
            prefs_snapping: 0,
            prefs_straight_wires: 0,
            prefs_sim_paused: false,
            prefs_sim_target_steps_per_second: 1000,
            prefs_sim_steps_per_clock_tick: 250,
            all_custom_chip_names: Vec::new(),
            starred_list: starred,
            chip_collections: collections,
        };
        let project = Project {
            description,
            library: ChipLibrary::with_builtins(),
            dir,
        };
        project.save_description()?;
        Ok(project)
    }

    /// Loads the project in `dir`. Chips that fail to parse are skipped and
    /// reported in the second value.
    pub fn load(dir: &Path) -> io::Result<(Project, Vec<String>)> {
        let text = read_limited(&dir.join(PROJECT_FILE))?;
        let mut description: ProjectDescription = serde_json::from_str(&text).map_err(|e| invalid(e.to_string()))?;
        add_missing_builtins(&mut description);
        let mut library = ChipLibrary::with_builtins();
        let mut problems = Vec::new();
        let chips_dir = dir.join(CHIPS_DIR);
        if chips_dir.is_dir() {
            for entry in fs::read_dir(&chips_dir)? {
                let path = entry?.path();
                if path.extension().is_none_or(|e| e != "json") {
                    continue;
                }
                let parsed = read_limited(&path)
                    .and_then(|t| serde_json::from_str::<ChipDescription>(&t).map_err(|e| invalid(e.to_string())));
                match parsed {
                    Ok(mut chip) if !library.is_builtin(&chip.name) => {
                        chip.chip_type = ChipType::Custom;
                        library.insert(chip);
                    }
                    Ok(chip) => problems.push(format!("{}: name clashes with a built-in chip", chip.name)),
                    Err(e) => problems.push(format!("{}: {e}", path.display())),
                }
            }
        }
        Ok((
            Project {
                description,
                library,
                dir: dir.to_path_buf(),
            },
            problems,
        ))
    }

    /// Lists project folders under `projects_dir`.
    pub fn list(projects_dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(projects_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join(PROJECT_FILE).is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort_by_key(|n| n.to_ascii_lowercase());
        names
    }

    /// The project's folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Writes `ProjectDescription.json`.
    pub fn save_description(&self) -> io::Result<()> {
        let mut d = self.description.clone();
        d.dtl_version_last_saved = DTL_VERSION.into();
        write_json(&self.dir.join(PROJECT_FILE), &d)
    }

    /// Saves (or replaces) a player chip and adds it to the library. A new
    /// chip is also added to the user collection and to the bottom bar.
    pub fn save_chip(&mut self, mut chip: ChipDescription) -> io::Result<()> {
        chip.chip_type = ChipType::Custom;
        chip.dtl_version = DTL_VERSION.into();
        write_json(&self.dir.join(CHIPS_DIR).join(chip_file_name(&chip.name)), &chip)?;
        let is_new = !self.library.contains(&chip.name);
        if is_new {
            self.description.all_custom_chip_names.push(chip.name.clone());
            if let Some(c) = self
                .description
                .chip_collections
                .iter_mut()
                .find(|c| c.name == USER_COLLECTION)
            {
                c.chips.push(chip.name.clone());
            } else {
                self.description.chip_collections.push(ChipCollection {
                    name: USER_COLLECTION.into(),
                    chips: vec![chip.name.clone()],
                    is_toggled_open: false,
                });
            }
            self.description.starred_list.push(StarredItem {
                name: chip.name.clone(),
                is_collection: false,
            });
        }
        self.library.insert(chip);
        self.save_description()
    }

    /// Saves the chips of one `.dtl` file into a library group shown as a
    /// single bottom bar entry: a file with several chips gets a group named
    /// after it (`group`), a single chip goes to the shared `CIRCUITS` group.
    pub fn save_chips_from_file(&mut self, chips: Vec<ChipDescription>, group: &str) -> io::Result<Vec<String>> {
        let names: Vec<String> = chips.iter().map(|c| c.name.clone()).collect();
        for c in chips {
            self.save_chip(c)?;
        }
        let group = if names.len() > 1 { group } else { IMPORTED_COLLECTION };
        self.place_in_group(group, &names);
        self.save_description()?;
        Ok(names)
    }

    /// Puts chips into the library group `group` (created if needed), takes
    /// them out of the default group and off the bottom bar as single
    /// entries, and puts the group on the bottom bar.
    pub fn place_in_group(&mut self, group: &str, names: &[String]) {
        let group = group.trim().to_uppercase();
        if group.is_empty()
            || builtins::default_collections()
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case(&group))
        {
            return;
        }
        let d = &mut self.description;
        let is_member = |n: &String| names.iter().any(|m| m.eq_ignore_ascii_case(n));
        for c in d.chip_collections.iter_mut().filter(|c| c.name == USER_COLLECTION) {
            c.chips.retain(|n| !is_member(n));
        }
        match d.chip_collections.iter_mut().find(|c| c.name == group) {
            Some(c) => {
                for n in names {
                    if !c.chips.iter().any(|x| x.eq_ignore_ascii_case(n)) {
                        c.chips.push(n.clone());
                    }
                }
            }
            None => d.chip_collections.push(ChipCollection {
                name: group.clone(),
                chips: names.to_vec(),
                is_toggled_open: false,
            }),
        }
        d.starred_list.retain(|s| s.is_collection || !is_member(&s.name));
        if !d.starred_list.iter().any(|s| s.is_collection && s.name == group) {
            d.starred_list.push(StarredItem {
                name: group,
                is_collection: true,
            });
        }
    }

    /// Regroups the bottom bar by the `.dtl` files in the project's
    /// `Circuits/` folder: a file with several chips becomes a group named
    /// after it, single chips go to `CIRCUITS`. Returns the groups made.
    pub fn organize_by_circuit_files(&mut self) -> io::Result<Vec<String>> {
        let dir = self.dir.join("Circuits");
        let mut files: Vec<PathBuf> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dtl")))
            .collect();
        files.sort();
        let mut groups = Vec::new();
        for f in files {
            let Ok(src) = read_limited(&f) else { continue };
            let Ok(names) = crate::netlist::chip_names(&src) else {
                continue;
            };
            let names: Vec<String> = names
                .into_iter()
                .filter(|n| self.library.get(n).is_some_and(|c| c.chip_type == ChipType::Custom))
                .collect();
            let Some(stem) = f.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let group = match names.len() {
                0 => continue,
                1 => IMPORTED_COLLECTION,
                _ => stem,
            };
            self.place_in_group(group, &names);
            let group = group.to_uppercase();
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
        self.save_description()?;
        Ok(groups)
    }

    /// Deletes a player chip, removes it from every chip that used it and
    /// from the library lists.
    pub fn delete_chip(&mut self, name: &str) -> io::Result<()> {
        let Some(removed) = self.library.remove(name) else {
            return Err(invalid("not a player chip"));
        };
        let file = self.dir.join(CHIPS_DIR).join(chip_file_name(&removed.name));
        if file.exists() {
            fs::remove_file(file)?;
        }
        let users: Vec<ChipDescription> = self
            .library
            .iter()
            .filter(|c| {
                c.chip_type == ChipType::Custom && c.sub_chips.iter().any(|s| s.name.eq_ignore_ascii_case(name))
            })
            .cloned()
            .collect();
        for mut c in users {
            let gone: Vec<i32> = c
                .sub_chips
                .iter()
                .filter(|s| s.name.eq_ignore_ascii_case(name))
                .map(|s| s.id)
                .collect();
            c.sub_chips.retain(|s| !gone.contains(&s.id));
            c.wires
                .retain(|w| !gone.contains(&w.source_pin_address.owner) && !gone.contains(&w.target_pin_address.owner));
            c.displays.retain(|d| !gone.contains(&d.sub_chip_id));
            self.save_chip(c)?;
        }
        let d = &mut self.description;
        d.all_custom_chip_names.retain(|n| !n.eq_ignore_ascii_case(name));
        d.starred_list
            .retain(|s| s.is_collection || !s.name.eq_ignore_ascii_case(name));
        for c in &mut d.chip_collections {
            c.chips.retain(|n| !n.eq_ignore_ascii_case(name));
        }
        self.save_description()
    }

    /// Renames a player chip everywhere it is used.
    pub fn rename_chip(&mut self, old: &str, new: &str) -> io::Result<()> {
        let new = new.trim();
        validate_chip_name(new, &self.library, Some(old)).map_err(invalid)?;
        let Some(mut chip) = self.library.remove(old) else {
            return Err(invalid("not a player chip"));
        };
        let old_file = self.dir.join(CHIPS_DIR).join(chip_file_name(&chip.name));
        let old_name = std::mem::replace(&mut chip.name, new.to_string());
        if old_file.exists() {
            fs::remove_file(old_file)?;
        }
        self.library.insert(chip.clone());
        write_json(&self.dir.join(CHIPS_DIR).join(chip_file_name(new)), &chip)?;
        let users: Vec<ChipDescription> = self
            .library
            .iter()
            .filter(|c| c.sub_chips.iter().any(|s| s.name.eq_ignore_ascii_case(&old_name)))
            .cloned()
            .collect();
        for mut c in users {
            for s in &mut c.sub_chips {
                if s.name.eq_ignore_ascii_case(&old_name) {
                    s.name = new.to_string();
                }
            }
            write_json(&self.dir.join(CHIPS_DIR).join(chip_file_name(&c.name)), &c)?;
            self.library.insert(c);
        }
        let rename = |n: &mut String| {
            if n.eq_ignore_ascii_case(&old_name) {
                *n = new.to_string();
            }
        };
        let d = &mut self.description;
        d.all_custom_chip_names.iter_mut().for_each(rename);
        d.starred_list
            .iter_mut()
            .filter(|s| !s.is_collection)
            .for_each(|s| rename(&mut s.name));
        d.chip_collections
            .iter_mut()
            .flat_map(|c| c.chips.iter_mut())
            .for_each(rename);
        self.save_description()
    }
}

fn sanitize_dir(name: &str) -> io::Result<String> {
    let t = name.trim();
    if t.is_empty()
        || t == "."
        || t == ".."
        || t.chars()
            .any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
    {
        return Err(invalid("invalid project name"));
    }
    Ok(t.to_string())
}

/// Adds built-in chips that a project made by an older version does not list
/// to their default library group, so new built-ins show up everywhere.
fn add_missing_builtins(d: &mut ProjectDescription) {
    for (group, chips) in builtins::default_collections() {
        for t in chips {
            let name = t.name();
            if d.chip_collections
                .iter()
                .any(|c| c.chips.iter().any(|n| n.eq_ignore_ascii_case(name)))
            {
                continue;
            }
            match d.chip_collections.iter_mut().find(|c| c.name == group) {
                Some(c) => c.chips.push(name.to_string()),
                None => d.chip_collections.push(ChipCollection {
                    name: group.to_string(),
                    chips: vec![name.to_string()],
                    is_toggled_open: false,
                }),
            }
        }
    }
}
