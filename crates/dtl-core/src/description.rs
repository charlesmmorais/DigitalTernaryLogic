//! Serializable descriptions of chips and projects.
//!
//! Same shape as Digital Logic Sim's JSON files, with `TritCount` in place of
//! `BitCount`. A description is the source of truth: the simulator and the
//! editor are both built from it.

use serde::{Deserialize, Serialize};

use crate::chip_type::ChipType;

/// Version written into saved files.
pub const DTL_VERSION: &str = env!("CARGO_PKG_VERSION");

/// A 2D point or size in world units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec2 {
    /// Horizontal coordinate (grows to the right).
    pub x: f32,
    /// Vertical coordinate (grows upwards).
    pub y: f32,
}

impl Vec2 {
    /// Shorthand constructor.
    pub const fn new(x: f32, y: f32) -> Vec2 {
        Vec2 { x, y }
    }
}

/// An RGBA colour with components in `0..=1`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Colour {
    /// Red.
    pub r: f32,
    /// Green.
    pub g: f32,
    /// Blue.
    pub b: f32,
    /// Alpha.
    pub a: f32,
}

impl Colour {
    /// Opaque colour.
    pub const fn rgb(r: f32, g: f32, b: f32) -> Colour {
        Colour { r, g, b, a: 1.0 }
    }
}

/// Number of trits a pin carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum TritCount {
    /// One trit (3 values).
    T1 = 1,
    /// Three trits (27 values), the counterpart of a 4-bit nibble.
    T3 = 3,
    /// Six trits (729 values), the counterpart of an 8-bit byte (a "tryte").
    T6 = 6,
}

impl TritCount {
    /// Width as a number.
    pub const fn get(self) -> u32 {
        self as u32
    }
}

impl TryFrom<u8> for TritCount {
    type Error = String;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            1 => Ok(TritCount::T1),
            3 => Ok(TritCount::T3),
            6 => Ok(TritCount::T6),
            _ => Err(format!("unsupported trit count {v}")),
        }
    }
}

impl From<TritCount> for u8 {
    fn from(v: TritCount) -> u8 {
        v as u8
    }
}

/// Colour theme of a pin and its wires.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PinColour {
    /// The ternary scheme (default): `+1` blue, `0` grey, `-1` red.
    #[default]
    Ternary,
    /// Red.
    Red,
    /// Orange.
    Orange,
    /// Yellow.
    Yellow,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Violet.
    Violet,
    /// Pink.
    Pink,
    /// White.
    White,
}

impl PinColour {
    /// All colours in menu order.
    pub const ALL: [PinColour; 9] = [
        PinColour::Ternary,
        PinColour::Red,
        PinColour::Orange,
        PinColour::Yellow,
        PinColour::Green,
        PinColour::Blue,
        PinColour::Violet,
        PinColour::Pink,
        PinColour::White,
    ];
}

/// How a dev pin shows its value next to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PinValueDisplayMode {
    /// Nothing shown.
    Off,
    /// Balanced decimal value (e.g. `-13..=13` for 3 trits).
    #[default]
    Decimal,
    /// Unsigned value (`0..3^n`), as used for memory addresses.
    Unsigned,
    /// The trits themselves (e.g. `+0-`).
    Trits,
}

impl PinValueDisplayMode {
    /// All modes in menu order.
    pub const ALL: [PinValueDisplayMode; 4] = [
        PinValueDisplayMode::Off,
        PinValueDisplayMode::Decimal,
        PinValueDisplayMode::Unsigned,
        PinValueDisplayMode::Trits,
    ];
}

/// Where a chip's name is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NameDisplayLocation {
    /// In the middle of the body.
    #[default]
    Centre,
    /// Above the body.
    Top,
    /// Not drawn.
    Hidden,
}

/// A pin of a chip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PinDescription {
    /// Label.
    pub name: String,
    /// Unique within the chip.
    #[serde(rename = "ID")]
    pub id: i32,
    /// Position of the dev pin inside the chip (unused for built-ins).
    #[serde(default)]
    pub position: Vec2,
    /// Width.
    pub trit_count: TritCount,
    /// Wire colour theme.
    #[serde(default)]
    pub colour: PinColour,
    /// Value label shown next to the dev pin.
    #[serde(default)]
    pub value_display_mode: PinValueDisplayMode,
}

/// Identifies a pin inside a chip: either a pin of a subchip
/// (`owner = subchip id`, `pin = pin id`) or one of the chip's own dev pins
/// (`owner = dev pin id`, `pin = 0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PinAddress {
    /// Owner (subchip or dev pin) id.
    #[serde(rename = "PinOwnerID")]
    pub owner: i32,
    /// Pin id within the owner.
    #[serde(rename = "PinID")]
    pub pin: i32,
}

impl PinAddress {
    /// Address of a subchip pin.
    pub const fn new(owner: i32, pin: i32) -> PinAddress {
        PinAddress { owner, pin }
    }

    /// Address of a dev pin.
    pub const fn dev_pin(id: i32) -> PinAddress {
        PinAddress { owner: id, pin: 0 }
    }
}

/// Colour override for one output pin of a subchip.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct OutputPinColourInfo {
    /// Chosen colour.
    pub pin_colour: PinColour,
    /// The pin.
    #[serde(rename = "PinID")]
    pub pin_id: i32,
}

/// A chip placed inside another chip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SubChipDescription {
    /// Name of the chip in the library.
    pub name: String,
    /// Unique within the parent chip, always > 0.
    #[serde(rename = "ID")]
    pub id: i32,
    /// Optional player label.
    #[serde(default)]
    pub label: String,
    /// Centre of the chip.
    pub position: Vec2,
    /// Quarter turns clockwise, 0 to 3. Only changes how the chip is drawn.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: u8,
    /// Per-pin colour overrides.
    #[serde(default)]
    pub output_pin_colour_info: Vec<OutputPinColourInfo>,
    /// Chip-specific data: ROM contents, bound key, pulse width,
    /// or for a bus `[linked bus id, flipped]`.
    #[serde(default)]
    pub internal_data: Option<Vec<u32>>,
}

/// How the ends of a wire attach.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WireConnectionType {
    /// Pin to pin.
    #[default]
    ToPins,
    /// The source end joins another wire.
    ToWireSource,
    /// The target end joins another wire.
    ToWireTarget,
}

/// A wire from an output (or dev input) pin to an input (or dev output) pin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WireDescription {
    /// Driving pin.
    pub source_pin_address: PinAddress,
    /// Driven pin.
    pub target_pin_address: PinAddress,
    /// How the ends attach.
    #[serde(default)]
    pub connection_type: WireConnectionType,
    /// Index of the wire this one branches from (or -1).
    #[serde(default = "minus_one")]
    pub connected_wire_index: i32,
    /// Segment of that wire where the branch starts (or -1).
    #[serde(default = "minus_one")]
    pub connected_wire_segment_index: i32,
    /// Path, from source to target.
    #[serde(default)]
    pub points: Vec<Vec2>,
}

fn is_zero(v: &u8) -> bool {
    *v == 0
}

fn minus_one() -> i32 {
    -1
}

/// A display of a subchip shown on the body of its parent chip.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct DisplayDescription {
    /// Subchip whose display is shown (-1 for a built-in's own display).
    #[serde(rename = "SubChipID")]
    pub sub_chip_id: i32,
    /// Offset from the chip centre.
    pub position: Vec2,
    /// Size relative to the subchip's display.
    pub scale: f32,
}

/// A chip: its pins, the chips inside it and the wires between them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ChipDescription {
    /// Version of the app that saved it.
    #[serde(default, rename = "DTLVersion")]
    pub dtl_version: String,
    /// Unique (case-insensitive) name.
    pub name: String,
    /// Where the name is drawn.
    #[serde(default)]
    pub name_location: NameDisplayLocation,
    /// Built-in kind, or `Custom`.
    #[serde(default = "custom")]
    pub chip_type: ChipType,
    /// Body size.
    pub size: Vec2,
    /// Body colour.
    pub colour: Colour,
    /// Input pins (dev pins when the chip is being edited).
    #[serde(default)]
    pub input_pins: Vec<PinDescription>,
    /// Output pins.
    #[serde(default)]
    pub output_pins: Vec<PinDescription>,
    /// Chips inside.
    #[serde(default)]
    pub sub_chips: Vec<SubChipDescription>,
    /// Wires inside.
    #[serde(default)]
    pub wires: Vec<WireDescription>,
    /// Displays shown on the body.
    #[serde(default)]
    pub displays: Vec<DisplayDescription>,
}

fn custom() -> ChipType {
    ChipType::Custom
}

impl ChipDescription {
    /// Case-insensitive name comparison used everywhere for chip names.
    pub fn name_matches(&self, other: &str) -> bool {
        self.name.eq_ignore_ascii_case(other)
    }

    /// Pin description by name (case-insensitive, inputs first).
    pub fn pin_by_name(&self, name: &str) -> Option<&PinDescription> {
        self.input_pins
            .iter()
            .chain(&self.output_pins)
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// Pin description by id (inputs first).
    pub fn pin(&self, id: i32) -> Option<&PinDescription> {
        self.input_pins.iter().chain(&self.output_pins).find(|p| p.id == id)
    }
}

/// A named group of chips in the library and bottom bar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ChipCollection {
    /// Group name.
    pub name: String,
    /// Chip names, in display order.
    pub chips: Vec<String>,
    /// Expanded in the bottom bar.
    #[serde(default)]
    pub is_toggled_open: bool,
}

/// An entry of the bottom bar: a chip or a whole collection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct StarredItem {
    /// Chip or collection name.
    pub name: String,
    /// True for a collection.
    pub is_collection: bool,
}

/// Project-wide settings and library layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProjectDescription {
    /// Project name (also its folder name).
    pub project_name: String,
    /// Version of the app that last saved it.
    #[serde(default, rename = "DTLVersion_LastSaved")]
    pub dtl_version_last_saved: String,
    /// Main pin label mode: 0 always, 1 on hover, 2 never.
    #[serde(default)]
    pub prefs_main_pin_names_display_mode: u8,
    /// Subchip pin label mode: 0 always, 1 on hover, 2 never.
    #[serde(default = "one")]
    pub prefs_chip_pin_names_display_mode: u8,
    /// Grid: 0 off, 1 on.
    #[serde(default)]
    pub prefs_grid_display_mode: u8,
    /// Snap to grid: 0 only while holding Ctrl, 1 always.
    #[serde(default)]
    pub prefs_snapping: u8,
    /// Straight wires: 0 only while holding Shift, 1 always.
    #[serde(default)]
    pub prefs_straight_wires: u8,
    /// Simulation paused.
    #[serde(default)]
    pub prefs_sim_paused: bool,
    /// Target simulation steps per second.
    #[serde(default = "default_steps_per_second")]
    pub prefs_sim_target_steps_per_second: u32,
    /// Steps per clock transition.
    #[serde(default = "default_steps_per_clock")]
    pub prefs_sim_steps_per_clock_tick: u32,
    /// Player chips, oldest first.
    #[serde(default)]
    pub all_custom_chip_names: Vec<String>,
    /// Bottom bar entries.
    #[serde(default)]
    pub starred_list: Vec<StarredItem>,
    /// Library groups.
    #[serde(default)]
    pub chip_collections: Vec<ChipCollection>,
}

fn one() -> u8 {
    1
}
fn default_steps_per_second() -> u32 {
    1000
}
fn default_steps_per_clock() -> u32 {
    250
}
