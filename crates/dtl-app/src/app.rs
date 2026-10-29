//! Screens and the editing session that ties the editor to the simulator.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use dtl_core::builtins;
use dtl_core::project::Project;
use dtl_core::{ChipDescription, PinAddress, PinState, Simulator, Trit, TritCount};
use egui::{Align, Color32, Layout, RichText, Vec2, vec2};

use crate::canvas::{self, Canvas};
use crate::editor::{self, Editor, Element};
use crate::menus::{self, Menus};
use crate::sim_runner::SimRunner;
use crate::theme;

/// Where projects are stored.
pub fn projects_dir() -> PathBuf {
    dtl_core::project::default_projects_dir()
}

fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
}

/// An open project with a chip being edited.
pub struct Session {
    /// Project and library.
    pub project: Project,
    /// Chip being edited.
    pub editor: Editor,
    /// Canvas view and interaction.
    pub canvas: Canvas,
    /// Simulation thread.
    pub runner: SimRunner,
    /// Player-set values of the input dev pins.
    pub inputs: HashMap<i32, PinState>,
    /// Open menus and dialogs.
    pub menus: Menus,
    /// Message shown briefly at the top of the canvas.
    pub toast: Option<(String, Instant)>,
    /// Request to leave to the main menu.
    pub quit_to_menu: bool,
    /// Watcher of the project's Circuits folder.
    pub circuits: crate::circuits::Watcher,
    /// Errors from the last import of `.dtl` files.
    pub circuit_errors: Vec<String>,
}

impl Session {
    /// Opens a project with an empty chip.
    pub fn new(project: Project) -> Session {
        let chip = editor::new_chip();
        let lib = &project.library;
        let sim = Simulator::build(&chip, lib, seed()).unwrap_or_else(|_| empty_sim(lib));
        let d = &project.description;
        let mut runner_sim = sim;
        runner_sim.steps_per_clock_transition = d.prefs_sim_steps_per_clock_tick;
        let runner = SimRunner::start(runner_sim, d.prefs_sim_target_steps_per_second, d.prefs_sim_paused);
        let circuits = crate::circuits::Watcher::new(project.dir());
        Session {
            project,
            editor: Editor::new(chip, None),
            canvas: Canvas::default(),
            runner,
            inputs: HashMap::new(),
            menus: Menus::default(),
            toast: None,
            quit_to_menu: false,
            circuits,
            circuit_errors: Vec::new(),
        }
    }

    /// Shows a short message.
    pub fn notify(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    /// Rebuilds the simulation from the edited chip (after undo, opening a chip...).
    pub fn rebuild_sim(&mut self) {
        let lib = &self.project.library;
        let mut sim = match Simulator::build(&self.editor.chip, lib, seed()) {
            Ok(s) => s,
            Err(e) => {
                let msg = format!("Cannot simulate: {e}");
                self.notify(msg);
                empty_sim(&self.project.library)
            }
        };
        sim.steps_per_clock_transition = self.project.description.prefs_sim_steps_per_clock_tick;
        self.inputs
            .retain(|id, _| self.editor.chip.input_pins.iter().any(|p| p.id == *id));
        for p in &self.editor.chip.input_pins {
            let state = *self.inputs.entry(p.id).or_insert(PinState::ZERO);
            sim.set_dev_input(p.id, state);
        }
        self.runner.lock().sim = sim;
        self.canvas.held_button = None;
        self.canvas.buttons.clear();
    }

    /// Starts editing `chip` (`saved` is its library name).
    pub fn open_chip(&mut self, chip: ChipDescription, saved: Option<String>) {
        self.editor = Editor::new(chip, saved);
        self.canvas.mode = canvas::Mode::Idle;
        self.inputs.clear();
        self.rebuild_sim();
        self.canvas.fit_pending = true;
    }

    /// Places a chip (or dev pin) from the library. Returns the new id.
    pub fn place(&mut self, name: &str, pos: Vec2, bus_origin: Option<i32>) -> Option<i32> {
        let lib = self.project.library.clone();
        let desc = lib.get(name)?.clone();
        if let Some((is_input, width)) = desc.chip_type.dev_pin() {
            let width = TritCount::try_from(width as u8).ok()?;
            self.editor.checkpoint();
            let id = self.editor.add_dev_pin(is_input, width, pos);
            let mut s = self.runner.lock();
            s.sim.add_dev_pin(id, is_input);
            if is_input {
                s.sim.set_dev_input(id, PinState::ZERO);
                self.inputs.insert(id, PinState::ZERO);
            }
            return Some(id);
        }
        if let Some(editing) = &self.editor.saved_name
            && lib.uses(name, editing)
        {
            self.notify("A chip cannot contain itself");
            return None;
        }
        self.editor.checkpoint();
        let mut data = builtins::default_internal_data(desc.chip_type);
        if let (Some(origin), Some(d)) = (bus_origin, data.as_mut())
            && let Some(first) = d.first_mut()
        {
            *first = origin as u32;
        }
        let id = self.editor.add_subchip(name, pos, data.clone());
        let built = self.runner.lock().sim.add_subchip(&desc, &lib, id, data.as_deref());
        if let Err(e) = built {
            self.notify(format!("Cannot place {name}: {e}"));
            self.editor.undo();
            return None;
        }
        // Link a bus terminus to its origin with the bus wire.
        if let Some(origin) = bus_origin {
            if let Some(o) = self.editor.chip.sub_chips.iter_mut().find(|s| s.id == origin)
                && let Some(d) = o.internal_data.as_mut()
                && let Some(first) = d.first_mut()
            {
                *first = id as u32;
            }
            let pins = self.editor.pins(&lib);
            let src = pins
                .iter()
                .find(|p| p.owner == Element::SubChip(origin) && p.is_source)
                .cloned();
            let dst = pins
                .iter()
                .find(|p| p.owner == Element::SubChip(id) && !p.is_source)
                .cloned();
            if let (Some(a), Some(b)) = (src, dst) {
                self.editor.add_wire(a.address, b.address, vec![a.pos, b.pos], false);
                self.runner.lock().sim.add_connection(a.address, b.address);
            }
        }
        Some(id)
    }

    /// Adds a wire.
    pub fn connect(&mut self, source: PinAddress, target: PinAddress, points: Vec<Vec2>, branch: bool) {
        self.editor.checkpoint();
        self.editor.add_wire(source, target, points, branch);
        self.runner.lock().sim.add_connection(source, target);
    }

    /// Deletes a wire by index.
    pub fn delete_wire(&mut self, index: usize) {
        let Some(w) = self.editor.chip.wires.get(index).cloned() else {
            return;
        };
        self.editor.checkpoint();
        self.editor.chip.wires.remove(index);
        self.runner
            .lock()
            .sim
            .remove_connection(w.source_pin_address, w.target_pin_address);
    }

    /// Deletes the selected elements.
    pub fn delete_selection(&mut self) {
        let sel = self.editor.selection.clone();
        if sel.is_empty() {
            return;
        }
        self.editor.checkpoint();
        // Remove bus partners together.
        let mut all = sel.clone();
        for e in &sel {
            if let Element::SubChip(id) = e
                && let Some(s) = self.editor.subchip(*id)
                && self.project.library.get(&s.name).is_some_and(|d| d.chip_type.is_bus())
                && let Some(&partner) = s.internal_data.as_ref().and_then(|d| d.first())
                && self.editor.subchip(partner as i32).is_some()
            {
                all.push(Element::SubChip(partner as i32));
            }
        }
        self.editor.delete(&all);
        let mut s = self.runner.lock();
        for e in &all {
            match *e {
                Element::SubChip(id) => s.sim.remove_subchip(id),
                Element::DevPin(id) => s.sim.remove_dev_pin(id),
            }
        }
        drop(s);
        for e in &all {
            if let Element::DevPin(id) = e {
                self.inputs.remove(id);
            }
        }
    }

    /// Copies the selected subchips (and the wires between them).
    pub fn duplicate_selection(&mut self) {
        let ids: Vec<i32> = self
            .editor
            .selection
            .iter()
            .filter_map(|e| match e {
                Element::SubChip(id) => Some(*id),
                Element::DevPin(_) => None,
            })
            .collect();
        if ids.is_empty() {
            return;
        }
        let offset = vec2(0.5, -0.5);
        let mut map = HashMap::new();
        let originals: Vec<_> = ids.iter().filter_map(|id| self.editor.subchip(*id).cloned()).collect();
        let lib = self.project.library.clone();
        self.editor.checkpoint();
        for o in &originals {
            let pos = editor::v(o.position) + offset;
            let id = self.editor.add_subchip(&o.name, pos, o.internal_data.clone());
            if let Some(d) = lib.get(&o.name) {
                let _ = self
                    .runner
                    .lock()
                    .sim
                    .add_subchip(d, &lib, id, o.internal_data.as_deref());
            }
            map.insert(o.id, id);
        }
        let wires: Vec<_> = self
            .editor
            .chip
            .wires
            .iter()
            .filter(|w| map.contains_key(&w.source_pin_address.owner) && map.contains_key(&w.target_pin_address.owner))
            .cloned()
            .collect();
        for w in wires {
            let (Some(&a), Some(&b)) = (
                map.get(&w.source_pin_address.owner),
                map.get(&w.target_pin_address.owner),
            ) else {
                continue;
            };
            let src = PinAddress::new(a, w.source_pin_address.pin);
            let dst = PinAddress::new(b, w.target_pin_address.pin);
            let pts = w.points.iter().map(|p| editor::v(*p) + offset).collect();
            self.editor.add_wire(src, dst, pts, false);
            self.runner.lock().sim.add_connection(src, dst);
        }
        self.editor.selection = map.values().map(|id| Element::SubChip(*id)).collect();
    }

    /// Cycles one trit of an input dev pin (backwards with Shift).
    pub fn toggle_input(&mut self, id: i32, trit: u32, backwards: bool) {
        let state = self.inputs.entry(id).or_insert(PinState::ZERO);
        let t = state.trit(trit).unwrap_or(Trit::Zero);
        *state = state.with_trit(trit, if backwards { t.prev() } else { t.next() });
        let st = *state;
        self.runner.lock().sim.set_dev_input(id, st);
    }

    /// Undo.
    pub fn undo(&mut self) {
        if self.editor.undo() {
            self.rebuild_sim();
        }
    }

    /// Redo.
    pub fn redo(&mut self) {
        if self.editor.redo() {
            self.rebuild_sim();
        }
    }

    /// Saves the project settings, reporting failures.
    pub fn save_settings(&mut self) {
        if let Err(e) = self.project.save_description() {
            self.notify(format!("Could not save settings: {e}"));
        }
    }
}

fn empty_sim(_lib: &dtl_core::ChipLibrary) -> Simulator {
    Simulator::empty()
}

/// Main menu state.
#[derive(Default)]
pub struct MainMenu {
    new_name: String,
    error: Option<String>,
    projects: Vec<String>,
    refreshed: bool,
    listed_at: Option<Instant>,
    show_about: bool,
}

/// The whole application.
pub struct DtlApp {
    menu: MainMenu,
    session: Option<Box<Session>>,
    screenshot: Option<crate::demo::Screenshot>,
}

impl DtlApp {
    /// Creates the app and sets the visual style.
    pub fn new(cc: &eframe::CreationContext<'_>) -> DtlApp {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = theme::PANEL;
        visuals.window_fill = Color32::from_rgb(38, 38, 41);
        let _ = dtl_core::project::migrate_legacy_projects(&projects_dir());
        cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
        cc.egui_ctx.set_visuals_of(egui::Theme::Dark, visuals);
        DtlApp {
            menu: MainMenu::default(),
            session: crate::demo::open_from_env()
                .or_else(|| std::env::var_os("DTL_DEMO").and_then(|_| crate::demo::session()))
                .map(Box::new),
            screenshot: crate::demo::Screenshot::from_env(),
        }
    }

    fn main_menu(&mut self, ui: &mut egui::Ui) {
        let dir = projects_dir();
        // Re-read the folder now and then: projects may be created outside the
        // app (by the `dtl` command line or the MCP server).
        let stale = self
            .menu
            .listed_at
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
        if !self.menu.refreshed || stale {
            self.menu.projects = Project::list(&dir);
            self.menu.refreshed = true;
            self.menu.listed_at = Some(Instant::now());
        }
        ui.ctx().request_repaint_after(Duration::from_secs(2));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(theme::BACKGROUND))
            .show(ui, |ui| {
                ui.with_layout(Layout::top_down(Align::Center), |ui| {
                    ui.add_space(ui.available_height() * 0.12);
                    ui.label(
                        RichText::new("DIGITAL TERNARY LOGIC")
                            .size(46.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new("balanced ternary  \u{2212}1 \u{b7} 0 \u{b7} +1")
                            .size(18.0)
                            .color(theme::trit(dtl_core::PinColour::Red, Some(Trit::Pos))),
                    );
                    ui.add_space(30.0);
                    ui.label(RichText::new("NEW PROJECT").size(18.0));
                    ui.horizontal(|ui| {
                        ui.add_space((ui.available_width() - 360.0).max(0.0) / 2.0);
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut self.menu.new_name)
                                .desired_width(260.0)
                                .hint_text("Project name"),
                        );
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if (ui.button("Create").clicked() || enter) && !self.menu.new_name.trim().is_empty() {
                            match Project::create(&dir, self.menu.new_name.trim()) {
                                Ok(p) => self.session = Some(Box::new(Session::new(p))),
                                Err(e) => self.menu.error = Some(e.to_string()),
                            }
                            self.menu.refreshed = false;
                        }
                    });
                    if let Some(e) = &self.menu.error {
                        ui.colored_label(Color32::from_rgb(240, 110, 100), e);
                    }
                    ui.add_space(24.0);
                    ui.label(RichText::new("OPEN PROJECT").size(18.0));
                    if self.menu.projects.is_empty() {
                        ui.label(RichText::new("No projects yet").italics());
                    }
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for name in self.menu.projects.clone() {
                            if ui
                                .add_sized([260.0, 26.0], egui::Button::new(RichText::new(&name).size(16.0)))
                                .clicked()
                            {
                                match Project::load(&dir.join(&name)) {
                                    Ok((p, problems)) => {
                                        let mut s = Session::new(p);
                                        if !problems.is_empty() {
                                            s.notify(format!("Skipped {} unreadable chip(s)", problems.len()));
                                        }
                                        self.session = Some(Box::new(s));
                                    }
                                    Err(e) => self.menu.error = Some(e.to_string()),
                                }
                            }
                        }
                    });
                    ui.add_space(24.0);
                    ui.horizontal(|ui| {
                        ui.add_space((ui.available_width() - 180.0).max(0.0) / 2.0);
                        if ui.button("About").clicked() {
                            self.menu.show_about = !self.menu.show_about;
                        }
                        if ui.button("Quit").clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                    if self.menu.show_about {
                        ui.add_space(10.0);
                        ui.label(
                            "A balanced-ternary port of Sebastian Lague's Digital Logic Sim (MIT).\n\
                             Build everything from MIN, MAX, NEG, PTI and NTI.",
                        );
                    }
                    ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                        ui.label(RichText::new(dir.display().to_string()).small().weak());
                    });
                });
            });
    }
}

impl eframe::App for DtlApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some(shot) = self.screenshot.as_mut() {
            shot.tick(ui.ctx());
        }
        let Some(session) = self.session.as_mut() else {
            self.main_menu(ui);
            return;
        };
        menus::top_bar(session, ui);
        menus::bottom_bar(session, ui);
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            canvas::show(session, ui);
            if let Some((msg, at)) = &session.toast {
                if at.elapsed() < Duration::from_secs(4) {
                    let rect = ui.max_rect();
                    ui.painter().text(
                        rect.center_top() + vec2(0.0, 16.0),
                        egui::Align2::CENTER_TOP,
                        msg,
                        egui::FontId::proportional(16.0),
                        Color32::from_rgb(255, 210, 120),
                    );
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                } else {
                    session.toast = None;
                }
            }
        });
        crate::circuits::poll(session);
        menus::dialogs(session, ui.ctx());
        if session.quit_to_menu {
            self.session = None;
            self.menu.refreshed = false;
        }
    }
}
