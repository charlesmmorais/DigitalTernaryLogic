//! Descriptions of the built-in chips and the shared pin layout rules.

use crate::chip_type::ChipType;
use crate::description::{
    ChipDescription, Colour, DisplayDescription, NameDisplayLocation, PinColour, PinDescription, PinValueDisplayMode,
    TritCount, Vec2,
};
use crate::library::ChipLibrary;

/// Size of one grid cell in world units (same as Digital Logic Sim).
pub const GRID: f32 = 0.125;
/// Radius of a 1-trit pin.
pub const PIN_RADIUS: f32 = 0.185 / 2.0;
/// Width of a display's address space: 6 trits address 729 cells.
pub const ADDRESS_TRITS: u32 = 6;
/// Number of cells addressed by [`ADDRESS_TRITS`] trits.
pub const ADDRESS_SPACE: usize = 729;
/// Side of the square pixel displays (27 × 27 = 729 pixels).
pub const DISPLAY_SIDE: usize = 27;
/// Default pulse width in simulation steps.
pub const DEFAULT_PULSE_WIDTH: u32 = 50;

/// Height of a pin drawn on a chip edge.
pub fn pin_height(count: TritCount) -> f32 {
    match count {
        TritCount::T1 => PIN_RADIUS * 2.0,
        TritCount::T3 => 0.3,
        TritCount::T6 => 0.43,
    }
}

/// Grid cells taken by a pin on a chip edge.
pub const fn pin_grid_height(count: TritCount) -> u32 {
    match count {
        TritCount::T1 => 2,
        TritCount::T3 => 3,
        TritCount::T6 => 4,
    }
}

/// Smallest chip height that fits `pins` on one edge.
pub fn min_height_for_pins(pins: &[PinDescription]) -> f32 {
    pins.iter().map(|p| pin_grid_height(p.trit_count)).sum::<u32>() as f32 * GRID
}

/// Vertical offsets (from the chip centre) of `pins` on an edge of a chip of
/// `height`. Pins are stacked from the top and spread evenly when the chip is
/// taller than they need.
pub fn pin_offsets(pins: &[PinDescription], height: f32) -> Vec<f32> {
    let needed = min_height_for_pins(pins);
    if pins.is_empty() || needed <= 0.0 {
        return Vec::new();
    }
    let scale = (height / needed).max(1.0);
    let mut y = needed * scale / 2.0;
    pins.iter()
        .map(|p| {
            let h = pin_grid_height(p.trit_count) as f32 * GRID * scale;
            let centre = y - h / 2.0;
            y -= h;
            centre
        })
        .collect()
}

fn snap(v: f32) -> f32 {
    (v / GRID).round() * GRID
}

fn pin(name: &str, id: i32, count: TritCount) -> PinDescription {
    PinDescription {
        name: name.to_string(),
        id,
        position: Vec2::default(),
        trit_count: count,
        colour: PinColour::Ternary,
        value_display_mode: PinValueDisplayMode::Decimal,
    }
}

fn p1(name: &str, id: i32) -> PinDescription {
    pin(name, id, TritCount::T1)
}

fn chip(
    t: ChipType,
    size: Vec2,
    colour: Colour,
    input_pins: Vec<PinDescription>,
    output_pins: Vec<PinDescription>,
) -> ChipDescription {
    ChipDescription {
        dtl_version: String::new(),
        name: t.name().to_string(),
        name_location: NameDisplayLocation::Centre,
        chip_type: t,
        size,
        colour,
        input_pins,
        output_pins,
        sub_chips: Vec::new(),
        wires: Vec::new(),
        displays: Vec::new(),
    }
}

fn height_for(inputs: &[PinDescription], outputs: &[PinDescription]) -> f32 {
    min_height_for_pins(inputs).max(min_height_for_pins(outputs))
}

const DARK: Colour = Colour::rgb(0.1, 0.1, 0.1);

fn gate2(t: ChipType, colour: Colour) -> ChipDescription {
    chip(
        t,
        Vec2::new(snap(GRID * 8.0), GRID * 4.0),
        colour,
        vec![p1("A", 1), p1("B", 0)],
        vec![p1("OUT", 2)],
    )
}

fn gate1(t: ChipType, colour: Colour) -> ChipDescription {
    chip(
        t,
        Vec2::new(snap(GRID * 7.0), GRID * 4.0),
        colour,
        vec![p1("IN", 0)],
        vec![p1("OUT", 1)],
    )
}

fn convert(t: ChipType, input: TritCount, output: TritCount, num_in: usize, num_out: usize) -> ChipDescription {
    let label = |prefix: &str, n: usize, i: usize| {
        if n == 1 {
            prefix.to_string()
        } else {
            format!("{prefix} {}", n - 1 - i)
        }
    };
    let inputs: Vec<_> = (0..num_in)
        .map(|i| pin(&label("IN", num_in, i), i as i32, input))
        .collect();
    let outputs: Vec<_> = (0..num_out)
        .map(|i| pin(&label("OUT", num_out, i), (num_in + i) as i32, output))
        .collect();
    let h = height_for(&inputs, &outputs);
    let mut c = chip(t, Vec2::new(GRID * 9.0, h), Colour::rgb(0.1, 0.1, 0.1), inputs, outputs);
    c.name_location = NameDisplayLocation::Centre;
    c
}

/// Description of an input or output dev pin chip.
pub fn dev_pin(t: ChipType) -> Option<ChipDescription> {
    let (is_input, width) = t.dev_pin()?;
    let count = TritCount::try_from(width as u8).ok()?;
    let p = pin(if is_input { "IN" } else { "OUT" }, 0, count);
    let size = Vec2::new(GRID * 2.0, GRID * pin_grid_height(count) as f32);
    let (inputs, outputs) = if is_input {
        (Vec::new(), vec![p])
    } else {
        (vec![p], Vec::new())
    };
    let mut c = chip(
        t,
        size,
        Colour {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        },
        inputs,
        outputs,
    );
    c.name_location = NameDisplayLocation::Hidden;
    Some(c)
}

fn bus(t: ChipType, count: TritCount) -> ChipDescription {
    let size = Vec2::new(GRID * 2.0, GRID * (pin_grid_height(count) + 1) as f32);
    let name = t.name();
    let (inputs, outputs) = if t.is_bus_origin() {
        (
            vec![pin(&format!("{name} (Hidden)"), 0, count)],
            vec![pin(name, 1, count)],
        )
    } else {
        (vec![pin(name, 0, count)], Vec::new())
    };
    let mut c = chip(t, size, DARK, inputs, outputs);
    c.name_location = NameDisplayLocation::Hidden;
    c
}

fn pixel_display(t: ChipType) -> ChipDescription {
    let (inputs, outputs) = if t == ChipType::DisplayRgb {
        (
            vec![
                pin("ADDRESS", 0, TritCount::T6),
                pin("RED", 1, TritCount::T3),
                pin("GREEN", 2, TritCount::T3),
                pin("BLUE", 3, TritCount::T3),
                p1("RESET", 4),
                p1("WRITE", 5),
                p1("REFRESH", 6),
                p1("CLOCK", 7),
            ],
            vec![
                pin("R OUT", 8, TritCount::T3),
                pin("G OUT", 9, TritCount::T3),
                pin("B OUT", 10, TritCount::T3),
            ],
        )
    } else {
        (
            vec![
                pin("ADDRESS", 0, TritCount::T6),
                p1("PIXEL IN", 1),
                p1("RESET", 2),
                p1("WRITE", 3),
                p1("REFRESH", 4),
                p1("CLOCK", 5),
            ],
            vec![p1("PIXEL OUT", 6)],
        )
    };
    let height = GRID * 29.0;
    let display = height - GRID * 2.0;
    let mut c = chip(t, Vec2::new(display + GRID * 2.0, height), DARK, inputs, outputs);
    c.name_location = NameDisplayLocation::Hidden;
    c.displays = vec![DisplayDescription {
        sub_chip_id: -1,
        position: Vec2::default(),
        scale: display,
    }];
    c
}

/// Descriptions of every built-in chip, in library order.
pub fn all() -> Vec<ChipDescription> {
    let mut v = Vec::new();

    // ---- In / out pins ----
    for t in [
        ChipType::In1Trit,
        ChipType::Out1Trit,
        ChipType::In3Trit,
        ChipType::Out3Trit,
        ChipType::In6Trit,
        ChipType::Out6Trit,
    ] {
        v.extend(dev_pin(t));
    }
    let mut key = chip(
        ChipType::Key,
        Vec2::new(GRID * 3.0, GRID * 3.0),
        DARK,
        Vec::new(),
        vec![p1("OUT", 0)],
    );
    key.name_location = NameDisplayLocation::Hidden;
    v.push(key);
    // The button's face is its display, so it also shows on custom chips.
    let mut button = chip(
        ChipType::Button,
        Vec2::new(GRID * 6.0, GRID * 4.0),
        DARK,
        Vec::new(),
        vec![p1("OUT", 0)],
    );
    button.name_location = NameDisplayLocation::Hidden;
    button.displays = vec![DisplayDescription {
        sub_chip_id: -1,
        position: Vec2::default(),
        scale: GRID * 3.0,
    }];
    v.push(button);

    // ---- Basic gates ----
    v.push(gate2(ChipType::Min, Colour::rgb(0.73, 0.26, 0.26)));
    v.push(gate2(ChipType::Max, Colour::rgb(0.25, 0.45, 0.75)));
    v.push(gate1(ChipType::Neg, Colour::rgb(0.3, 0.6, 0.35)));
    v.push(gate1(ChipType::Pti, Colour::rgb(0.82, 0.52, 0.2)));
    v.push(gate1(ChipType::Nti, Colour::rgb(0.55, 0.38, 0.75)));
    v.push(chip(
        ChipType::TriStateBuffer,
        Vec2::new(snap(1.5), GRID * 5.0),
        DARK,
        vec![p1("IN", 0), p1("ENABLE", 1)],
        vec![p1("OUT", 2)],
    ));
    v.push(chip(
        ChipType::Clock,
        Vec2::new(snap(1.0), GRID * 3.0),
        DARK,
        Vec::new(),
        vec![p1("CLK", 0)],
    ));
    v.push(chip(
        ChipType::Pulse,
        Vec2::new(snap(1.0), GRID * 3.0),
        DARK,
        vec![p1("IN", 0)],
        vec![p1("PULSE", 1)],
    ));

    // ---- Memory ----
    let ram_in = vec![
        pin("ADDRESS", 0, TritCount::T6),
        pin("DATA", 1, TritCount::T6),
        p1("WRITE", 2),
        p1("RESET", 3),
        p1("CLOCK", 4),
    ];
    let ram_out = vec![pin("OUT", 5, TritCount::T6)];
    let h = height_for(&ram_in, &ram_out);
    v.push(chip(
        ChipType::Ram6Trit,
        Vec2::new(GRID * 10.0, h),
        Colour::rgb(0.85, 0.45, 0.3),
        ram_in,
        ram_out,
    ));
    let rom_in = vec![pin("ADDRESS", 0, TritCount::T6)];
    let rom_out = vec![pin("OUT B", 1, TritCount::T6), pin("OUT A", 2, TritCount::T6)];
    let h = height_for(&rom_in, &rom_out);
    v.push(chip(
        ChipType::Rom729x12,
        Vec2::new(GRID * 12.0, h),
        Colour::rgb(0.25, 0.35, 0.5),
        rom_in,
        rom_out,
    ));

    // ---- Merge / split ----
    v.push(convert(ChipType::Split3To1, TritCount::T3, TritCount::T1, 1, 3));
    v.push(convert(ChipType::Split6To3, TritCount::T6, TritCount::T3, 1, 2));
    v.push(convert(ChipType::Split6To1, TritCount::T6, TritCount::T1, 1, 6));
    v.push(convert(ChipType::Merge1To6, TritCount::T1, TritCount::T6, 6, 1));
    v.push(convert(ChipType::Merge1To3, TritCount::T1, TritCount::T3, 3, 1));
    v.push(convert(ChipType::Merge3To6, TritCount::T3, TritCount::T6, 2, 1));

    // ---- Displays ----
    let seg_in: Vec<_> = ["A", "B", "C", "D", "E", "F", "G"]
        .iter()
        .enumerate()
        .map(|(i, n)| p1(n, i as i32))
        .collect();
    let h = min_height_for_pins(&seg_in);
    let mut seg = chip(
        ChipType::SevenSegmentDisplay,
        Vec2::new(GRID * 10.0, h),
        DARK,
        seg_in,
        Vec::new(),
    );
    seg.name_location = NameDisplayLocation::Hidden;
    seg.displays = vec![DisplayDescription {
        sub_chip_id: -1,
        position: Vec2::default(),
        scale: GRID * 8.0,
    }];
    v.push(seg);
    v.push(pixel_display(ChipType::DisplayRgb));
    v.push(pixel_display(ChipType::DisplayDot));
    let mut led = chip(
        ChipType::DisplayLed,
        Vec2::new(GRID * 4.0, GRID * 4.0),
        DARK,
        vec![p1("IN", 0)],
        Vec::new(),
    );
    led.name_location = NameDisplayLocation::Hidden;
    led.displays = vec![DisplayDescription {
        sub_chip_id: -1,
        position: Vec2::default(),
        scale: GRID * 3.5,
    }];
    v.push(led);

    // ---- Buses ----
    for (o, t, c) in [
        (ChipType::Bus1Trit, ChipType::BusTerminus1Trit, TritCount::T1),
        (ChipType::Bus3Trit, ChipType::BusTerminus3Trit, TritCount::T3),
        (ChipType::Bus6Trit, ChipType::BusTerminus6Trit, TritCount::T6),
    ] {
        v.push(bus(o, c));
        v.push(bus(t, c));
    }

    // ---- Audio ----
    let buzz_in = vec![pin("PITCH", 1, TritCount::T6), pin("VOLUME", 0, TritCount::T3)];
    let h = min_height_for_pins(&buzz_in);
    v.push(chip(
        ChipType::Buzzer,
        Vec2::new(snap(GRID * 9.0), h),
        Colour::rgb(0.0, 0.0, 0.0),
        buzz_in,
        Vec::new(),
    ));

    v
}

/// Internal data a freshly placed built-in starts with.
pub fn default_internal_data(t: ChipType) -> Option<Vec<u32>> {
    match t {
        ChipType::Rom729x12 => Some(vec![0; ADDRESS_SPACE]),
        ChipType::Key => Some(vec![u32::from('K')]),
        ChipType::Pulse => Some(vec![DEFAULT_PULSE_WIDTH, 0, 0]),
        t if t.is_bus() => Some(vec![0, 0]),
        _ => None,
    }
}

/// Names of the default library collections, with their chips.
pub fn default_collections() -> Vec<(&'static str, Vec<ChipType>)> {
    vec![
        (
            "BASIC",
            vec![
                ChipType::Min,
                ChipType::Max,
                ChipType::Neg,
                ChipType::Pti,
                ChipType::Nti,
                ChipType::TriStateBuffer,
                ChipType::Clock,
                ChipType::Pulse,
            ],
        ),
        (
            "IN/OUT",
            vec![
                ChipType::In1Trit,
                ChipType::In3Trit,
                ChipType::In6Trit,
                ChipType::Out1Trit,
                ChipType::Out3Trit,
                ChipType::Out6Trit,
                ChipType::Key,
                ChipType::Button,
            ],
        ),
        (
            "MERGE/SPLIT",
            vec![
                ChipType::Merge1To3,
                ChipType::Merge1To6,
                ChipType::Merge3To6,
                ChipType::Split3To1,
                ChipType::Split6To3,
                ChipType::Split6To1,
            ],
        ),
        ("BUS", vec![ChipType::Bus1Trit, ChipType::Bus3Trit, ChipType::Bus6Trit]),
        (
            "DISPLAY",
            vec![
                ChipType::SevenSegmentDisplay,
                ChipType::DisplayRgb,
                ChipType::DisplayDot,
                ChipType::DisplayLed,
            ],
        ),
        ("MEMORY", vec![ChipType::Ram6Trit, ChipType::Rom729x12]),
        ("AUDIO", vec![ChipType::Buzzer]),
    ]
}

/// Natural size `(width, height)` of a chip's display area, if it has one.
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
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for d in &desc.displays {
        let sub = desc.sub_chips.iter().find(|s| s.id == d.sub_chip_id)?;
        let (w, h) = display_size(lib.get(&sub.name)?, lib, depth + 1)?;
        let (hw, hh) = (w * d.scale / 2.0, h * d.scale / 2.0);
        min_x = min_x.min(d.position.x - hw);
        max_x = max_x.max(d.position.x + hw);
        min_y = min_y.min(d.position.y - hh);
        max_y = max_y.max(d.position.y + hh);
    }
    (min_x <= max_x).then_some((max_x - min_x, max_y - min_y))
}

/// True if a chip shows a display (built-in, or nested in a custom chip).
pub fn has_display(desc: &ChipDescription) -> bool {
    !desc.displays.is_empty()
}

/// Prepares a player chip for saving: orders pins top to bottom, lays the
/// chosen subchip displays out in a row on the body and sizes the body to
/// fit its name, pins and displays.
pub fn finish_custom_chip(c: &mut ChipDescription, displays: &[i32], lib: &ChipLibrary) {
    c.chip_type = ChipType::Custom;
    c.input_pins.sort_by(|a, b| b.position.y.total_cmp(&a.position.y));
    c.output_pins.sort_by(|a, b| b.position.y.total_cmp(&a.position.y));

    let mut row: Vec<(i32, f32, f32)> = Vec::new();
    for &id in displays {
        if let Some(s) = c.sub_chips.iter().find(|s| s.id == id)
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
            let d = DisplayDescription {
                sub_chip_id: id,
                position: Vec2::new(x + w / 2.0, 0.0),
                scale: 1.0,
            };
            x += w + gap;
            d
        })
        .collect();

    let pins_h = min_height_for_pins(&c.input_pins).max(min_height_for_pins(&c.output_pins));
    let name_w = c.name.chars().count() as f32 * 0.16 + 0.4;
    let width = name_w.max(row_w + GRID * 4.0).max(GRID * 6.0);
    let height = pins_h.max(row_h + GRID * 4.0).max(GRID * 4.0);
    c.size = Vec2::new((width / GRID).ceil() * GRID, (height / GRID).ceil() * GRID);
    c.name_location = if row.is_empty() {
        NameDisplayLocation::Centre
    } else {
        NameDisplayLocation::Top
    };
}
