//! Runs the T27 computer in `examples/t27/t27.dtl`, built by an AI model
//! through the MCP server: programs from ROM, and the whole machine
//! programmed through its front panel.
#![allow(clippy::expect_used, clippy::panic)]

use dtl_core::analysis::evaluate;
use dtl_core::netlist::compile;
use dtl_core::{ChipDescription, ChipLibrary, Simulator};

const T27: &str = include_str!("../../../examples/t27/t27.dtl");

fn library() -> ChipLibrary {
    let mut lib = ChipLibrary::with_builtins();
    for c in compile(T27, &lib).unwrap_or_else(|e| panic!("{e:?}")) {
        lib.insert(c);
    }
    lib
}

/// Drives a chip one clock cycle at a time, setting inputs by name.
struct Machine {
    sim: Simulator,
    chip: ChipDescription,
    inputs: Vec<i32>,
}

impl Machine {
    fn new(lib: &ChipLibrary, name: &str) -> Machine {
        let chip = lib.get(name).expect("chip").clone();
        let sim = Simulator::build(&chip, lib, 7).expect("build");
        let inputs = vec![0; chip.input_pins.len()];
        Machine { sim, chip, inputs }
    }

    fn set(&mut self, name: &str, value: i32) {
        let i = self.chip.input_pins.iter().position(|p| p.name == name).expect("input");
        self.inputs[i] = value;
    }

    fn get(&mut self, name: &str) -> i32 {
        let (outs, _) = evaluate(&mut self.sim, &self.chip, &self.inputs);
        let i = self
            .chip
            .output_pins
            .iter()
            .position(|p| p.name == name)
            .expect("output");
        outs[i].value(self.chip.output_pins[i].trit_count.get())
    }

    /// One full clock cycle: -1, 0, +1, 0.
    fn cycle(&mut self) {
        for clk in [-1, 0, 1, 0] {
            self.set("CLK", clk);
            let (_, settled) = evaluate(&mut self.sim, &self.chip, &self.inputs);
            assert!(settled, "{} did not settle", self.chip.name);
        }
    }

    /// Runs until HALTED, recording each new OUT value.
    fn run(&mut self, max_cycles: usize) -> Vec<i32> {
        let mut outs = Vec::new();
        for _ in 0..max_cycles {
            self.cycle();
            let out = self.get("OUT");
            if outs.last() != Some(&out) {
                outs.push(out);
            }
            if self.get("HALTED") == 1 {
                return outs;
            }
        }
        panic!("{} did not halt in {max_cycles} cycles", self.chip.name);
    }
}

#[test]
fn countdown_from_rom() {
    let lib = library();
    let mut m = Machine::new(&lib, "T27_ROMTEST_COUNT");
    m.set("RUN", 1);
    assert_eq!(m.run(60), [0, 5, 4, 3, 2, 1]);
    assert_eq!(m.get("PC"), 5);
}

#[test]
fn addition_from_rom() {
    let lib = library();
    let mut m = Machine::new(&lib, "T27_ROMTEST_ADD");
    m.set("RUN", 1);
    assert_eq!(m.run(30), [0, 11]);
}

/// Presses a panel button for one cycle, then releases it for one.
fn press(m: &mut Machine, button: &str) {
    m.set(button, 1);
    m.cycle();
    m.set(button, -1);
    m.cycle();
}

#[test]
fn whole_machine_programmed_from_the_panel() {
    let lib = library();
    let mut m = Machine::new(&lib, "T27_SYS");
    for b in ["EXAMINE", "DEPOSIT", "STEP", "RESET"] {
        m.set(b, -1);
    }
    m.set("RUN", -1);
    press(&mut m, "RESET");

    // EXAMINE 0, then DEPOSIT the countdown program word by word.
    m.set("ADDR", 0);
    press(&mut m, "EXAMINE");
    assert_eq!(m.get("PC"), 0);
    let program = [140, 275, 0, -27, -27, 324, 161, 301];
    for (i, &word) in program.iter().enumerate() {
        m.set("DATA", word);
        press(&mut m, "DEPOSIT");
        assert_eq!(m.get("PC"), i as i32 + 1, "PC advances after DEPOSIT");
    }

    // EXAMINE 0 shows the first word, then run.
    press(&mut m, "EXAMINE");
    assert_eq!(m.get("WORD"), 140);
    m.set("RUN", 1);
    let outs = m.run(80);
    assert_eq!(outs.last(), Some(&1));
    assert!(outs.ends_with(&[5, 4, 3, 2, 1]), "{outs:?}");
    assert_eq!(m.get("PC"), 5);
}
