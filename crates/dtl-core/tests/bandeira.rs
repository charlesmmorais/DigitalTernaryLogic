//! Runs `examples/bandeira.dtl`: after one pass over the 729 pixels the RGB
//! display must show exactly what the ROM holds.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use dtl_core::analysis::evaluate;
use dtl_core::netlist::compile;
use dtl_core::{ChipLibrary, ChipType, PinState, Simulator};

const FLAG: &str = include_str!("../../../examples/bandeira.dtl");

#[test]
fn draws_the_rom_image() {
    let mut lib = ChipLibrary::with_builtins();
    for c in compile(FLAG, &lib).unwrap_or_else(|e| panic!("{e:?}")) {
        lib.insert(c);
    }
    let chip = lib.get("FLAG_DRAW").expect("chip").clone();
    let mut sim = Simulator::build(&chip, &lib, 3).expect("build");
    let sub = |t: ChipType| {
        chip.sub_chips
            .iter()
            .find(|s| lib.get(&s.name).is_some_and(|d| d.chip_type == t))
            .expect("sub-chip")
            .id
    };
    let (display_id, rom_id) = (sub(ChipType::DisplayRgb), sub(ChipType::Rom729x12));

    // 729 pixels plus a few cycles of margin.
    let mut last_addr = None;
    for _ in 0..735 {
        for clk in [-1, 0, 1, 0] {
            let (outs, settled) = evaluate(&mut sim, &chip, &[clk]);
            assert!(settled, "did not settle");
            let addr = outs[0].value(6);
            if let Some(prev) = last_addr
                && addr != prev
            {
                let next = if prev == 364 { -364 } else { prev + 1 };
                assert_eq!(addr, next, "counter skipped");
            }
            last_addr = Some(addr);
        }
    }

    let root = sim.root();
    let display = sim.internal(sim.child(root, display_id).expect("display")).to_vec();
    let rom = sim.internal(sim.child(root, rom_id).expect("rom")).to_vec();
    let value = |w: u32| PinState::from_word(w).value(9);
    for i in 0..729 {
        assert_eq!(value(display[i]), value(rom[i]), "pixel {i}");
    }
    // Spot checks against the picture: black corner, green edge, blue above the band.
    assert_eq!(value(display[0]), -13 - 27 * 13 - 729 * 13);
    assert_eq!(value(display[13 * 27]), -13 + 27 * 3 - 729 * 7);
    assert_eq!(value(display[10 * 27 + 13]), -13 - 27 * 8);
}
