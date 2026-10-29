//! Exercising a chip from outside: truth tables and test cases.

use std::fmt::Write as _;

use crate::description::{ChipDescription, PinAddress};
use crate::library::ChipLibrary;
use crate::sim::{BuildError, Simulator};
use crate::trit::{PinState, pow3};

/// Most input trits a truth table enumerates (3^9 = 19683 rows).
pub const MAX_TABLE_TRITS: u32 = 9;
/// Steps allowed for the outputs to settle after the inputs change.
pub const SETTLE_STEPS: u32 = 256;

/// Outputs of one input combination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Input values (balanced), in pin order.
    pub inputs: Vec<i32>,
    /// Output states, in pin order.
    pub outputs: Vec<PinState>,
    /// False if the outputs were still changing after [`SETTLE_STEPS`].
    pub settled: bool,
}

/// Why a table could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TableError {
    /// The chip could not be simulated.
    Build(BuildError),
    /// More input combinations than [`MAX_TABLE_TRITS`] allows.
    TooManyInputs(u32),
}

impl std::fmt::Display for TableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TableError::Build(e) => e.fmt(f),
            TableError::TooManyInputs(n) => {
                write!(
                    f,
                    "{n} input trits is too many for a full table (limit {MAX_TABLE_TRITS}); use test cases instead"
                )
            }
        }
    }
}

impl std::error::Error for TableError {}

/// Applies `inputs` (balanced values, in pin order) and steps until the
/// whole circuit stops changing (every pin and memory cell). Returns the outputs and whether they settled.
pub fn evaluate(sim: &mut Simulator, chip: &ChipDescription, inputs: &[i32]) -> (Vec<PinState>, bool) {
    for (p, &v) in chip.input_pins.iter().zip(inputs) {
        sim.set_dev_input(p.id, PinState::from_value(v, p.trit_count.get()));
    }
    let read = |sim: &Simulator| -> Vec<PinState> {
        chip.output_pins
            .iter()
            .map(|p| {
                sim.pin_state(sim.root(), PinAddress::dev_pin(p.id))
                    .map_or(PinState::DISCONNECTED, |s| s.masked(p.trit_count.get()))
            })
            .collect()
    };
    // Settled means nothing anywhere changes any more, not just the outputs:
    // while a clock is low, outputs stay put but internal latches still move.
    let mut last = sim.fingerprint();
    let mut stable = 0;
    for _ in 0..SETTLE_STEPS {
        sim.step();
        let now = sim.fingerprint();
        if now == last {
            stable += 1;
            if stable >= 2 {
                return (read(sim), true);
            }
        } else {
            stable = 0;
            last = now;
        }
    }
    (read(sim), false)
}

/// Every input combination of a combinational chip and its outputs.
pub fn truth_table(chip: &ChipDescription, lib: &ChipLibrary) -> Result<Vec<Row>, TableError> {
    let trits: u32 = chip.input_pins.iter().map(|p| p.trit_count.get()).sum();
    if trits > MAX_TABLE_TRITS {
        return Err(TableError::TooManyInputs(trits));
    }
    let mut sim = Simulator::build(chip, lib, 1).map_err(TableError::Build)?;
    sim.steps_per_clock_transition = 0;
    let rows = pow3(trits);
    let mut out = Vec::with_capacity(rows as usize);
    for n in 0..rows {
        // Enumerate with the first input as the most significant digit.
        let mut rest = n;
        let mut inputs = vec![0; chip.input_pins.len()];
        for (i, p) in chip.input_pins.iter().enumerate().rev() {
            let size = pow3(p.trit_count.get());
            let half = (size as i32 - 1) / 2;
            if let Some(slot) = inputs.get_mut(i) {
                *slot = (rest % size) as i32 - half;
            }
            rest /= size;
        }
        let (outputs, settled) = evaluate(&mut sim, chip, &inputs);
        out.push(Row {
            inputs,
            outputs,
            settled,
        });
    }
    Ok(out)
}

/// Formats a value: balanced decimal plus trits, `?` when disconnected.
pub fn format_state(s: PinState, width: u32) -> String {
    if s.any_disconnected(width) {
        format!("? ({})", s.to_trit_string(width))
    } else if width == 1 {
        s.to_trit_string(1)
    } else {
        format!("{} ({})", s.value(width), s.to_trit_string(width))
    }
}

/// A truth table as aligned text.
pub fn format_table(chip: &ChipDescription, rows: &[Row]) -> String {
    let mut header: Vec<String> = chip.input_pins.iter().map(|p| p.name.clone()).collect();
    header.push("|".into());
    header.extend(chip.output_pins.iter().map(|p| p.name.clone()));
    let mut lines: Vec<Vec<String>> = vec![header];
    for r in rows {
        let mut cells: Vec<String> = chip
            .input_pins
            .iter()
            .zip(&r.inputs)
            .map(|(p, &v)| format_state(PinState::from_value(v, p.trit_count.get()), p.trit_count.get()))
            .collect();
        cells.push("|".into());
        cells.extend(
            chip.output_pins
                .iter()
                .zip(&r.outputs)
                .map(|(p, s)| format_state(*s, p.trit_count.get())),
        );
        if !r.settled {
            cells.push("(unstable)".into());
        }
        lines.push(cells);
    }
    let cols = lines.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..cols)
        .map(|c| {
            lines
                .iter()
                .filter_map(|l| l.get(c))
                .map(|s| s.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut out = String::new();
    for l in &lines {
        let cells: Vec<String> = l
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{s:>w$}", w = widths.get(i).copied().unwrap_or(0)))
            .collect();
        let _ = writeln!(out, "{}", cells.join("  ").trim_end());
    }
    out
}
