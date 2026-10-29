//! Kinds of chips: player-made (`Custom`) and the built-in primitives.

use serde::{Deserialize, Serialize};

/// Every chip kind the simulator knows.
///
/// Mirrors Digital Logic Sim's list, with the NAND replaced by the basic
/// ternary gate set and 1/4/8-bit widths replaced by 1/3/6 trits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChipType {
    /// A chip built by the player from other chips.
    Custom,

    // ---- Basic gates ----
    /// Trit-wise minimum (ternary AND).
    Min,
    /// Trit-wise maximum (ternary OR).
    Max,
    /// Standard ternary inverter: `x → -x`.
    Neg,
    /// Positive threshold inverter.
    Pti,
    /// Negative threshold inverter.
    Nti,
    /// Passes its input when ENABLE is `+1`, otherwise disconnects.
    TriStateBuffer,
    /// Cycles `+1`, `0`, `-1`, `0` at the project's clock speed: two
    /// non-overlapping phases (-1 and +1) separated by 0.
    Clock,
    /// Emits `+1` for a set number of steps after its input becomes `+1`.
    Pulse,

    // ---- Memory ----
    /// 729 words of 6 trits, written on the clock's rising edge.
    Ram6Trit,
    /// 729 words of 12 trits, edited by the player.
    Rom729x12,

    // ---- Displays ----
    /// Seven segments; each segment shows `-1`, `0` or `+1`.
    SevenSegmentDisplay,
    /// 27×27 pixels with 3 trits per colour channel.
    DisplayRgb,
    /// 27×27 pixels of one trit (black, grey, white).
    DisplayDot,
    /// One trit lamp.
    DisplayLed,

    // ---- Merge / split ----
    /// Three 1-trit pins into one 3-trit pin.
    Merge1To3,
    /// Six 1-trit pins into one 6-trit pin.
    Merge1To6,
    /// Two 3-trit pins into one 6-trit pin.
    Merge3To6,
    /// One 3-trit pin into three 1-trit pins.
    Split3To1,
    /// One 6-trit pin into two 3-trit pins.
    Split6To3,
    /// One 6-trit pin into six 1-trit pins.
    Split6To1,

    // ---- In / out pins ----
    /// 1-trit input pin.
    In1Trit,
    /// 3-trit input pin.
    In3Trit,
    /// 6-trit input pin.
    In6Trit,
    /// 1-trit output pin.
    Out1Trit,
    /// 3-trit output pin.
    Out3Trit,
    /// 6-trit output pin.
    Out6Trit,
    /// Keyboard key: `+1` while held, `-1` otherwise.
    Key,
    /// Push button: `+1` while the mouse holds it down, `-1` otherwise.
    Button,

    // ---- Buses ----
    /// 1-trit bus origin.
    Bus1Trit,
    /// 1-trit bus terminus.
    BusTerminus1Trit,
    /// 3-trit bus origin.
    Bus3Trit,
    /// 3-trit bus terminus.
    BusTerminus3Trit,
    /// 6-trit bus origin.
    Bus6Trit,
    /// 6-trit bus terminus.
    BusTerminus6Trit,

    // ---- Audio ----
    /// Plays a tone set by PITCH and VOLUME.
    Buzzer,
}

impl ChipType {
    /// Display name, which is also the chip's name in the library.
    pub const fn name(self) -> &'static str {
        match self {
            ChipType::Custom => "CUSTOM",
            ChipType::Min => "MIN",
            ChipType::Max => "MAX",
            ChipType::Neg => "NEG",
            ChipType::Pti => "PTI",
            ChipType::Nti => "NTI",
            ChipType::TriStateBuffer => "3-STATE BUFFER",
            ChipType::Clock => "CLOCK",
            ChipType::Pulse => "PULSE",
            ChipType::Ram6Trit => "RAM-6",
            ChipType::Rom729x12 => "ROM 729\u{d7}12",
            ChipType::SevenSegmentDisplay => "7-SEGMENT",
            ChipType::DisplayRgb => "RGB DISPLAY",
            ChipType::DisplayDot => "DOT DISPLAY",
            ChipType::DisplayLed => "LED",
            ChipType::Merge1To3 => "1-3TRIT",
            ChipType::Merge1To6 => "1-6TRIT",
            ChipType::Merge3To6 => "3-6TRIT",
            ChipType::Split3To1 => "3-1TRIT",
            ChipType::Split6To3 => "6-3TRIT",
            ChipType::Split6To1 => "6-1TRIT",
            ChipType::In1Trit => "IN-1",
            ChipType::In3Trit => "IN-3",
            ChipType::In6Trit => "IN-6",
            ChipType::Out1Trit => "OUT-1",
            ChipType::Out3Trit => "OUT-3",
            ChipType::Out6Trit => "OUT-6",
            ChipType::Key => "KEY",
            ChipType::Button => "BUTTON",
            ChipType::Bus1Trit => "BUS-1",
            ChipType::BusTerminus1Trit => "BUS-TERMINUS-1",
            ChipType::Bus3Trit => "BUS-3",
            ChipType::BusTerminus3Trit => "BUS-TERMINUS-3",
            ChipType::Bus6Trit => "BUS-6",
            ChipType::BusTerminus6Trit => "BUS-TERMINUS-6",
            ChipType::Buzzer => "BUZZER",
        }
    }

    /// True for the origin end of a bus.
    pub const fn is_bus_origin(self) -> bool {
        matches!(self, ChipType::Bus1Trit | ChipType::Bus3Trit | ChipType::Bus6Trit)
    }

    /// True for the terminus end of a bus.
    pub const fn is_bus_terminus(self) -> bool {
        matches!(
            self,
            ChipType::BusTerminus1Trit | ChipType::BusTerminus3Trit | ChipType::BusTerminus6Trit
        )
    }

    /// True for either end of a bus.
    pub const fn is_bus(self) -> bool {
        self.is_bus_origin() || self.is_bus_terminus()
    }

    /// The other end of a bus type (origin ↔ terminus).
    pub const fn bus_pair(self) -> Option<ChipType> {
        Some(match self {
            ChipType::Bus1Trit => ChipType::BusTerminus1Trit,
            ChipType::Bus3Trit => ChipType::BusTerminus3Trit,
            ChipType::Bus6Trit => ChipType::BusTerminus6Trit,
            ChipType::BusTerminus1Trit => ChipType::Bus1Trit,
            ChipType::BusTerminus3Trit => ChipType::Bus3Trit,
            ChipType::BusTerminus6Trit => ChipType::Bus6Trit,
            _ => return None,
        })
    }

    /// Width of an input/output dev-pin type, `None` for other chips.
    pub const fn dev_pin(self) -> Option<(bool, u32)> {
        Some(match self {
            ChipType::In1Trit => (true, 1),
            ChipType::In3Trit => (true, 3),
            ChipType::In6Trit => (true, 6),
            ChipType::Out1Trit => (false, 1),
            ChipType::Out3Trit => (false, 3),
            ChipType::Out6Trit => (false, 6),
            _ => return None,
        })
    }

    /// True for chips drawn with a display on their body.
    pub const fn is_display(self) -> bool {
        matches!(
            self,
            ChipType::SevenSegmentDisplay | ChipType::DisplayRgb | ChipType::DisplayDot | ChipType::DisplayLed
        )
    }

    /// True for chips whose memory contents are saved with the circuit.
    pub const fn has_persistent_data(self) -> bool {
        matches!(self, ChipType::Rom729x12 | ChipType::Key | ChipType::Pulse) || self.is_bus()
    }
}
