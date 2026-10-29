//! Sequential behaviour of the storage chips in `examples/storage.dtl`:
//! latch, edge-triggered flip-flop and registers. Every test runs with
//! several seeds, because the simulator orders feedback loops at random.
#![allow(clippy::expect_used, clippy::panic)]

use dtl_core::analysis::evaluate;
use dtl_core::netlist::compile;
use dtl_core::{ChipDescription, ChipLibrary, Simulator};

const STORAGE: &str = include_str!("../../../examples/storage.dtl");
const SEEDS: u64 = 20;

fn library() -> ChipLibrary {
    let mut lib = ChipLibrary::with_builtins();
    for c in compile(STORAGE, &lib).unwrap_or_else(|e| panic!("{e:?}")) {
        lib.insert(c);
    }
    lib
}

/// Applies input vectors and reads the first output after each settles.
struct Bench {
    sim: Simulator,
    chip: ChipDescription,
}

impl Bench {
    fn new(lib: &ChipLibrary, name: &str, seed: u64) -> Bench {
        let chip = lib.get(name).expect("chip").clone();
        let sim = Simulator::build(&chip, lib, seed).expect("build");
        Bench { sim, chip }
    }

    fn apply(&mut self, inputs: &[i32]) -> i32 {
        let (out, settled) = evaluate(&mut self.sim, &self.chip, inputs);
        assert!(settled, "{} did not settle for {inputs:?}", self.chip.name);
        let w = self.chip.output_pins[0].trit_count.get();
        out[0].value(w)
    }

    /// One full clock cycle (-1, 0, +1, 0) with the other inputs held;
    /// the clock is the last input. Returns the output after the cycle.
    fn cycle(&mut self, inputs: &[i32]) -> i32 {
        let mut v = inputs.to_vec();
        let mut out = 0;
        for clk in [-1, 0, 1, 0] {
            if let Some(last) = v.last_mut() {
                *last = clk;
            }
            out = self.apply(&v);
        }
        out
    }
}

#[test]
fn latch_is_transparent_only_while_enabled() {
    let lib = library();
    for seed in 0..SEEDS {
        let mut b = Bench::new(&lib, "D_LATCH", seed);
        for d in [-1, 0, 1, 1, -1, 0] {
            assert_eq!(b.apply(&[d, 1]), d, "transparent, seed {seed}");
            // Close first, then change D: the latch keeps d.
            for en in [-1, 0] {
                assert_eq!(b.apply(&[d, en]), d, "closes on d, seed {seed}");
                for other in [-1, 0, 1] {
                    assert_eq!(b.apply(&[other, en]), d, "holds with EN={en}, seed {seed}");
                }
            }
        }
    }
}

#[test]
fn flipflop_changes_only_when_the_clock_reaches_plus_one() {
    let lib = library();
    for seed in 0..SEEDS {
        let mut b = Bench::new(&lib, "D_FLIPFLOP", seed);
        let mut q = b.cycle(&[0, 0]);
        assert_eq!(q, 0, "seed {seed}");
        for d in [1, -1, 0, 1, 0, -1, -1, 1] {
            // CLK = -1: the master takes D, the output does not move.
            assert_eq!(b.apply(&[d, -1]), q, "master phase, seed {seed}");
            assert_eq!(b.apply(&[d, 0]), q, "dead phase, seed {seed}");
            // CLK = +1: the slave opens and Q becomes d.
            q = b.apply(&[d, 1]);
            assert_eq!(q, d, "captured, seed {seed}");
            // While CLK is +1 or 0, D can change freely.
            for other in [-1, 0, 1] {
                assert_eq!(b.apply(&[other, 1]), d, "slave phase ignores D, seed {seed}");
                assert_eq!(b.apply(&[other, 0]), d, "dead phase ignores D, seed {seed}");
            }
        }
    }
}

#[test]
fn register_loads_only_when_asked() {
    let lib = library();
    for seed in 0..SEEDS {
        let mut b = Bench::new(&lib, "REG1", seed);
        // Inputs: D, LOAD, CLK.
        assert_eq!(b.cycle(&[1, 1, 0]), 1, "load +1, seed {seed}");
        assert_eq!(b.cycle(&[-1, -1, 0]), 1, "LOAD=-1 keeps, seed {seed}");
        assert_eq!(b.cycle(&[-1, 0, 0]), 1, "LOAD=0 keeps, seed {seed}");
        assert_eq!(b.cycle(&[0, 1, 0]), 0, "load 0, seed {seed}");
        assert_eq!(b.cycle(&[-1, 1, 0]), -1, "load -1, seed {seed}");
        assert_eq!(b.cycle(&[1, -1, 0]), -1, "keeps -1, seed {seed}");
    }
}

#[test]
fn wide_registers_hold_every_value() {
    let lib = library();
    for (name, half, step) in [("REG3", 13, 1), ("REG6", 364, 37)] {
        for seed in 0..4 {
            let mut b = Bench::new(&lib, name, seed);
            let mut v = -half;
            while v <= half {
                assert_eq!(b.cycle(&[v, 1, 0]), v, "{name} loads {v}, seed {seed}");
                assert_eq!(b.cycle(&[-v, -1, 0]), v, "{name} holds {v}, seed {seed}");
                v += step;
            }
        }
    }
}
