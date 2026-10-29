//! Engine of Digital Ternary Logic: a balanced-ternary port of
//! Sebastian Lague's Digital Logic Sim.
//!
//! - [`trit`]: trits, multi-trit pin states and the basic gates.
//! - [`description`]: the JSON file format for chips and projects.
//! - [`builtins`]: the built-in chips and pin layout rules.
//! - [`library`]: looking chips up by name.
//! - [`sim`]: the simulator.
//! - [`project`]: projects on disk.
//! - [`netlist`]: the `.dtl` text format.
//! - [`analysis`]: truth tables and test runs.
#![warn(missing_docs)]

pub mod analysis;
pub mod builtins;
pub mod chip_type;
pub mod description;
pub mod library;
pub mod netlist;
pub mod project;
pub mod sim;
pub mod trit;

pub use chip_type::ChipType;
pub use description::*;
pub use library::ChipLibrary;
pub use sim::Simulator;
pub use trit::{PinState, Trit};
