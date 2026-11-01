//! Bars, menus and dialogs.

use dtl_core::builtins::ADDRESS_SPACE;
use dtl_core::project::validate_chip_name;
use dtl_core::{ChipLibrary, ChipType, PinColour, PinState, PinValueDisplayMode, StarredItem};
use egui::{Align, Align2, Color32, Context, Layout, RichText, Ui};

use crate::app::Session;
use crate::canvas::{Hit, Mode, Placing};
use crate::editor::{self, Editor, Element};
use crate::theme;

/// Largest value of a 12-trit ROM word.
const ROM_MAX: i32 = 265_720;

/// Open menus and dialogs.
#[derive(Default)]
pub struct Menus {
    /// Text typed in the bottom bar's chip search.
    search: String,
    pause: bool,
    save: Option<SaveDialog>,
    library: Option<LibraryDialog>,
    prefs: bool,
    rom: Option<RomDialog>,
    confirm_new: bool,
    confirm_quit: bool,
}

struct SaveDialog {
    name: String,
    colour: [f32; 3],
    displays: Vec<(i32, String, bool)>,
    error: Option<String>,
}

#[derive(Default)]
struct LibraryDialog {
    selected: Option<String>,
    rename: String,
    confirm_delete: bool,
    error: Option<String>,
}

struct RomDialog {
    id: i32,
    rows: Vec<String>,
    as_trits: bool,
    error: Option<String>,
}

impl Menus {
    /// Pre-fills the chip search (development self-check).
    pub fn set_search(&mut self, text: &str) {
        self.search = text.to_string();
    }

    /// Opens the pause (Esc) menu.
    pub fn open_pause(&mut self) {
        self.pause = !self.pause;
    }

    /// Opens the save dialog for the chip being edited.
    pub fn open_save(&mut self, editor: &Editor, lib: &ChipLibrary) {
        let saved = editor.saved_name.as_ref().and_then(|n| lib.get(n));
        let shown: Vec<i32> = saved
            .map(|c| c.displays.iter().map(|d| d.sub_chip_id).collect())
            .unwrap_or_default();
        let displays = editor
            .display_subchips(lib)
            .into_iter()
            .map(|id| {
                let name = editor.subchip(id).map_or_else(String::new, |s| {
                    if s.label.is_empty() {
                        format!("{} #{id}", s.name)
                    } else {
                        s.label.clone()
                    }
                });
                (id, name, saved.is_none() || shown.contains(&id))
            })
            .collect();
        let colour = saved
            .map(|c| [c.colour.r, c.colour.g, c.colour.b])
            .unwrap_or_else(|| random_colour(editor));
        self.save = Some(SaveDialog {
            name: editor.saved_name.clone().unwrap_or_default(),
            colour,
            displays,
            error: None,
        });
        self.pause = false;
    }
}

fn random_colour(editor: &Editor) -> [f32; 3] {
    // Deterministic but varied: hash the number of parts.
    let h = (editor.chip.sub_chips.len() as f32 * 0.618_034 + 0.3).fract();
    let c = egui::ecolor::Hsva::new(h, 0.55, 0.75, 1.0).to_rgb();
    [c[0], c[1], c[2]]
}

fn start_placing(s: &mut Session, name: &str) {
    s.editor.selection.clear();
    s.canvas.mode = Mode::Placing(Placing {
        name: name.to_string(),
        bus_origin: None,
        rotation: 0,
    });
}

// ------------------------------------------------------------------------
// Bars
// ------------------------------------------------------------------------

/// Top bar: chip name and simulation controls.
pub fn top_bar(s: &mut Session, ui: &mut Ui) {
    egui::Panel::top("top_bar").exact_size(30.0).show(ui, |ui| {
        ui.horizontal_centered(|ui| {
            let chip = s.editor.saved_name.clone().unwrap_or_else(|| "UNTITLED CHIP".into());
            let dirty = if s.editor.dirty { " *" } else { "" };
            ui.label(
                RichText::new(format!(
                    "{}  \u{203a}  {chip}{dirty}",
                    s.project.description.project_name
                ))
                .strong(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut shared = s.runner.lock();
                let label = if shared.paused {
                    "\u{25b6} Run"
                } else {
                    "\u{23f8} Pause"
                };
                if ui.button(label).clicked() {
                    shared.paused = !shared.paused;
                    s.project.description.prefs_sim_paused = shared.paused;
                }
                if shared.paused && ui.button("Step").clicked() {
                    shared.step_once = true;
                }
                let mut target = shared.target_sps;
                ui.add(
                    egui::DragValue::new(&mut target)
                        .range(1..=1_000_000)
                        .speed(10.0)
                        .suffix(" steps/s"),
                );
                if target != shared.target_sps {
                    shared.target_sps = target;
                    s.project.description.prefs_sim_target_steps_per_second = target;
                }
                let mut clock = shared.sim.steps_per_clock_transition;
                ui.add(
                    egui::DragValue::new(&mut clock)
                        .range(1..=100_000)
                        .speed(1.0)
                        .prefix("clock: ")
                        .suffix(" steps"),
                );
                if clock != shared.sim.steps_per_clock_transition {
                    shared.sim.steps_per_clock_transition = clock;
                    s.project.description.prefs_sim_steps_per_clock_tick = clock;
                }
                ui.label(RichText::new(format!("{:.0} steps/s", shared.measured_sps)).weak());
            });
        });
    });
}

/// Bottom bar: menu button and starred chips and collections.
pub fn bottom_bar(s: &mut Session, ui: &mut Ui) {
    egui::Panel::bottom("bottom_bar")
        .exact_size(40.0)
        .frame(egui::Frame::NONE.fill(theme::PANEL).inner_margin(6))
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.menu_button(RichText::new("MENU").strong(), |ui| {
                    menu_items(s, ui);
                });
                let field = ui.add(
                    egui::TextEdit::singleline(&mut s.menus.search)
                        .hint_text("find chip\u{2026}")
                        .desired_width(130.0),
                );
                chip_search(s, ui, &field);
                ui.separator();
                // The mouse wheel over the bar scrolls it sideways.
                if ui.rect_contains_pointer(ui.max_rect()) {
                    ui.input_mut(|i| {
                        if i.smooth_scroll_delta.x == 0.0 {
                            i.smooth_scroll_delta = egui::vec2(i.smooth_scroll_delta.y, 0.0);
                        }
                    });
                }
                egui::ScrollArea::horizontal().id_salt("starred").show(ui, |ui| {
                    ui.horizontal(|ui| starred_items(s, ui));
                });
            });
        });
}

fn starred_items(s: &mut Session, ui: &mut Ui) {
    {
        {
            let starred = s.project.description.starred_list.clone();
            for item in starred {
                if item.is_collection {
                    let chips = s
                        .project
                        .description
                        .chip_collections
                        .iter()
                        .find(|c| c.name == item.name)
                        .map(|c| c.chips.clone())
                        .unwrap_or_default();
                    ui.menu_button(format!("\u{25b4} {}", item.name), |ui| {
                        if chips.is_empty() {
                            ui.label(RichText::new("(empty)").weak());
                        }
                        for c in chips {
                            if ui.button(&c).clicked() {
                                start_placing(s, &c);
                                ui.close();
                            }
                        }
                    });
                } else if ui.button(&item.name).clicked() {
                    start_placing(s, &item.name);
                }
            }
        }
    }
}

/// Lists library chips whose name contains the search text, above the field.
/// Clicking one (or Enter for the first) starts placing it.
fn chip_search(s: &mut Session, ui: &Ui, field: &egui::Response) {
    if field.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        s.menus.search.clear();
    }
    let query = s.menus.search.trim().to_uppercase();
    if query.is_empty() {
        return;
    }
    let mut matches: Vec<String> = s
        .project
        .library
        .iter()
        .filter(|c| !c.chip_type.is_bus_terminus() && c.name.to_uppercase().contains(&query))
        .map(|c| c.name.clone())
        .collect();
    // Names that start with the text first, then alphabetical.
    matches.sort_by_key(|n| (!n.to_uppercase().starts_with(&query), n.clone()));
    let total = matches.len();
    matches.truncate(15);
    if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        if let Some(first) = matches.first().cloned() {
            start_placing(s, &first);
        }
        s.menus.search.clear();
        return;
    }
    let mut chosen = None;
    egui::Area::new(egui::Id::unique("chip_search_results"))
        .order(egui::Order::Foreground)
        .fixed_pos(field.rect.left_top())
        .pivot(Align2::LEFT_BOTTOM)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(220.0);
                if matches.is_empty() {
                    ui.label(RichText::new("no chip matches").weak());
                }
                for n in &matches {
                    if ui.button(n).clicked() {
                        chosen = Some(n.clone());
                    }
                }
                if total > matches.len() {
                    ui.label(
                        RichText::new(format!("\u{2026} {} more; type more letters", total - matches.len())).weak(),
                    );
                }
            });
        });
    if let Some(n) = chosen {
        start_placing(s, &n);
        s.menus.search.clear();
    }
}

fn menu_items(s: &mut Session, ui: &mut Ui) {
    if ui.button("New Chip").clicked() {
        if s.editor.dirty {
            s.menus.confirm_new = true
        } else {
            new_chip(s)
        }
        ui.close();
    }
    if ui.button("Save Chip  (Ctrl+S)").clicked() {
        s.menus.open_save(&s.editor, &s.project.library);
        ui.close();
    }
    if ui.button("Library").clicked() {
        s.menus.library = Some(LibraryDialog::default());
        ui.close();
    }
    if ui.button("Import .dtl…").clicked() {
        ui.close();
        crate::circuits::import_files(s);
    }
    if ui.button("Export Chip as .dtl").clicked() {
        crate::circuits::export_current(s);
        ui.close();
    }
    if ui.button("Open Circuits Folder").clicked() {
        crate::circuits::open_folder(s);
        ui.close();
    }
    if ui.button("Organize Bottom Bar").clicked() {
        match s.project.organize_by_circuit_files() {
            Ok(groups) if groups.is_empty() => s.notify("Nothing to group: no .dtl files in Circuits"),
            Ok(groups) => s.notify(format!("Grouped by file: {}", groups.join(", "))),
            Err(e) => s.notify(format!("Could not organize: {e}")),
        }
        ui.close();
    }
    if ui.button("Preferences").clicked() {
        s.menus.prefs = true;
        ui.close();
    }
    ui.separator();
    if ui.button("Main Menu").clicked() {
        if s.editor.dirty {
            s.menus.confirm_quit = true
        } else {
            quit(s)
        }
        ui.close();
    }
}

fn new_chip(s: &mut Session) {
    s.open_chip(editor::new_chip(), None);
}

fn quit(s: &mut Session) {
    s.save_settings();
    s.quit_to_menu = true;
}

// ------------------------------------------------------------------------
// Dialogs
// ------------------------------------------------------------------------

fn window(title: &str) -> egui::Window<'_> {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
}

/// Shows whichever dialogs are open.
pub fn dialogs(s: &mut Session, ctx: &Context) {
    if s.menus.pause {
        let mut open = true;
        window("MENU").open(&mut open).show(ctx, |ui| {
            ui.set_min_width(220.0);
            ui.vertical_centered_justified(|ui| {
                if ui.button("Resume").clicked() {
                    s.menus.pause = false;
                }
                menu_items(s, ui);
            });
        });
        if !open || s.menus.save.is_some() || s.menus.library.is_some() || s.menus.prefs {
            s.menus.pause = false;
        }
    }
    confirm(s, ctx);
    save_dialog(s, ctx);
    library_dialog(s, ctx);
    prefs_dialog(s, ctx);
    rom_dialog(s, ctx);
    circuit_errors_dialog(s, ctx);
}

fn circuit_errors_dialog(s: &mut Session, ctx: &Context) {
    if s.circuit_errors.is_empty() {
        return;
    }
    let mut open = true;
    egui::Window::new("CIRCUIT FILE ERRORS")
        .open(&mut open)
        .collapsible(false)
        .default_width(560.0)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label("These .dtl files in the Circuits folder were not imported. Fix them and save; they are re-read automatically.");
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for e in &s.circuit_errors {
                    ui.label(RichText::new(e).monospace().color(Color32::from_rgb(240, 150, 130)));
                }
            });
        });
    if !open {
        s.circuit_errors.clear();
    }
}

fn confirm(s: &mut Session, ctx: &Context) {
    for which in [0, 1] {
        let flag = if which == 0 {
            s.menus.confirm_new
        } else {
            s.menus.confirm_quit
        };
        if !flag {
            continue;
        }
        window("Unsaved changes").show(ctx, |ui| {
            ui.label("The current chip has unsaved changes. Discard them?");
            ui.horizontal(|ui| {
                if ui.button("Discard").clicked() {
                    s.menus.confirm_new = false;
                    s.menus.confirm_quit = false;
                    if which == 0 { new_chip(s) } else { quit(s) }
                }
                if ui.button("Cancel").clicked() {
                    s.menus.confirm_new = false;
                    s.menus.confirm_quit = false;
                }
            });
        });
    }
}

fn save_dialog(s: &mut Session, ctx: &Context) {
    let Some(mut d) = s.menus.save.take() else { return };
    let mut keep = true;
    window("SAVE CHIP").show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("Name");
            let r = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(220.0));
            if r.changed() {
                d.name = d.name.to_uppercase();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Colour");
            ui.color_edit_button_rgb(&mut d.colour);
        });
        if !d.displays.is_empty() {
            ui.label("Show on chip:");
            for (_, name, on) in &mut d.displays {
                ui.checkbox(on, name.as_str());
            }
        }
        if let Some(e) = &d.error {
            ui.colored_label(Color32::from_rgb(240, 110, 100), e);
        }
        ui.horizontal(|ui| {
            if ui.button("Save").clicked() {
                match do_save(s, &d) {
                    Ok(()) => keep = false,
                    Err(e) => d.error = Some(e),
                }
            }
            if ui.button("Cancel").clicked() {
                keep = false;
            }
        });
    });
    if keep {
        s.menus.save = Some(d);
    }
}

fn do_save(s: &mut Session, d: &SaveDialog) -> Result<(), String> {
    let name = d.name.trim().to_string();
    let old = s.editor.saved_name.clone();
    validate_chip_name(&name, &s.project.library, old.as_deref())?;
    if let Some(old) = &old
        && !old.eq_ignore_ascii_case(&name)
    {
        s.project.rename_chip(old, &name).map_err(|e| e.to_string())?;
    }
    let displays: Vec<i32> = d.displays.iter().filter(|x| x.2).map(|x| x.0).collect();
    let colour = dtl_core::Colour::rgb(d.colour[0], d.colour[1], d.colour[2]);
    let desc = s
        .editor
        .finished_description(&name, colour, &displays, &s.project.library);
    s.project.save_chip(desc.clone()).map_err(|e| e.to_string())?;
    s.editor.chip = desc;
    s.editor.saved_name = Some(name.clone());
    s.editor.dirty = false;
    s.notify(format!("Saved {name}"));
    Ok(())
}

fn library_dialog(s: &mut Session, ctx: &Context) {
    let Some(mut d) = s.menus.library.take() else { return };
    let mut open = true;
    egui::Window::new("LIBRARY")
        .open(&mut open)
        .collapsible(false)
        .default_size([560.0, 420.0])
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.columns(2, |cols| {
                egui::ScrollArea::vertical()
                    .id_salt("lib_list")
                    .max_height(380.0)
                    .show(&mut cols[0], |ui| {
                        let collections = s.project.description.chip_collections.clone();
                        for c in collections {
                            egui::CollapsingHeader::new(&c.name)
                                .default_open(c.name == dtl_core::project::USER_COLLECTION)
                                .show(ui, |ui| {
                                    for chip in &c.chips {
                                        let selected = d.selected.as_deref() == Some(chip.as_str());
                                        if ui.selectable_label(selected, chip).clicked() {
                                            d.selected = Some(chip.clone());
                                            d.rename = chip.clone();
                                            d.confirm_delete = false;
                                            d.error = None;
                                        }
                                    }
                                });
                        }
                    });
                let ui = &mut cols[1];
                let Some(sel) = d.selected.clone() else {
                    ui.label(RichText::new("Select a chip").weak());
                    return;
                };
                let lib = s.project.library.clone();
                let Some(desc) = lib.get(&sel) else { return };
                ui.heading(&desc.name);
                let builtin = desc.chip_type != ChipType::Custom;
                ui.label(if builtin { "Built-in chip" } else { "Custom chip" });
                ui.label(format!(
                    "{} inputs, {} outputs",
                    desc.input_pins.len(),
                    desc.output_pins.len()
                ));
                if !builtin {
                    let users = lib
                        .iter()
                        .filter(|c| c.sub_chips.iter().any(|x| x.name.eq_ignore_ascii_case(&sel)))
                        .count();
                    ui.label(format!("Used by {users} chip(s)"));
                }
                ui.add_space(8.0);
                if ui.button("Place").clicked() {
                    start_placing(s, &sel);
                    d.selected = None;
                    s.menus.library = None;
                    return;
                }
                let starred = s
                    .project
                    .description
                    .starred_list
                    .iter()
                    .any(|i| !i.is_collection && i.name.eq_ignore_ascii_case(&sel));
                if ui
                    .button(if starred {
                        "Remove from bottom bar"
                    } else {
                        "Add to bottom bar"
                    })
                    .clicked()
                {
                    let list = &mut s.project.description.starred_list;
                    if starred {
                        list.retain(|i| i.is_collection || !i.name.eq_ignore_ascii_case(&sel));
                    } else {
                        list.push(StarredItem {
                            name: desc.name.clone(),
                            is_collection: false,
                        });
                    }
                    s.save_settings();
                }
                if builtin {
                    return;
                }
                if ui.button("Edit").clicked() {
                    if s.editor.dirty {
                        d.error = Some("Save or discard the current chip first".into());
                    } else {
                        let c = desc.clone();
                        s.open_chip(c, Some(sel.clone()));
                        open_close(&mut d);
                        s.menus.library = None;
                        return;
                    }
                }
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.rename).desired_width(150.0));
                    if ui.button("Rename").clicked() {
                        let new = d.rename.trim().to_uppercase();
                        match s.project.rename_chip(&sel, &new) {
                            Ok(()) => {
                                if s.editor
                                    .saved_name
                                    .as_deref()
                                    .is_some_and(|n| n.eq_ignore_ascii_case(&sel))
                                {
                                    s.editor.saved_name = Some(new.clone());
                                }
                                rename_in_editor(&mut s.editor, &sel, &new);
                                d.selected = Some(new);
                                d.error = None;
                            }
                            Err(e) => d.error = Some(e.to_string()),
                        }
                    }
                });
                if d.confirm_delete {
                    ui.label("Delete this chip and remove it from every chip that uses it?");
                    ui.horizontal(|ui| {
                        if ui.button("Delete").clicked() {
                            match s.project.delete_chip(&sel) {
                                Ok(()) => {
                                    if s.editor
                                        .saved_name
                                        .as_deref()
                                        .is_some_and(|n| n.eq_ignore_ascii_case(&sel))
                                    {
                                        s.open_chip(editor::new_chip(), None);
                                    } else {
                                        let gone: Vec<Element> = s
                                            .editor
                                            .chip
                                            .sub_chips
                                            .iter()
                                            .filter(|c| c.name.eq_ignore_ascii_case(&sel))
                                            .map(|c| Element::SubChip(c.id))
                                            .collect();
                                        s.editor.delete(&gone);
                                        s.rebuild_sim();
                                    }
                                    d.selected = None;
                                }
                                Err(e) => d.error = Some(e.to_string()),
                            }
                            d.confirm_delete = false;
                        }
                        if ui.button("Cancel").clicked() {
                            d.confirm_delete = false;
                        }
                    });
                } else if ui.button("Delete").clicked() {
                    d.confirm_delete = true;
                }
                if let Some(e) = &d.error {
                    ui.colored_label(Color32::from_rgb(240, 110, 100), e);
                }
            });
        });
    if open
        && s.menus.library.is_none()
        && !matches!(s.canvas.mode, Mode::Placing(_))
        && d.selected.is_some() | d.selected.is_none()
    {
        s.menus.library = Some(d);
    }
}

fn open_close(d: &mut LibraryDialog) {
    d.selected = None;
}

fn rename_in_editor(ed: &mut Editor, old: &str, new: &str) {
    for c in &mut ed.chip.sub_chips {
        if c.name.eq_ignore_ascii_case(old) {
            c.name = new.to_string();
        }
    }
}

fn prefs_dialog(s: &mut Session, ctx: &Context) {
    if !s.menus.prefs {
        return;
    }
    let mut open = true;
    let mut changed = false;
    window("PREFERENCES").open(&mut open).show(ctx, |ui| {
        let d = &mut s.project.description;
        let modes = ["Always", "On hover", "Never"];
        egui::Grid::new("prefs")
            .num_columns(2)
            .spacing([16.0, 8.0])
            .show(ui, |ui| {
                for (label, value) in [
                    ("Main pin names", &mut d.prefs_main_pin_names_display_mode),
                    ("Chip pin names", &mut d.prefs_chip_pin_names_display_mode),
                ] {
                    ui.label(label);
                    egui::ComboBox::from_id_salt(label)
                        .selected_text(modes[(*value as usize).min(2)])
                        .show_ui(ui, |ui| {
                            for (i, m) in modes.iter().enumerate() {
                                changed |= ui.selectable_value(value, i as u8, *m).changed();
                            }
                        });
                    ui.end_row();
                }
                let toggles = [
                    ("Grid", &mut d.prefs_grid_display_mode, ["Off", "On"]),
                    ("Snap to grid", &mut d.prefs_snapping, ["While holding Ctrl", "Always"]),
                    (
                        "Straight wires",
                        &mut d.prefs_straight_wires,
                        ["While holding Shift", "Always"],
                    ),
                ];
                for (label, value, names) in toggles {
                    ui.label(label);
                    egui::ComboBox::from_id_salt(label)
                        .selected_text(names[(*value as usize).min(1)])
                        .show_ui(ui, |ui| {
                            for (i, m) in names.iter().enumerate() {
                                changed |= ui.selectable_value(value, i as u8, *m).changed();
                            }
                        });
                    ui.end_row();
                }
            });
    });
    if changed {
        s.save_settings();
    }
    if !open {
        s.menus.prefs = false;
        s.save_settings();
    }
}

fn word_text(word: u32, as_trits: bool) -> String {
    let st = PinState::from_word(word);
    if as_trits {
        st.to_trit_string(12)
    } else {
        st.value(12).to_string()
    }
}

fn parse_word(s: &str, as_trits: bool) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() {
        return Some(0);
    }
    if as_trits {
        if s.len() > 12 {
            return None;
        }
        let mut st = PinState::ZERO;
        for (i, c) in s.chars().rev().enumerate() {
            let t = match c {
                '+' | '1' => dtl_core::Trit::Pos,
                '0' => dtl_core::Trit::Zero,
                '-' | 'T' | 't' => dtl_core::Trit::Neg,
                _ => return None,
            };
            st = st.with_trit(i as u32, t);
        }
        Some(st.to_word())
    } else {
        let v: i32 = s.parse().ok()?;
        (-ROM_MAX..=ROM_MAX)
            .contains(&v)
            .then(|| PinState::from_value(v, 12).to_word())
    }
}

fn rom_dialog(s: &mut Session, ctx: &Context) {
    let Some(mut d) = s.menus.rom.take() else { return };
    let mut keep = true;
    egui::Window::new("ROM CONTENTS")
        .collapsible(false)
        .default_size([360.0, 520.0])
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label("729 words of 12 trits. Enter balanced decimal values, or trits (+ 0 -).");
            let mut as_trits = d.as_trits;
            ui.checkbox(&mut as_trits, "Edit as trits");
            if as_trits != d.as_trits {
                for row in &mut d.rows {
                    if let Some(w) = parse_word(row, d.as_trits) {
                        *row = word_text(w, as_trits);
                    }
                }
                d.as_trits = as_trits;
            }
            let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
            egui::ScrollArea::vertical()
                .max_height(400.0)
                .show_rows(ui, row_h, ADDRESS_SPACE, |ui, range| {
                    for i in range {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{i:>3} ({:>4})", i as i32 - 364)).monospace());
                            if let Some(row) = d.rows.get_mut(i) {
                                ui.add(
                                    egui::TextEdit::singleline(row)
                                        .desired_width(150.0)
                                        .font(egui::TextStyle::Monospace),
                                );
                            }
                        });
                    }
                });
            if let Some(e) = &d.error {
                ui.colored_label(Color32::from_rgb(240, 110, 100), e);
            }
            ui.horizontal(|ui| {
                if ui.button("Apply").clicked() {
                    let mut words = Vec::with_capacity(ADDRESS_SPACE);
                    let mut bad = None;
                    for (i, r) in d.rows.iter().enumerate() {
                        match parse_word(r, d.as_trits) {
                            Some(w) => words.push(w),
                            None => {
                                bad = Some(i);
                                break;
                            }
                        }
                    }
                    match bad {
                        Some(i) => d.error = Some(format!("Row {i} is not a valid 12-trit value")),
                        None => {
                            s.editor.checkpoint();
                            if let Some(c) = s.editor.chip.sub_chips.iter_mut().find(|c| c.id == d.id) {
                                c.internal_data = Some(words.clone());
                            }
                            s.runner.lock().sim.set_internal_data(d.id, &words);
                            keep = false;
                        }
                    }
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
        });
    if keep {
        s.menus.rom = Some(d);
    }
}

// ------------------------------------------------------------------------
// Context menu
// ------------------------------------------------------------------------

/// Context menu for whatever was right-clicked.
pub fn context_menu(s: &mut Session, ui: &mut Ui, target: &mut Option<Hit>) {
    let element = match target {
        Some(Hit::SubChip(id)) => Some(Element::SubChip(*id)),
        Some(Hit::DevPin(id)) | Some(Hit::DevToggle(id, _)) => Some(Element::DevPin(*id)),
        Some(Hit::Pin(p)) => Some(p.owner),
        Some(Hit::Wire(i, _)) => {
            let i = *i;
            if ui.button("Delete wire").clicked() {
                s.delete_wire(i);
                *target = None;
                ui.close();
            }
            None
        }
        None => {
            ui.label(RichText::new("Nothing here").weak());
            None
        }
    };
    match element {
        Some(Element::SubChip(id)) => subchip_menu(s, ui, id, target),
        Some(Element::DevPin(id)) => dev_pin_menu(s, ui, id, target),
        None => {}
    }
}

fn subchip_menu(s: &mut Session, ui: &mut Ui, id: i32, target: &mut Option<Hit>) {
    let Some(sub) = s.editor.subchip(id).cloned() else {
        return;
    };
    let lib = s.project.library.clone();
    let Some(desc) = lib.get(&sub.name) else { return };
    ui.label(RichText::new(&desc.name).strong());
    ui.horizontal(|ui| {
        ui.label("Label");
        let mut label = sub.label.clone();
        if ui
            .add(egui::TextEdit::singleline(&mut label).desired_width(120.0))
            .changed()
            && let Some(c) = s.editor.chip.sub_chips.iter_mut().find(|c| c.id == id)
        {
            c.label = label;
            s.editor.dirty = true;
        }
    });
    match desc.chip_type {
        ChipType::Rom729x12 => {
            if ui.button("Edit contents...").clicked() {
                let words = sub.internal_data.clone().unwrap_or_else(|| vec![0; ADDRESS_SPACE]);
                let rows = (0..ADDRESS_SPACE)
                    .map(|i| word_text(words.get(i).copied().unwrap_or(0), false))
                    .collect();
                s.menus.rom = Some(RomDialog {
                    id,
                    rows,
                    as_trits: false,
                    error: None,
                });
                ui.close();
            }
        }
        ChipType::Key => {
            ui.horizontal(|ui| {
                ui.label("Key");
                let current = sub
                    .internal_data
                    .as_ref()
                    .and_then(|d| d.first())
                    .and_then(|&k| char::from_u32(k))
                    .unwrap_or('K');
                let mut text = current.to_string();
                if ui
                    .add(egui::TextEdit::singleline(&mut text).desired_width(30.0))
                    .changed()
                    && let Some(c) = text.chars().rev().find(|c| c.is_ascii_alphanumeric())
                {
                    let data = vec![u32::from(c.to_ascii_uppercase())];
                    set_data(s, id, data);
                }
            });
        }
        ChipType::Pulse => {
            let mut width = sub
                .internal_data
                .as_ref()
                .and_then(|d| d.first())
                .copied()
                .unwrap_or(50);
            ui.horizontal(|ui| {
                ui.label("Pulse width");
                if ui
                    .add(egui::DragValue::new(&mut width).range(1..=10_000).suffix(" steps"))
                    .changed()
                {
                    let mut data = sub.internal_data.clone().unwrap_or_else(|| vec![0; 3]);
                    if let Some(first) = data.first_mut() {
                        *first = width;
                    }
                    set_data(s, id, data);
                }
            });
        }
        ChipType::Custom if ui.button("Edit this chip").clicked() => {
            if s.editor.dirty {
                s.notify("Save or discard the current chip first");
            } else {
                s.open_chip(desc.clone(), Some(desc.name.clone()));
            }
            ui.close();
        }
        _ => {}
    }
    if !desc.output_pins.is_empty() && !desc.chip_type.is_bus() {
        ui.menu_button("Output colour", |ui| {
            for c in PinColour::ALL {
                if colour_button(ui, c).clicked() {
                    if let Some(sc) = s.editor.chip.sub_chips.iter_mut().find(|x| x.id == id) {
                        sc.output_pin_colour_info = desc
                            .output_pins
                            .iter()
                            .map(|p| dtl_core::OutputPinColourInfo {
                                pin_colour: c,
                                pin_id: p.id,
                            })
                            .collect();
                    }
                    s.editor.dirty = true;
                    ui.close();
                }
            }
        });
    }
    ui.horizontal(|ui| {
        ui.label("Rotate");
        for (label, clockwise) in [("\u{21bb} R", true), ("\u{21ba} Shift+R", false)] {
            if ui.button(label).clicked() {
                s.editor.selection = vec![Element::SubChip(id)];
                s.editor.rotate_selection(clockwise);
            }
        }
    });
    ui.separator();
    if ui.button("Delete").clicked() {
        s.editor.selection = vec![Element::SubChip(id)];
        s.delete_selection();
        *target = None;
        ui.close();
    }
}

fn set_data(s: &mut Session, id: i32, data: Vec<u32>) {
    s.editor.checkpoint();
    if let Some(c) = s.editor.chip.sub_chips.iter_mut().find(|c| c.id == id) {
        c.internal_data = Some(data.clone());
    }
    s.runner.lock().sim.set_internal_data(id, &data);
}

fn colour_button(ui: &mut Ui, c: PinColour) -> egui::Response {
    use dtl_core::Trit;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    let swatches: &[Trit] = if c == PinColour::Ternary {
        // One swatch per value: +1, 0, -1.
        &[Trit::Pos, Trit::Zero, Trit::Neg]
    } else {
        &[Trit::Pos]
    };
    for &t in swatches {
        job.append(
            "\u{25a0}",
            0.0,
            egui::TextFormat::simple(font.clone(), theme::trit(c, Some(t))),
        );
    }
    job.append(
        &format!(" {c:?}"),
        0.0,
        egui::TextFormat::simple(font, ui.visuals().text_color()),
    );
    ui.add(egui::Button::new(job))
}

fn dev_pin_menu(s: &mut Session, ui: &mut Ui, id: i32, target: &mut Option<Hit>) {
    let Some((pin, is_input)) = s.editor.dev_pin(id).map(|(p, i)| (p.clone(), i)) else {
        return;
    };
    ui.label(RichText::new(if is_input { "INPUT PIN" } else { "OUTPUT PIN" }).strong());
    ui.horizontal(|ui| {
        ui.label("Name");
        let mut name = pin.name.clone();
        if ui
            .add(egui::TextEdit::singleline(&mut name).desired_width(120.0))
            .changed()
            && let Some(p) = s.editor.dev_pin_mut(id)
        {
            p.name = name.to_uppercase();
            s.editor.dirty = true;
        }
    });
    ui.menu_button("Colour", |ui| {
        for c in PinColour::ALL {
            if colour_button(ui, c).clicked() {
                if let Some(p) = s.editor.dev_pin_mut(id) {
                    p.colour = c;
                }
                s.editor.dirty = true;
                ui.close();
            }
        }
    });
    ui.menu_button("Value display", |ui| {
        for m in PinValueDisplayMode::ALL {
            let label = match m {
                PinValueDisplayMode::Off => "Off",
                PinValueDisplayMode::Decimal => "Balanced decimal",
                PinValueDisplayMode::Unsigned => "Unsigned",
                PinValueDisplayMode::Trits => "Trits",
            };
            if ui.selectable_label(pin.value_display_mode == m, label).clicked() {
                if let Some(p) = s.editor.dev_pin_mut(id) {
                    p.value_display_mode = m;
                }
                s.editor.dirty = true;
                ui.close();
            }
        }
    });
    ui.separator();
    if ui.button("Delete").clicked() {
        s.editor.selection = vec![Element::DevPin(id)];
        s.delete_selection();
        *target = None;
        ui.close();
    }
}
