//! The circuit canvas: drawing and mouse/keyboard interaction.

use dtl_core::builtins::{ADDRESS_SPACE, DISPLAY_SIDE, GRID, PIN_RADIUS};
use dtl_core::sim::ChipRef;
use dtl_core::{
    ChipDescription, ChipLibrary, ChipType, NameDisplayLocation, PinAddress, PinColour, PinState, PinValueDisplayMode,
    Simulator, Trit, TritCount, WireConnectionType,
};
use egui::{
    Align2, Color32, CornerRadius, FontId, Key, Painter, PointerButton, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    Ui, Vec2, pos2, vec2,
};

use crate::app::Session;
use crate::editor::{self, DevPinGeom, Element, PinGeom, body_rect, dev_pin_geom, snap, v};
use crate::theme;

/// Maps world coordinates (y up) to screen pixels.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    /// World point at the centre of the view.
    pub centre: Vec2,
    /// Pixels per world unit.
    pub zoom: f32,
    /// Screen area of the canvas.
    pub screen: Rect,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            centre: Vec2::ZERO,
            zoom: 90.0,
            screen: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)),
        }
    }
}

impl Camera {
    /// World → screen.
    pub fn to_screen(self, w: Vec2) -> Pos2 {
        let c = self.screen.center();
        pos2(
            c.x + (w.x - self.centre.x) * self.zoom,
            c.y - (w.y - self.centre.y) * self.zoom,
        )
    }

    /// Screen → world.
    pub fn to_world(self, p: Pos2) -> Vec2 {
        let c = self.screen.center();
        vec2(
            (p.x - c.x) / self.zoom + self.centre.x,
            -(p.y - c.y) / self.zoom + self.centre.y,
        )
    }

    /// World rect → screen rect.
    pub fn rect(&self, r: Rect) -> Rect {
        Rect::from_two_pos(
            self.to_screen(vec2(r.min.x, r.min.y)),
            self.to_screen(vec2(r.max.x, r.max.y)),
        )
    }

    /// World length → pixels.
    pub fn len(&self, l: f32) -> f32 {
        l * self.zoom
    }
}

/// What the player is doing on the canvas.
#[derive(Clone, Debug, Default)]
pub enum Mode {
    /// Nothing in progress.
    #[default]
    Idle,
    /// A chip follows the mouse, waiting to be placed.
    Placing(Placing),
    /// A wire is being drawn.
    Wiring(Wiring),
    /// Selected elements follow the mouse.
    Moving {
        /// Elements being moved.
        elements: Vec<Element>,
        /// Anchor element's position minus the mouse at grab time.
        grab: Vec2,
        /// Element whose position is snapped.
        anchor: Element,
        /// Description before the move, for undo.
        before: Box<ChipDescription>,
        /// Whether anything moved.
        moved: bool,
    },
    /// Rubber-band selection.
    BoxSelect {
        /// Corner where the drag started.
        start: Vec2,
    },
}

/// A chip waiting to be placed.
#[derive(Clone, Debug)]
pub struct Placing {
    /// Library name.
    pub name: String,
    /// When placing a bus terminus: the id of its origin.
    pub bus_origin: Option<i32>,
    /// Quarter turns clockwise.
    pub rotation: u8,
}

/// A wire being drawn.
#[derive(Clone, Debug)]
pub struct Wiring {
    /// The pin the wire started from.
    pub start: PinGeom,
    /// Points so far (the first is the start).
    pub points: Vec<Vec2>,
    /// Started from a point on another wire.
    pub branch: bool,
}

/// What is under the mouse.
#[derive(Clone, Debug)]
pub enum Hit {
    /// A pin.
    Pin(PinGeom),
    /// The state display of an input dev pin, and which trit.
    DevToggle(i32, u32),
    /// A dev pin (handle or output display).
    DevPin(i32),
    /// A subchip body.
    SubChip(i32),
    /// A wire, with the nearest point on it.
    Wire(usize, Vec2),
}

/// Canvas state kept between frames.
#[derive(Default)]
pub struct Canvas {
    /// View.
    pub cam: Camera,
    /// Current interaction.
    pub mode: Mode,
    /// Target of the open context menu.
    pub context: Option<Hit>,
    /// Mouse position in the world (last known).
    pub mouse: Vec2,
    /// True if the next frame should centre the view on the chip.
    pub fit_pending: bool,
    /// Button faces drawn last frame (world rect, chip), for clicking.
    pub buttons: Vec<(Rect, ChipRef)>,
    /// The button being held down.
    pub held_button: Option<ChipRef>,
}

fn dist_to_segment(p: Vec2, a: Vec2, b: Vec2) -> (f32, Vec2) {
    let ab = b - a;
    let t = if ab.length_sq() > 0.0 {
        ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let q = a + ab * t;
    ((p - q).length(), q)
}

fn wire_thickness(width: TritCount) -> f32 {
    match width {
        TritCount::T1 => 0.025,
        TritCount::T3 => 0.035,
        TritCount::T6 => 0.045,
    }
}

fn pin_hit(p: &PinGeom, m: Vec2) -> bool {
    let h = (dtl_core::builtins::pin_height(p.width) / 2.0).max(PIN_RADIUS * 1.3);
    let r = PIN_RADIUS * 1.3;
    // Pins on left/right edges are tall; on top/bottom edges, wide.
    let (hx, hy) = if p.dir.x.abs() > 0.5 { (r, h) } else { (h, r) };
    (m.x - p.pos.x).abs() <= hx && (m.y - p.pos.y).abs() <= hy
}

/// How a label next to a pin facing `dir` is anchored.
fn label_anchor(dir: Vec2) -> Align2 {
    if dir.x > 0.5 {
        Align2::LEFT_CENTER
    } else if dir.x < -0.5 {
        Align2::RIGHT_CENTER
    } else if dir.y > 0.5 {
        Align2::CENTER_BOTTOM
    } else {
        Align2::CENTER_TOP
    }
}

/// Which trit of a dev pin display is under `m` (index 0 = least significant).
fn toggle_trit(g: &DevPinGeom, width: TritCount, m: Vec2) -> Option<u32> {
    let w = width.get();
    if w == 1 {
        return ((m - g.centre).length() <= editor::DEV_STATE_RADIUS).then_some(0);
    }
    if !g.display.contains(pos2(m.x, m.y)) {
        return None;
    }
    let col = ((m.x - g.display.min.x) / editor::DEV_SQUARE).floor().clamp(0.0, 2.0) as u32;
    let row = ((g.display.max.y - m.y) / editor::DEV_SQUARE).floor().max(0.0) as u32;
    let k = row * 3 + col;
    (k < w).then(|| w - 1 - k)
}

/// Finds what is under `m`, topmost first.
pub fn hit_test(s: &Session, m: Vec2, pins: &[PinGeom], paths: &[Vec<Vec2>]) -> Option<Hit> {
    let ed = &s.editor;
    // Dev pins: toggles and handles.
    for (p, is_input) in ed
        .chip
        .input_pins
        .iter()
        .map(|p| (p, true))
        .chain(ed.chip.output_pins.iter().map(|p| (p, false)))
    {
        let g = dev_pin_geom(v(p.position), is_input, p.trit_count);
        if is_input && let Some(t) = toggle_trit(&g, p.trit_count, m) {
            return Some(Hit::DevToggle(p.id, t));
        }
        if g.handle.expand(0.03).contains(pos2(m.x, m.y)) || (!is_input && g.display.contains(pos2(m.x, m.y))) {
            return Some(Hit::DevPin(p.id));
        }
    }
    if let Some(p) = pins.iter().find(|p| pin_hit(p, m)) {
        return Some(Hit::Pin(p.clone()));
    }
    for sub in ed.chip.sub_chips.iter().rev() {
        if let Some(desc) = s.project.library.get(&sub.name)
            && body_rect(desc, v(sub.position), sub.rotation).contains(pos2(m.x, m.y))
        {
            return Some(Hit::SubChip(sub.id));
        }
    }
    let tolerance = (6.0 / s.canvas.cam.zoom).max(0.04);
    let mut best: Option<(f32, usize, Vec2)> = None;
    for (i, path) in paths.iter().enumerate() {
        for seg in path.windows(2) {
            let (d, q) = dist_to_segment(m, seg[0], seg[1]);
            if d <= tolerance && best.is_none_or(|b| d < b.0) {
                best = Some((d, i, q));
            }
        }
    }
    best.map(|(_, i, q)| Hit::Wire(i, q))
}

fn straighten(prev: Vec2, p: Vec2) -> Vec2 {
    let d = p - prev;
    if d.x.abs() >= d.y.abs() {
        vec2(p.x, prev.y)
    } else {
        vec2(prev.x, p.y)
    }
}

/// Shows the canvas and handles its input.
pub fn show(s: &mut Session, ui: &mut Ui) {
    let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
    s.canvas.cam.screen = response.rect;
    if s.canvas.fit_pending {
        s.canvas.fit_pending = false;
        fit_view(s);
    }
    painter.rect_filled(response.rect, CornerRadius::ZERO, theme::BACKGROUND);

    // ---- Camera: zoom with the wheel, pan with middle or right drag ----
    let hover = response.hover_pos();
    if let Some(hp) = hover {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
        let factor = (scroll * 0.0018).exp() * pinch;
        if (factor - 1.0).abs() > 1e-4 {
            let before = s.canvas.cam.to_world(hp);
            s.canvas.cam.zoom = (s.canvas.cam.zoom * factor).clamp(8.0, 1200.0);
            let after = s.canvas.cam.to_world(hp);
            s.canvas.cam.centre += before - after;
        }
    }
    if response.dragged_by(PointerButton::Middle) || response.dragged_by(PointerButton::Secondary) {
        let d = response.drag_delta();
        s.canvas.cam.centre -= vec2(d.x, -d.y) / s.canvas.cam.zoom;
    }

    let lib = s.project.library.clone();
    let pins = s.editor.pins(&lib);
    let paths: Vec<Vec<Vec2>> = s
        .editor
        .chip
        .wires
        .iter()
        .map(|w| s.editor.wire_path(w, &pins))
        .collect();
    if let Some(hp) = hover {
        s.canvas.mouse = s.canvas.cam.to_world(hp);
    }
    let m = s.canvas.mouse;
    let hit = hover.and_then(|_| hit_test(s, m, &pins, &paths));
    let (shift, command) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
    let snapping = s.project.description.prefs_snapping == 1 || command;
    let straight = s.project.description.prefs_straight_wires == 1 || shift;

    // ---- Mouse ----
    let (pressed, released) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released()));
    let button = s
        .canvas
        .buttons
        .iter()
        .find(|(r, _)| r.contains(pos2(m.x, m.y)))
        .map(|(_, c)| *c);
    if pressed && hover.is_some() {
        match button {
            // Clicking a button's face presses it (its border still drags the chip).
            Some(b) if matches!(s.canvas.mode, Mode::Idle) && !shift => {
                s.runner.lock().sim.set_button(b, true);
                s.canvas.held_button = Some(b);
            }
            _ => on_press(s, m, hit.clone(), shift, snapping, straight, &paths),
        }
    }
    if released && let Some(b) = s.canvas.held_button.take() {
        s.runner.lock().sim.set_button(b, false);
    }
    if let Mode::Moving {
        elements,
        grab,
        anchor,
        moved,
        ..
    } = &mut s.canvas.mode
        && ui.input(|i| i.pointer.primary_down())
    {
        let target = if snapping { snap(m + *grab) } else { m + *grab };
        if let Some(current) = s.editor.position(*anchor) {
            let delta = target - current;
            if delta.length_sq() > 1e-10 {
                let els = elements.clone();
                s.editor.move_elements(&els, delta);
                *moved = true;
            }
        }
    }
    if released {
        match std::mem::take(&mut s.canvas.mode) {
            Mode::Moving { before, moved, .. } => {
                if moved {
                    s.editor.checkpoint_from(*before);
                }
            }
            Mode::BoxSelect { start } => {
                let r = Rect::from_two_pos(pos2(start.x, start.y), pos2(m.x, m.y));
                let mut found: Vec<Element> = s
                    .editor
                    .chip
                    .sub_chips
                    .iter()
                    .map(|c| Element::SubChip(c.id))
                    .chain(
                        s.editor
                            .chip
                            .input_pins
                            .iter()
                            .chain(&s.editor.chip.output_pins)
                            .map(|p| Element::DevPin(p.id)),
                    )
                    .filter(|e| s.editor.bounds(*e, &lib).is_some_and(|b| b.intersects(r)))
                    .collect();
                if !shift {
                    s.editor.selection.clear();
                }
                found.retain(|e| !s.editor.selection.contains(e));
                s.editor.selection.extend(found);
            }
            other => s.canvas.mode = other,
        }
    }
    if response.secondary_clicked() {
        match s.canvas.mode {
            Mode::Placing(_) | Mode::Wiring(_) => {
                s.canvas.mode = Mode::Idle;
                s.canvas.context = None;
            }
            _ => s.canvas.context = hit.clone(),
        }
    }

    // ---- Keyboard ----
    if !ui.ctx().egui_wants_keyboard_input() {
        handle_keys(s, ui, &hit);
    }

    // ---- Drawing ----
    let sim_guard = s.runner.lock();
    let sim = &sim_guard.sim;
    draw_grid(
        &painter,
        &s.canvas.cam,
        s.project.description.prefs_grid_display_mode == 1,
    );
    let hovered_wire = match &hit {
        Some(Hit::Wire(i, _)) if matches!(s.canvas.mode, Mode::Idle) => Some(*i),
        _ => None,
    };
    draw_wires(&painter, s, sim, &pins, &paths, hovered_wire);
    let buttons = draw_subchips(&painter, s, sim, &lib, &hit);
    draw_dev_pins(&painter, s, sim, &hit);
    drop(sim_guard);
    s.canvas.buttons = buttons;
    draw_mode_overlay(&painter, s, &lib, &pins, m, snapping, straight);
    if let Some(Hit::Pin(p)) = &hit
        && s.project.description.prefs_chip_pin_names_display_mode != 2
    {
        draw_label(
            &painter,
            &s.canvas.cam,
            p.pos + p.dir * 0.15,
            &p.name,
            label_anchor(p.dir),
        );
    }

    // ---- Context menu ----
    let mut context = s.canvas.context.clone();
    response.context_menu(|ui| crate::menus::context_menu(s, ui, &mut context));
    if !response.context_menu_opened() && !response.secondary_clicked() {
        context = None;
    }
    s.canvas.context = context;

    if !s.runner.lock().paused || !matches!(s.canvas.mode, Mode::Idle) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
    }
}

#[allow(clippy::too_many_arguments)]
fn on_press(
    s: &mut Session,
    m: Vec2,
    hit: Option<Hit>,
    shift: bool,
    snapping: bool,
    straight: bool,
    paths: &[Vec<Vec2>],
) {
    s.canvas.context = None;
    let lib = s.project.library.clone();
    match std::mem::take(&mut s.canvas.mode) {
        Mode::Placing(p) => {
            let pos = if snapping { snap(m) } else { m };
            let placed = s.place(&p.name, pos, p.bus_origin);
            if let Some(id) = placed {
                s.editor.set_rotation(id, p.rotation);
            }
            match placed {
                Some(id) if lib.get(&p.name).is_some_and(|d| d.chip_type.is_bus_origin()) => {
                    let terminus = lib
                        .get(&p.name)
                        .and_then(|d| d.chip_type.bus_pair())
                        .map(|t| t.name().to_string());
                    if let Some(t) = terminus {
                        s.canvas.mode = Mode::Placing(Placing {
                            name: t,
                            bus_origin: Some(id),
                            rotation: p.rotation,
                        });
                    }
                }
                Some(_) if shift => {
                    s.canvas.mode = Mode::Placing(Placing {
                        name: p.name,
                        bus_origin: None,
                        rotation: p.rotation,
                    })
                }
                Some(_) => {}
                None => s.canvas.mode = Mode::Placing(p),
            }
        }
        Mode::Wiring(mut w) => {
            if let Some(Hit::Pin(target)) = &hit {
                if target.is_source != w.start.is_source
                    && target.width == w.start.width
                    && target.address != w.start.address
                {
                    let mut points = w.points.clone();
                    points.push(target.pos);
                    let (src, dst) = if w.start.is_source {
                        (&w.start, target)
                    } else {
                        points.reverse();
                        (target, &w.start)
                    };
                    let branch = w.branch && w.start.is_source;
                    s.connect(src.address, dst.address, points, branch);
                    return;
                }
                // Say why the wire cannot end here, instead of ignoring the click.
                if target.address != w.start.address {
                    let why = if target.is_source == w.start.is_source {
                        if target.is_source {
                            "both pins are outputs; connect an output to an input".to_string()
                        } else {
                            "both pins are inputs; connect an output to an input".to_string()
                        }
                    } else {
                        let (a, b) = (w.start.width.get(), target.width.get());
                        format!(
                            "{} has {a} trit(s) but {} has {b}: use an IN-{b} pin, or MERGE/SPLIT chips (e.g. 1-{b}TRIT)",
                            w.start.name, target.name
                        )
                    };
                    s.notify(format!("Cannot connect: {why}"));
                }
                s.canvas.mode = Mode::Wiring(w);
                return;
            }
            let last = w.points.last().copied().unwrap_or(m);
            let mut p = if snapping { snap(m) } else { m };
            if straight {
                p = straighten(last, p);
            }
            w.points.push(p);
            s.canvas.mode = Mode::Wiring(w);
        }
        _ => match hit {
            Some(Hit::DevToggle(id, t)) => s.toggle_input(id, t, shift),
            Some(Hit::Pin(p)) => {
                let start = p.pos;
                s.canvas.mode = Mode::Wiring(Wiring {
                    start: p,
                    points: vec![start],
                    branch: false,
                });
            }
            Some(Hit::Wire(i, q)) => {
                // Branch a new wire off an existing one, from its source.
                let pins = s.editor.pins(&lib);
                let src = s.editor.chip.wires.get(i).map(|w| w.source_pin_address);
                if let Some(start) = src.and_then(|a| pins.into_iter().find(|p| p.address == a)) {
                    let _ = paths;
                    s.canvas.mode = Mode::Wiring(Wiring {
                        start,
                        points: vec![q],
                        branch: true,
                    });
                }
            }
            Some(Hit::DevPin(id)) => start_move(s, Element::DevPin(id), m, shift),
            Some(Hit::SubChip(id)) => start_move(s, Element::SubChip(id), m, shift),
            None => {
                if !shift {
                    s.editor.selection.clear();
                }
                s.canvas.mode = Mode::BoxSelect { start: m };
            }
        },
    }
}

fn start_move(s: &mut Session, e: Element, m: Vec2, shift: bool) {
    if !s.editor.selection.contains(&e) {
        if !shift {
            s.editor.selection.clear();
        }
        s.editor.selection.push(e);
    } else if shift {
        s.editor.selection.retain(|x| *x != e);
        return;
    }
    let anchor_pos = s.editor.position(e).unwrap_or(m);
    s.canvas.mode = Mode::Moving {
        elements: s.editor.selection.clone(),
        grab: anchor_pos - m,
        anchor: e,
        before: Box::new(s.editor.chip.clone()),
        moved: false,
    };
}

fn handle_keys(s: &mut Session, ui: &Ui, hit: &Option<Hit>) {
    let (esc, del, undo, redo, save, dup, events) = ui.input(|i| {
        let cmd = i.modifiers.command;
        (
            i.key_pressed(Key::Escape),
            i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
            cmd && !i.modifiers.shift && i.key_pressed(Key::Z),
            cmd && (i.key_pressed(Key::Y) || (i.modifiers.shift && i.key_pressed(Key::Z))),
            cmd && i.key_pressed(Key::S),
            cmd && i.key_pressed(Key::D),
            i.events.clone(),
        )
    });
    // Keyboard chips: letters and digits pressed without Ctrl.
    for e in &events {
        if let egui::Event::Key {
            key,
            pressed,
            modifiers,
            ..
        } = e
            && !modifiers.command
        {
            let name = key.symbol_or_name();
            if name.len() == 1
                && let Some(c) = name.chars().next()
                && c.is_ascii_alphanumeric()
            {
                s.runner.lock().sim.set_key(c, *pressed);
            }
        }
    }
    // R turns the chip being placed, or the selected chips, a quarter turn
    // clockwise; Shift+R turns them back.
    let (rotate, back) = ui.input(|i| (i.key_pressed(Key::R) && !i.modifiers.command, i.modifiers.shift));
    if rotate {
        if let Mode::Placing(p) = &mut s.canvas.mode {
            p.rotation = (p.rotation + if back { 3 } else { 1 }) % 4;
        } else {
            s.editor.rotate_selection(!back);
        }
    }
    if esc {
        match s.canvas.mode {
            Mode::Idle if s.editor.selection.is_empty() => s.menus.open_pause(),
            Mode::Idle => s.editor.selection.clear(),
            _ => s.canvas.mode = Mode::Idle,
        }
    }
    if del {
        if let Mode::Wiring(w) = &mut s.canvas.mode {
            if w.points.len() > 1 {
                w.points.pop();
            } else {
                s.canvas.mode = Mode::Idle;
            }
        } else if !s.editor.selection.is_empty() {
            s.delete_selection();
        } else if let Some(Hit::Wire(i, _)) = hit {
            s.delete_wire(*i);
        }
    }
    if undo {
        s.undo();
    }
    if redo {
        s.redo();
    }
    if save {
        s.menus.open_save(&s.editor, &s.project.library);
    }
    if dup {
        s.duplicate_selection();
    }
}

/// Centres the view on the chip's contents.
pub fn fit_view(s: &mut Session) {
    let lib = &s.project.library;
    let mut bounds: Option<Rect> = None;
    let elements: Vec<Element> = s
        .editor
        .chip
        .sub_chips
        .iter()
        .map(|c| Element::SubChip(c.id))
        .chain(
            s.editor
                .chip
                .input_pins
                .iter()
                .chain(&s.editor.chip.output_pins)
                .map(|p| Element::DevPin(p.id)),
        )
        .collect();
    for e in elements {
        if let Some(b) = s.editor.bounds(e, lib) {
            bounds = Some(bounds.map_or(b, |x| x.union(b)));
        }
    }
    let cam = &mut s.canvas.cam;
    match bounds {
        Some(b) => {
            cam.centre = vec2(b.center().x, b.center().y);
            let zx = cam.screen.width() / (b.width() + 2.0);
            let zy = cam.screen.height() / (b.height() + 2.0);
            cam.zoom = zx.min(zy).clamp(20.0, 150.0);
        }
        None => {
            cam.centre = Vec2::ZERO;
            cam.zoom = 90.0;
        }
    }
}

// ------------------------------------------------------------------------
// Drawing
// ------------------------------------------------------------------------

fn draw_grid(p: &Painter, cam: &Camera, enabled: bool) {
    if !enabled {
        return;
    }
    let mut step = GRID;
    while cam.len(step) < 7.0 {
        step *= 2.0;
    }
    let min = cam.to_world(cam.screen.left_bottom());
    let max = cam.to_world(cam.screen.right_top());
    let stroke = Stroke::new(1.0, theme::GRID);
    let mut x = (min.x / step).floor() * step;
    while x <= max.x {
        let sx = cam.to_screen(vec2(x, 0.0)).x;
        p.vline(sx, cam.screen.y_range(), stroke);
        x += step;
    }
    let mut y = (min.y / step).floor() * step;
    while y <= max.y {
        let sy = cam.to_screen(vec2(0.0, y)).y;
        p.hline(cam.screen.x_range(), sy, stroke);
        y += step;
    }
}

fn text(p: &Painter, cam: &Camera, pos: Vec2, anchor: Align2, s: &str, size: f32, colour: Color32) {
    let px = cam.len(size);
    if px >= 4.0 {
        p.text(cam.to_screen(pos), anchor, s, FontId::monospace(px), colour);
    }
}

fn draw_label(p: &Painter, cam: &Camera, pos: Vec2, s: &str, anchor: Align2) {
    let px = cam.len(0.2).clamp(9.0, 22.0);
    let galley = p.layout_no_wrap(s.to_string(), FontId::monospace(px), Color32::WHITE);
    let r = anchor
        .anchor_size(cam.to_screen(pos), galley.size())
        .expand2(vec2(4.0, 2.0));
    p.rect_filled(r, CornerRadius::same(2), Color32::from_black_alpha(200));
    p.galley(r.min + vec2(4.0, 2.0), galley, Color32::WHITE);
}

fn source_state(sim: &Simulator, a: PinAddress) -> PinState {
    sim.pin_state(sim.root(), a).unwrap_or(PinState::DISCONNECTED)
}

fn draw_wires(
    p: &Painter,
    s: &Session,
    sim: &Simulator,
    pins: &[PinGeom],
    paths: &[Vec<Vec2>],
    hovered: Option<usize>,
) {
    let cam = &s.canvas.cam;
    for (i, (w, path)) in s.editor.chip.wires.iter().zip(paths).enumerate() {
        let src = pins.iter().find(|p| p.address == w.source_pin_address);
        let (colour, width) = src.map_or((PinColour::Ternary, TritCount::T1), |p| (p.colour, p.width));
        let is_bus = s
            .editor
            .subchip(w.source_pin_address.owner)
            .and_then(|c| s.project.library.get(&c.name))
            .is_some_and(|d| d.chip_type.is_bus_origin());
        let mut thick = wire_thickness(width) * if is_bus { 2.5 } else { 1.0 };
        if hovered == Some(i) {
            thick += 0.012;
        }
        let state = source_state(sim, w.source_pin_address);
        let pts: Vec<Pos2> = path.iter().map(|q| cam.to_screen(*q)).collect();
        let stroke = Stroke::new(cam.len(thick).max(1.2), theme::state(colour, state));
        p.add(Shape::line(pts, stroke));
        if w.connection_type == WireConnectionType::ToWireSource
            && let Some(first) = path.first()
        {
            p.circle_filled(cam.to_screen(*first), cam.len(thick * 1.6), theme::state(colour, state));
        }
    }
}

/// Draws a pin; `dir` is the way it faces (multi-trit pins run along the edge).
fn draw_pin(p: &Painter, cam: &Camera, pos: Vec2, width: TritCount, dir: Vec2, highlight: bool) {
    let col = if highlight { theme::PIN_HIGHLIGHT } else { theme::PIN };
    if width == TritCount::T1 {
        p.circle_filled(cam.to_screen(pos), cam.len(PIN_RADIUS), col);
    } else {
        let h = dtl_core::builtins::pin_height(width);
        let size = if dir.x.abs() > 0.5 {
            vec2(PIN_RADIUS * 2.0, h)
        } else {
            vec2(h, PIN_RADIUS * 2.0)
        };
        let r = Rect::from_center_size(pos2(pos.x, pos.y), size);
        p.rect_filled(
            cam.rect(r),
            CornerRadius::same(cam.len(PIN_RADIUS).min(120.0) as u8),
            col,
        );
    }
}

/// Draws the subchips. Returns the button faces drawn, for clicking.
fn draw_subchips(
    p: &Painter,
    s: &Session,
    sim: &Simulator,
    lib: &ChipLibrary,
    hit: &Option<Hit>,
) -> Vec<(Rect, ChipRef)> {
    let cam = &s.canvas.cam;
    let mut buttons = Vec::new();
    for sub in &s.editor.chip.sub_chips {
        let Some(desc) = lib.get(&sub.name) else { continue };
        let centre = v(sub.position);
        let rect = body_rect(desc, centre, sub.rotation);
        let srect = cam.rect(rect);
        let selected = s.editor.selection.contains(&Element::SubChip(sub.id));
        if selected {
            p.rect_filled(
                cam.rect(rect.expand(0.08)),
                CornerRadius::same(3),
                Color32::from_white_alpha(40),
            );
        }
        let fill = theme::from_desc(desc.colour);
        let outline = theme::darken(fill, 0.7);
        if desc.chip_type.is_bus() {
            p.rect_filled(srect, CornerRadius::same(2), Color32::from_gray(25));
        } else {
            p.rect_filled(srect, CornerRadius::ZERO, outline);
            let inner = srect.shrink(cam.len(0.05 / 2.0).max(1.0));
            p.rect_filled(inner, CornerRadius::ZERO, fill);
        }
        let chip_ref = sim.child(sim.root(), sub.id);
        if !desc.displays.is_empty()
            && let Some(r) = chip_ref
        {
            draw_display(p, cam, sim, r, desc, lib, centre, 1.0, 0, &mut buttons);
        }
        match desc.chip_type {
            ChipType::Key => {
                let c = sub
                    .internal_data
                    .as_ref()
                    .and_then(|d| d.first())
                    .and_then(|&k| char::from_u32(k))
                    .unwrap_or('?');
                text(
                    p,
                    cam,
                    centre,
                    Align2::CENTER_CENTER,
                    &c.to_string(),
                    0.25,
                    Color32::WHITE,
                );
            }
            ChipType::Clock | ChipType::Pulse => {
                text(
                    p,
                    cam,
                    centre,
                    Align2::CENTER_CENTER,
                    desc.name.as_str(),
                    0.16,
                    Color32::WHITE,
                );
            }
            _ => {}
        }
        let name_loc = desc.name_location;
        if name_loc != NameDisplayLocation::Hidden && !matches!(desc.chip_type, ChipType::Clock | ChipType::Pulse) {
            let mut name = desc.name.clone();
            let est = name.chars().count() as f32 * 0.155;
            if est > rect.width() * 0.92
                && let Some(i) = name.find(' ')
            {
                name.replace_range(i..i + 1, "\n");
            }
            let pos = if name_loc == NameDisplayLocation::Top {
                vec2(centre.x, rect.max.y - 0.2)
            } else {
                centre
            };
            // Shrink the font so the longest line fits the body.
            let longest = name.lines().map(|l| l.chars().count()).max().unwrap_or(1).max(1) as f32;
            let size = (rect.width() * 0.88 / (longest * 0.6)).min(0.25);
            text(p, cam, pos, Align2::CENTER_CENTER, &name, size, theme::text_on(fill));
        }
        if !sub.label.is_empty() {
            text(
                p,
                cam,
                vec2(centre.x, rect.max.y + 0.05),
                Align2::CENTER_BOTTOM,
                &sub.label,
                0.18,
                Color32::from_gray(220),
            );
        }
        for (pin, pos, is_input, dir) in editor::subchip_pin_positions(desc, centre, sub.rotation) {
            if is_input && desc.chip_type.is_bus_origin() || (!is_input && desc.chip_type.is_bus_terminus()) {
                continue;
            }
            let highlight = matches!(hit, Some(Hit::Pin(h)) if h.address == PinAddress::new(sub.id, pin.id));
            draw_pin(p, cam, pos, pin.trit_count, dir, highlight);
            if s.project.description.prefs_chip_pin_names_display_mode == 0 {
                text(
                    p,
                    cam,
                    pos + dir * 0.15,
                    label_anchor(dir),
                    &pin.name,
                    0.16,
                    Color32::from_gray(230),
                );
            }
        }
    }
    buttons
}

fn seg_colour(t: Trit) -> Color32 {
    match t {
        Trit::Pos => theme::SEG_POS,
        Trit::Neg => theme::SEG_NEG,
        Trit::Zero => theme::SEG_OFF,
    }
}

/// Draws a chip's display (built-in) or the displays of its subchips (custom).
#[allow(clippy::too_many_arguments)]
pub fn draw_display(
    p: &Painter,
    cam: &Camera,
    sim: &Simulator,
    chip: ChipRef,
    desc: &ChipDescription,
    lib: &ChipLibrary,
    centre: Vec2,
    scale: f32,
    depth: usize,
    buttons: &mut Vec<(Rect, ChipRef)>,
) {
    if depth > 32 {
        return;
    }
    let own: Vec<(i32, PinState)> = sim.own_pins(chip).collect();
    let input = |id: i32| {
        own.iter()
            .find(|(i, _)| *i == id)
            .map_or(PinState::DISCONNECTED, |(_, s)| *s)
    };
    match desc.chip_type {
        ChipType::Custom => {
            for d in &desc.displays {
                let Some(sub) = desc.sub_chips.iter().find(|s| s.id == d.sub_chip_id) else {
                    continue;
                };
                let (Some(sd), Some(child)) = (lib.get(&sub.name), sim.child(chip, d.sub_chip_id)) else {
                    continue;
                };
                let at = centre + v(d.position) * scale;
                draw_display(p, cam, sim, child, sd, lib, at, scale * d.scale, depth + 1, buttons);
                // Name each button or display on the face, so a panel can be read.
                if !sub.label.is_empty()
                    && let Some((w, h)) = dtl_core::builtins::display_size(sd, lib, 0)
                {
                    let (w, h) = (w * scale * d.scale, h * scale * d.scale);
                    // Fit the label within the item's width (plus the gap).
                    let chars = sub.label.chars().count().max(1) as f32;
                    let size = (w * 0.32).min((w + 0.1) / (chars * 0.62)).clamp(0.05, 0.14);
                    text(
                        p,
                        cam,
                        at - vec2(0.0, h / 2.0 + 0.02),
                        Align2::CENTER_TOP,
                        &sub.label.to_uppercase(),
                        size,
                        Color32::from_gray(225),
                    );
                }
            }
        }
        ChipType::SevenSegmentDisplay => {
            let w = desc.displays.first().map_or(1.0, |d| d.scale) * scale;
            let h = w * 1.6;
            let t = w * 0.15;
            let (l, r, top, mid, bot) = (-w / 2.0, w / 2.0, h / 2.0, 0.0, -h / 2.0);
            let horiz = |y: f32| Rect::from_center_size(pos2(centre.x, centre.y + y), vec2(w - t * 1.2, t));
            let vert = |x: f32, y0: f32, y1: f32| {
                Rect::from_center_size(
                    pos2(centre.x + x, centre.y + (y0 + y1) / 2.0),
                    vec2(t, (y0 - y1).abs() - t * 1.2),
                )
            };
            let segments = [
                horiz(top - t / 2.0),
                vert(r - t / 2.0, top, mid),
                vert(r - t / 2.0, mid, bot),
                horiz(bot + t / 2.0),
                vert(l + t / 2.0, mid, bot),
                vert(l + t / 2.0, top, mid),
                horiz(mid),
            ];
            for (i, seg) in segments.iter().enumerate() {
                let c = seg_colour(input(i as i32).first());
                p.rect_filled(cam.rect(*seg), CornerRadius::same(cam.len(t * 0.3).min(100.0) as u8), c);
            }
        }
        ChipType::Button => {
            let w = desc.displays.first().map_or(0.4, |d| d.scale) * scale;
            let held = sim.internal(chip).first().is_some_and(|&v| v == 1);
            let c = cam.to_screen(centre);
            let r = cam.len(w / 2.0);
            p.circle_filled(c, r, Color32::from_gray(15));
            let face = if held {
                theme::SEG_POS
            } else {
                Color32::from_rgb(120, 40, 38)
            };
            p.circle_filled(c, r * if held { 0.78 } else { 0.85 }, face);
            p.circle_stroke(c, r, Stroke::new((r * 0.12).max(1.0), Color32::from_gray(90)));
            buttons.push((Rect::from_center_size(pos2(centre.x, centre.y), Vec2::splat(w)), chip));
        }
        ChipType::DisplayLed => {
            let w = desc.displays.first().map_or(0.4, |d| d.scale) * scale;
            let s = input(0);
            let c = match s.trit(0) {
                None => Color32::from_gray(20),
                Some(t) => seg_colour(t),
            };
            p.circle_filled(cam.to_screen(centre), cam.len(w / 2.0), c);
        }
        ChipType::DisplayDot | ChipType::DisplayRgb => {
            let w = desc.displays.first().map_or(1.0, |d| d.scale) * scale;
            let cell = w / DISPLAY_SIDE as f32;
            let origin = centre + vec2(-w / 2.0, w / 2.0);
            let buffer = sim.internal(chip);
            let rgb = desc.chip_type == ChipType::DisplayRgb;
            p.rect_filled(
                cam.rect(Rect::from_center_size(pos2(centre.x, centre.y), Vec2::splat(w))),
                CornerRadius::ZERO,
                Color32::BLACK,
            );
            for i in 0..ADDRESS_SPACE {
                let word = buffer.get(i).copied().unwrap_or(0);
                let s = PinState::from_word(word);
                let colour = if rgb {
                    let ch = |o: u32| ((s.slice(o, 3).value(3) + 13) as f32 / 26.0 * 255.0) as u8;
                    Color32::from_rgb(ch(0), ch(3), ch(6))
                } else {
                    match s.first() {
                        Trit::Neg => continue,
                        Trit::Zero => Color32::from_gray(110),
                        Trit::Pos => Color32::WHITE,
                    }
                };
                let (x, y) = ((i % DISPLAY_SIDE) as f32, (i / DISPLAY_SIDE) as f32);
                let min = origin + vec2(x * cell, -(y + 1.0) * cell);
                let r = Rect::from_min_size(pos2(min.x, min.y), Vec2::splat(cell));
                p.rect_filled(cam.rect(r).expand(0.3), CornerRadius::ZERO, colour);
            }
        }
        _ => {}
    }
}

fn dev_value_text(state: PinState, width: TritCount, mode: PinValueDisplayMode) -> Option<String> {
    let w = width.get();
    if state.any_disconnected(w) && mode != PinValueDisplayMode::Trits {
        return Some("?".into());
    }
    match mode {
        PinValueDisplayMode::Off => None,
        PinValueDisplayMode::Decimal => Some(state.value(w).to_string()),
        PinValueDisplayMode::Unsigned => Some(state.address(w).to_string()),
        PinValueDisplayMode::Trits => Some(state.to_trit_string(w)),
    }
}

fn draw_dev_pins(p: &Painter, s: &Session, sim: &Simulator, hit: &Option<Hit>) {
    let cam = &s.canvas.cam;
    let names = s.project.description.prefs_main_pin_names_display_mode;
    for (pin, is_input) in s
        .editor
        .chip
        .input_pins
        .iter()
        .map(|p| (p, true))
        .chain(s.editor.chip.output_pins.iter().map(|p| (p, false)))
    {
        let g = dev_pin_geom(v(pin.position), is_input, pin.trit_count);
        let state = sim
            .pin_state(sim.root(), PinAddress::dev_pin(pin.id))
            .unwrap_or(PinState::DISCONNECTED);
        let selected = s.editor.selection.contains(&Element::DevPin(pin.id));
        let hovered_handle = matches!(hit, Some(Hit::DevPin(id)) if *id == pin.id);
        if selected && let Some(b) = s.editor.bounds(Element::DevPin(pin.id), &s.project.library) {
            p.rect_filled(
                cam.rect(b.expand(0.06)),
                CornerRadius::same(3),
                Color32::from_white_alpha(40),
            );
        }
        // Stub from the display to the connection point.
        p.line_segment(
            [cam.to_screen(g.centre), cam.to_screen(g.pin)],
            Stroke::new(
                cam.len(wire_thickness(pin.trit_count)).max(1.2),
                theme::state(pin.colour, state),
            ),
        );
        p.rect_filled(
            cam.rect(g.handle),
            CornerRadius::same(cam.len(0.03) as u8),
            if hovered_handle || selected {
                theme::HANDLE_HIGHLIGHT
            } else {
                theme::HANDLE
            },
        );
        let w = pin.trit_count.get();
        if w == 1 {
            let hovered = matches!(hit, Some(Hit::DevToggle(id, _)) if *id == pin.id);
            let mut c = theme::state(pin.colour, state);
            if hovered && state.trit(0) == Some(Trit::Neg) {
                c = theme::hover(pin.colour);
            }
            p.circle_filled(
                cam.to_screen(g.centre),
                cam.len(editor::DEV_STATE_RADIUS),
                Color32::BLACK,
            );
            p.circle_filled(cam.to_screen(g.centre), cam.len(editor::DEV_STATE_RADIUS - 0.0175), c);
            if let Some(t) = state.trit(0) {
                text(
                    p,
                    cam,
                    g.centre,
                    Align2::CENTER_CENTER,
                    &t.symbol().to_string(),
                    0.2,
                    theme::text_on(c),
                );
            }
        } else {
            p.rect_filled(cam.rect(g.display.expand(0.0175)), CornerRadius::ZERO, Color32::BLACK);
            for k in 0..w {
                let (row, col) = (k / 3, k % 3);
                let idx = w - 1 - k;
                let min = vec2(
                    g.display.min.x + col as f32 * editor::DEV_SQUARE,
                    g.display.max.y - (row + 1) as f32 * editor::DEV_SQUARE,
                );
                let r = Rect::from_min_size(pos2(min.x, min.y), Vec2::splat(editor::DEV_SQUARE)).shrink(0.012);
                let c = theme::trit(pin.colour, state.trit(idx));
                p.rect_filled(cam.rect(r), CornerRadius::ZERO, c);
                if let Some(t) = state.trit(idx) {
                    text(
                        p,
                        cam,
                        vec2(r.center().x, r.center().y),
                        Align2::CENTER_CENTER,
                        &t.symbol().to_string(),
                        0.15,
                        theme::text_on(c),
                    );
                }
            }
        }
        let highlight = matches!(hit, Some(Hit::Pin(h)) if h.address == PinAddress::dev_pin(pin.id));
        let facing = vec2(if is_input { 1.0 } else { -1.0 }, 0.0);
        draw_pin(p, cam, g.pin, pin.trit_count, facing, highlight);
        if let Some(t) = dev_value_text(state, pin.trit_count, pin.value_display_mode) {
            text(
                p,
                cam,
                vec2(g.centre.x, g.display.min.y - 0.06),
                Align2::CENTER_TOP,
                &t,
                0.17,
                Color32::from_gray(225),
            );
        }
        let show_name = names == 0
            || (names == 1 && (hovered_handle || matches!(hit, Some(Hit::DevToggle(id, _)) if *id == pin.id)));
        if show_name {
            let (pos, anchor) = if is_input {
                (vec2(g.handle.min.x - 0.08, g.centre.y), Align2::RIGHT_CENTER)
            } else {
                (vec2(g.handle.max.x + 0.08, g.centre.y), Align2::LEFT_CENTER)
            };
            draw_label(p, cam, pos, &pin.name, anchor);
        }
    }
}

fn draw_mode_overlay(
    p: &Painter,
    s: &Session,
    lib: &ChipLibrary,
    pins: &[PinGeom],
    m: Vec2,
    snapping: bool,
    straight: bool,
) {
    let cam = &s.canvas.cam;
    match &s.canvas.mode {
        Mode::Placing(pl) => {
            let pos = if snapping { snap(m) } else { m };
            if let Some(desc) = lib.get(&pl.name) {
                if let Some((is_input, width)) = desc.chip_type.dev_pin() {
                    let count = TritCount::try_from(width as u8).unwrap_or(TritCount::T1);
                    let g = dev_pin_geom(pos, is_input, count);
                    p.rect_filled(
                        cam.rect(g.display),
                        CornerRadius::same(4),
                        Color32::from_white_alpha(60),
                    );
                    p.rect_filled(cam.rect(g.handle), CornerRadius::same(2), theme::HANDLE_HIGHLIGHT);
                } else {
                    let r = body_rect(desc, pos, pl.rotation);
                    let mut fill = theme::from_desc(desc.colour);
                    fill = Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 170);
                    p.rect_filled(cam.rect(r), CornerRadius::ZERO, fill);
                    text(p, cam, pos, Align2::CENTER_CENTER, &desc.name, 0.25, Color32::WHITE);
                    for (pin, pp, _, dir) in editor::subchip_pin_positions(desc, pos, pl.rotation) {
                        draw_pin(p, cam, pp, pin.trit_count, dir, false);
                    }
                }
            }
            if let Some(origin) = pl.bus_origin
                && let Some(o) = s.editor.subchip(origin)
            {
                p.line_segment(
                    [cam.to_screen(v(o.position)), cam.to_screen(pos)],
                    Stroke::new(cam.len(0.06), Color32::from_gray(140)),
                );
            }
        }
        Mode::Wiring(w) => {
            let mut pts: Vec<Pos2> = w.points.iter().map(|q| cam.to_screen(*q)).collect();
            let last = w.points.last().copied().unwrap_or(m);
            let target = pins.iter().find(|p| pin_hit(p, m)).map(|p| p.pos);
            let end = target.unwrap_or_else(|| {
                let q = if snapping { snap(m) } else { m };
                if straight { straighten(last, q) } else { q }
            });
            pts.push(cam.to_screen(end));
            let c = theme::trit(w.start.colour, Some(Trit::Neg));
            p.add(Shape::line(
                pts,
                Stroke::new(
                    cam.len(wire_thickness(w.start.width)).max(1.5),
                    theme::darken(Color32::WHITE, 0.75),
                ),
            ));
            let _ = c;
        }
        Mode::BoxSelect { start } => {
            let r = cam.rect(Rect::from_two_pos(pos2(start.x, start.y), pos2(m.x, m.y)));
            p.rect_filled(r, CornerRadius::ZERO, Color32::from_white_alpha(25));
            p.rect_stroke(
                r,
                CornerRadius::ZERO,
                Stroke::new(1.0, Color32::from_white_alpha(70)),
                StrokeKind::Inside,
            );
        }
        _ => {}
    }
}
