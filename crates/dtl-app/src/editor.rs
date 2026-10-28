//! The chip being edited: its description, geometry, selection and undo.

use dtl_core::builtins::{self, GRID, PIN_RADIUS};
use dtl_core::{
    ChipDescription, ChipLibrary, ChipType, Colour, NameDisplayLocation, PinAddress, PinColour, PinDescription,
    PinValueDisplayMode, SubChipDescription, TritCount, Vec2 as DVec2, WireConnectionType, WireDescription,
};
use egui::{Rect, Vec2, pos2, vec2};

/// Distance from a dev pin's centre to its connection point.
pub const DEV_PIN_REACH: f32 = 0.45;
/// Radius of a 1-trit dev pin's state display.
pub const DEV_STATE_RADIUS: f32 = 0.2;
/// Side of one square of a multi-trit dev pin's state display.
pub const DEV_SQUARE: f32 = 0.21;
/// Width of the drag handle of a dev pin.
pub const DEV_HANDLE_WIDTH: f32 = DEV_STATE_RADIUS * 0.64;
/// Undo history length.
const MAX_UNDO: usize = 200;

/// Converts a description vector to a world vector.
pub fn v(p: DVec2) -> Vec2 {
    vec2(p.x, p.y)
}

/// Converts a world vector to a description vector.
pub fn dv(p: Vec2) -> DVec2 {
    DVec2::new(p.x, p.y)
}

/// Rounds to the grid.
pub fn snap(p: Vec2) -> Vec2 {
    vec2((p.x / GRID).round() * GRID, (p.y / GRID).round() * GRID)
}

/// Something that can be selected and moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Element {
    /// A subchip, by id.
    SubChip(i32),
    /// A dev pin, by id.
    DevPin(i32),
}

/// A pin's place in the world, for drawing and hit testing.
#[derive(Clone, Debug)]
pub struct PinGeom {
    /// Address used by wires.
    pub address: PinAddress,
    /// Connection point.
    pub pos: Vec2,
    /// Width.
    pub width: TritCount,
    /// True when the pin drives wires (subchip output or dev input).
    pub is_source: bool,
    /// Label.
    pub name: String,
    /// Wire colour theme.
    pub colour: PinColour,
    /// Element that owns the pin.
    pub owner: Element,
    /// True for pins on the left edge of their chip.
    pub on_left: bool,
}

/// Layout of a dev pin's parts.
#[derive(Clone, Copy, Debug)]
pub struct DevPinGeom {
    /// Centre of the state display.
    pub centre: Vec2,
    /// Connection point.
    pub pin: Vec2,
    /// Drag handle.
    pub handle: Rect,
    /// State display bounds.
    pub display: Rect,
}

/// Width-dependent geometry of a dev pin at `pos`.
pub fn dev_pin_geom(pos: Vec2, is_input: bool, width: TritCount) -> DevPinGeom {
    let dir = if is_input { 1.0 } else { -1.0 };
    let (dw, dh) = match width {
        TritCount::T1 => (DEV_STATE_RADIUS * 2.0, DEV_STATE_RADIUS * 2.0),
        TritCount::T3 => (DEV_SQUARE * 3.0, DEV_SQUARE),
        TritCount::T6 => (DEV_SQUARE * 3.0, DEV_SQUARE * 2.0),
    };
    let display = Rect::from_center_size(pos2(pos.x, pos.y), vec2(dw, dh));
    let reach = DEV_PIN_REACH.max(dw / 2.0 + 0.2);
    let handle_x = pos.x - dir * (dw / 2.0 + 0.06 + DEV_HANDLE_WIDTH / 2.0);
    let handle = Rect::from_center_size(
        pos2(handle_x, pos.y),
        vec2(DEV_HANDLE_WIDTH, builtins::pin_height(width).max(0.3)),
    );
    DevPinGeom {
        centre: pos,
        pin: pos + vec2(dir * reach, 0.0),
        handle,
        display,
    }
}

/// Positions of a subchip's pins: `(pin, centre)` for inputs then outputs.
pub fn subchip_pin_positions(desc: &ChipDescription, centre: Vec2) -> Vec<(&PinDescription, Vec2, bool)> {
    let h = desc.size.y;
    let w = desc.size.x;
    let mut out = Vec::with_capacity(desc.input_pins.len() + desc.output_pins.len());
    for (p, y) in desc.input_pins.iter().zip(builtins::pin_offsets(&desc.input_pins, h)) {
        out.push((p, centre + vec2(-w / 2.0, y), true));
    }
    for (p, y) in desc.output_pins.iter().zip(builtins::pin_offsets(&desc.output_pins, h)) {
        out.push((p, centre + vec2(w / 2.0, y), false));
    }
    out
}

/// Bounds of a subchip body.
pub fn body_rect(desc: &ChipDescription, centre: Vec2) -> Rect {
    Rect::from_center_size(pos2(centre.x, centre.y), vec2(desc.size.x, desc.size.y))
}

/// An empty chip ready to be edited.
pub fn new_chip() -> ChipDescription {
    ChipDescription {
        dtl_version: String::new(),
        name: String::new(),
        name_location: NameDisplayLocation::Centre,
        chip_type: ChipType::Custom,
        size: DVec2::new(1.0, 1.0),
        colour: Colour::rgb(0.5, 0.5, 0.5),
        input_pins: Vec::new(),
        output_pins: Vec::new(),
        sub_chips: Vec::new(),
        wires: Vec::new(),
        displays: Vec::new(),
    }
}

/// The chip being edited.
pub struct Editor {
    /// Working description.
    pub chip: ChipDescription,
    /// Name in the library, if the chip has been saved.
    pub saved_name: Option<String>,
    /// Selected elements.
    pub selection: Vec<Element>,
    /// True if there are unsaved changes.
    pub dirty: bool,
    undo: Vec<ChipDescription>,
    redo: Vec<ChipDescription>,
}

impl Editor {
    /// Starts editing `chip` (`saved_name` is its library name, if any).
    pub fn new(chip: ChipDescription, saved_name: Option<String>) -> Editor {
        Editor {
            chip,
            saved_name,
            selection: Vec::new(),
            dirty: false,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// Records the current state before a change.
    pub fn checkpoint(&mut self) {
        self.undo.push(self.chip.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    /// Records an earlier state (used after a drag finishes).
    pub fn checkpoint_from(&mut self, before: ChipDescription) {
        self.undo.push(before);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    /// Undoes the last change. Returns true if something changed.
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.chip, prev));
        self.selection.clear();
        self.dirty = true;
        true
    }

    /// Redoes the last undone change.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.chip, next));
        self.selection.clear();
        self.dirty = true;
        true
    }

    /// A fresh id, unique among subchips and dev pins.
    pub fn next_id(&self) -> i32 {
        let max_sub = self.chip.sub_chips.iter().map(|s| s.id).max().unwrap_or(0);
        let max_pin = self
            .chip
            .input_pins
            .iter()
            .chain(&self.chip.output_pins)
            .map(|p| p.id)
            .max()
            .unwrap_or(0);
        max_sub.max(max_pin) + 1
    }

    /// Subchip by id.
    pub fn subchip(&self, id: i32) -> Option<&SubChipDescription> {
        self.chip.sub_chips.iter().find(|s| s.id == id)
    }

    /// Dev pin by id, with whether it is an input.
    pub fn dev_pin(&self, id: i32) -> Option<(&PinDescription, bool)> {
        self.chip
            .input_pins
            .iter()
            .find(|p| p.id == id)
            .map(|p| (p, true))
            .or_else(|| self.chip.output_pins.iter().find(|p| p.id == id).map(|p| (p, false)))
    }

    /// Mutable dev pin by id.
    pub fn dev_pin_mut(&mut self, id: i32) -> Option<&mut PinDescription> {
        self.chip
            .input_pins
            .iter_mut()
            .chain(self.chip.output_pins.iter_mut())
            .find(|p| p.id == id)
    }

    /// Every pin in the chip, with its position.
    pub fn pins(&self, lib: &ChipLibrary) -> Vec<PinGeom> {
        let mut out = Vec::new();
        for (p, is_input) in self
            .chip
            .input_pins
            .iter()
            .map(|p| (p, true))
            .chain(self.chip.output_pins.iter().map(|p| (p, false)))
        {
            let g = dev_pin_geom(v(p.position), is_input, p.trit_count);
            out.push(PinGeom {
                address: PinAddress::dev_pin(p.id),
                pos: g.pin,
                width: p.trit_count,
                is_source: is_input,
                name: p.name.clone(),
                colour: p.colour,
                owner: Element::DevPin(p.id),
                on_left: !is_input,
            });
        }
        for s in &self.chip.sub_chips {
            let Some(desc) = lib.get(&s.name) else { continue };
            for (p, pos, is_input) in subchip_pin_positions(desc, v(s.position)) {
                // A bus origin's input is hidden: it is fed by the bus wire.
                if is_input && desc.chip_type.is_bus_origin() && p.name.ends_with("(Hidden)") {
                    // still connectable
                }
                let colour = s
                    .output_pin_colour_info
                    .iter()
                    .find(|c| c.pin_id == p.id)
                    .map_or(p.colour, |c| c.pin_colour);
                out.push(PinGeom {
                    address: PinAddress::new(s.id, p.id),
                    pos,
                    width: p.trit_count,
                    is_source: !is_input,
                    name: p.name.clone(),
                    colour,
                    owner: Element::SubChip(s.id),
                    on_left: is_input,
                });
            }
        }
        out
    }

    /// World bounds of an element.
    pub fn bounds(&self, e: Element, lib: &ChipLibrary) -> Option<Rect> {
        match e {
            Element::SubChip(id) => {
                let s = self.subchip(id)?;
                let desc = lib.get(&s.name)?;
                Some(body_rect(desc, v(s.position)))
            }
            Element::DevPin(id) => {
                let (p, is_input) = self.dev_pin(id)?;
                let g = dev_pin_geom(v(p.position), is_input, p.trit_count);
                Some(g.display.union(g.handle).union(Rect::from_center_size(
                    pos2(g.pin.x, g.pin.y),
                    Vec2::splat(PIN_RADIUS * 2.0),
                )))
            }
        }
    }

    /// Position of an element.
    pub fn position(&self, e: Element) -> Option<Vec2> {
        match e {
            Element::SubChip(id) => self.subchip(id).map(|s| v(s.position)),
            Element::DevPin(id) => self.dev_pin(id).map(|(p, _)| v(p.position)),
        }
    }

    /// Moves elements, dragging along the inner points of wires whose both
    /// ends move.
    pub fn move_elements(&mut self, elements: &[Element], delta: Vec2) {
        for e in elements {
            match *e {
                Element::SubChip(id) => {
                    if let Some(s) = self.chip.sub_chips.iter_mut().find(|s| s.id == id) {
                        s.position = dv(v(s.position) + delta);
                    }
                }
                Element::DevPin(id) => {
                    if let Some(p) = self.dev_pin_mut(id) {
                        p.position = dv(v(p.position) + delta);
                    }
                }
            }
        }
        let owner_moves = |a: PinAddress| {
            elements.iter().any(|e| match e {
                Element::SubChip(id) | Element::DevPin(id) => *id == a.owner,
            })
        };
        for w in &mut self.chip.wires {
            if owner_moves(w.source_pin_address) && owner_moves(w.target_pin_address) {
                for p in &mut w.points {
                    *p = dv(v(*p) + delta);
                }
            }
        }
    }

    /// Places a subchip and returns its id.
    pub fn add_subchip(&mut self, name: &str, pos: Vec2, internal_data: Option<Vec<u32>>) -> i32 {
        let id = self.next_id();
        self.chip.sub_chips.push(SubChipDescription {
            name: name.to_string(),
            id,
            label: String::new(),
            position: dv(pos),
            output_pin_colour_info: Vec::new(),
            internal_data,
        });
        id
    }

    /// Adds a dev pin and returns its id.
    pub fn add_dev_pin(&mut self, is_input: bool, width: TritCount, pos: Vec2) -> i32 {
        let id = self.next_id();
        let list = if is_input {
            &self.chip.input_pins
        } else {
            &self.chip.output_pins
        };
        let base = if is_input { "IN" } else { "OUT" };
        let name = (0..)
            .map(|i| format!("{base} {i}"))
            .find(|n| !list.iter().any(|p| &p.name == n))
            .unwrap_or_else(|| base.to_string());
        let pin = PinDescription {
            name,
            id,
            position: dv(pos),
            trit_count: width,
            colour: PinColour::Red,
            value_display_mode: PinValueDisplayMode::Decimal,
        };
        if is_input {
            self.chip.input_pins.push(pin)
        } else {
            self.chip.output_pins.push(pin)
        }
        id
    }

    /// Removes elements and every wire touching them.
    pub fn delete(&mut self, elements: &[Element]) {
        let ids: Vec<i32> = elements
            .iter()
            .map(|e| match e {
                Element::SubChip(id) | Element::DevPin(id) => *id,
            })
            .collect();
        self.chip.sub_chips.retain(|s| !ids.contains(&s.id));
        self.chip.input_pins.retain(|p| !ids.contains(&p.id));
        self.chip.output_pins.retain(|p| !ids.contains(&p.id));
        self.chip
            .wires
            .retain(|w| !ids.contains(&w.source_pin_address.owner) && !ids.contains(&w.target_pin_address.owner));
        self.chip.displays.retain(|d| !ids.contains(&d.sub_chip_id));
        self.selection.retain(|e| !elements.contains(e));
    }

    /// Adds a wire. `points` runs from source to target.
    pub fn add_wire(&mut self, source: PinAddress, target: PinAddress, points: Vec<Vec2>, branch: bool) {
        self.chip.wires.push(WireDescription {
            source_pin_address: source,
            target_pin_address: target,
            connection_type: if branch {
                WireConnectionType::ToWireSource
            } else {
                WireConnectionType::ToPins
            },
            connected_wire_index: -1,
            connected_wire_segment_index: -1,
            points: points.into_iter().map(dv).collect(),
        });
    }

    /// Path of a wire, with the ends glued to the current pin positions.
    pub fn wire_path(&self, w: &WireDescription, pins: &[PinGeom]) -> Vec<Vec2> {
        let find = |a: PinAddress| pins.iter().find(|p| p.address == a).map(|p| p.pos);
        let mut pts: Vec<Vec2> = w.points.iter().map(|p| v(*p)).collect();
        if pts.len() < 2 {
            pts = vec![Vec2::ZERO, Vec2::ZERO];
        }
        if w.connection_type != WireConnectionType::ToWireSource
            && let (Some(first), Some(src)) = (pts.first_mut(), find(w.source_pin_address))
        {
            *first = src;
        }
        if let (Some(last), Some(dst)) = (pts.last_mut(), find(w.target_pin_address)) {
            *last = dst;
        }
        pts
    }

    /// Ids of subchips that show a display (built-in or nested).
    pub fn display_subchips(&self, lib: &ChipLibrary) -> Vec<i32> {
        self.chip
            .sub_chips
            .iter()
            .filter(|s| lib.get(&s.name).is_some_and(|d| !d.displays.is_empty()))
            .map(|s| s.id)
            .collect()
    }

    /// The description to save: pins ordered top to bottom, body sized to
    /// fit pins, name and the chosen displays.
    pub fn finished_description(
        &self,
        name: &str,
        colour: Colour,
        displays: &[i32],
        lib: &ChipLibrary,
    ) -> ChipDescription {
        let mut c = self.chip.clone();
        c.name = name.to_string();
        c.colour = colour;
        c.chip_type = ChipType::Custom;
        c.input_pins.sort_by(|a, b| b.position.y.total_cmp(&a.position.y));
        c.output_pins.sort_by(|a, b| b.position.y.total_cmp(&a.position.y));

        // Displays in a row, each at its natural size.
        let mut row: Vec<(i32, f32, f32)> = Vec::new();
        for &id in displays {
            if let Some(s) = self.subchip(id)
                && let Some(d) = lib.get(&s.name)
                && let Some((w, h)) = display_size(d, lib, 0)
            {
                row.push((id, w, h));
            }
        }
        let gap = GRID;
        let row_w: f32 = row.iter().map(|r| r.1).sum::<f32>() + gap * row.len().saturating_sub(1) as f32;
        let row_h = row.iter().map(|r| r.2).fold(0.0f32, f32::max);
        let mut x = -row_w / 2.0;
        c.displays = row
            .iter()
            .map(|&(id, w, _)| {
                let d = dtl_core::DisplayDescription {
                    sub_chip_id: id,
                    position: DVec2::new(x + w / 2.0, 0.0),
                    scale: 1.0,
                };
                x += w + gap;
                d
            })
            .collect();

        let pins_h = builtins::min_height_for_pins(&c.input_pins).max(builtins::min_height_for_pins(&c.output_pins));
        let name_w = name.chars().count() as f32 * 0.16 + 0.4;
        let width = name_w.max(row_w + GRID * 4.0).max(GRID * 6.0);
        let height = pins_h.max(row_h + GRID * 4.0).max(GRID * 4.0);
        c.size = DVec2::new((width / GRID).ceil() * GRID, (height / GRID).ceil() * GRID);
        if !row.is_empty() {
            c.name_location = NameDisplayLocation::Top;
        }
        c
    }
}

/// Natural size of a chip's display area, if it has one.
pub fn display_size(desc: &ChipDescription, lib: &ChipLibrary, depth: usize) -> Option<(f32, f32)> {
    if depth > 32 {
        return None;
    }
    if desc.chip_type != ChipType::Custom {
        let d = desc.displays.first()?;
        let w = d.scale;
        let h = if desc.chip_type == ChipType::SevenSegmentDisplay {
            w * 1.6
        } else {
            w
        };
        return Some((w, h));
    }
    let mut bounds: Option<Rect> = None;
    for d in &desc.displays {
        let sub = desc.sub_chips.iter().find(|s| s.id == d.sub_chip_id)?;
        let sd = lib.get(&sub.name)?;
        let (w, h) = display_size(sd, lib, depth + 1)?;
        let r = Rect::from_center_size(pos2(d.position.x, d.position.y), vec2(w * d.scale, h * d.scale));
        bounds = Some(bounds.map_or(r, |b| b.union(r)));
    }
    bounds.map(|b| (b.width(), b.height()))
}
