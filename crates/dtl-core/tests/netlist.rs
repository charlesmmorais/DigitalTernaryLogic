//! Tests of the `.dtl` text format.
#![allow(clippy::expect_used, clippy::panic)]

use dtl_core::analysis::{evaluate, truth_table};
use dtl_core::netlist::{compile, to_text};
use dtl_core::{ChipLibrary, ChipType, PinState, Simulator};

const ARITHMETIC: &str = include_str!("../../../examples/arithmetic.dtl");

fn library_with(src: &str) -> ChipLibrary {
    let mut lib = ChipLibrary::with_builtins();
    for c in compile(src, &lib).unwrap_or_else(|e| panic!("{e:?}")) {
        lib.insert(c);
    }
    lib
}

fn errors(src: &str) -> Vec<String> {
    match compile(src, &ChipLibrary::with_builtins()) {
        Ok(_) => Vec::new(),
        Err(e) => e.iter().map(ToString::to_string).collect(),
    }
}

#[test]
fn tnand_truth_table() {
    let lib = library_with("chip TNAND\n in A, B\n out OUT\n OUT = NEG(MIN(A, B))\nend\n");
    let chip = lib.get("TNAND").expect("chip");
    let rows = truth_table(chip, &lib).expect("table");
    assert_eq!(rows.len(), 9);
    for r in rows {
        let (a, b) = (r.inputs[0], r.inputs[1]);
        assert_eq!(r.outputs[0].value(1), -(a.min(b)));
    }
}

#[test]
fn ternary_full_adder_adds() {
    let lib = library_with(ARITHMETIC);
    let half = lib.get("HALF_ADD").expect("half");
    for r in truth_table(half, &lib).expect("table") {
        let (s, c) = (r.outputs[0].value(1), r.outputs[1].value(1));
        assert_eq!(s + 3 * c, r.inputs[0] + r.inputs[1], "{:?}", r.inputs);
    }
    let full = lib.get("FULL_ADD").expect("full");
    let rows = truth_table(full, &lib).expect("table");
    assert_eq!(rows.len(), 27);
    for r in rows {
        let (s, c) = (r.outputs[0].value(1), r.outputs[1].value(1));
        assert_eq!(s + 3 * c, r.inputs.iter().sum::<i32>(), "{:?}", r.inputs);
        assert!(r.settled);
    }
}

#[test]
fn round_trip_through_text_keeps_behaviour() {
    let lib = library_with(ARITHMETIC);
    let full = lib.get("FULL_ADD").expect("full").clone();
    let text = to_text(&full, &lib);
    let mut lib2 = lib.clone();
    lib2.remove("FULL_ADD");
    let again = compile(&text, &lib2).unwrap_or_else(|e| panic!("{e:?}\n{text}"));
    let a = truth_table(&full, &lib).expect("a");
    let b = truth_table(again.first().expect("chip"), &lib2).expect("b");
    assert_eq!(a, b, "{text}");
}

fn rev3(b: u16) -> u16 {
    ((b & 1) << 2) | (b & 2) | ((b >> 2) & 1)
}

#[test]
fn multi_trit_pins_and_constants() {
    let src = r#"
chip SWAP_ENDS
  in  X:3
  out Y:3, ONE
  s = 3-1TRIT(X)
  Y = 1-3TRIT(s."OUT 0", s."OUT 1", s."OUT 2")
  ONE = MAX(+1, X.0)
end
"#;
    // Inputs have no pins: check the message, then fix the source.
    let e = errors(src);
    assert!(e.iter().any(|m| m.contains("has no pins")), "{e:?}");
    let lib = library_with(&src.replace("MAX(+1, X.0)", "MAX(+1, s.0)"));
    let chip = lib.get("SWAP_ENDS").expect("chip");
    let mut sim = Simulator::build(chip, &lib, 0).expect("sim");
    for v in -13..=13 {
        let (out, settled) = evaluate(&mut sim, chip, &[v]);
        assert!(settled);
        let x = PinState::from_value(v, 3);
        let expected = PinState::from_planes(rev3(x.pos()), rev3(x.neg()), 0);
        assert_eq!(out[0], expected, "{v}");
        assert_eq!(out[1].value(1), 1);
    }
}

#[test]
fn feedback_latch_from_text() {
    let lib = library_with("chip LATCH\n in SET, KEEP\n out Q\n q = MAX(SET, MIN(q, KEEP))\n Q = q\nend\n");
    let chip = lib.get("LATCH").expect("latch");
    let mut sim = Simulator::build(chip, &lib, 3).expect("sim");
    assert_eq!(evaluate(&mut sim, chip, &[-1, -1]).0[0].value(1), -1);
    assert_eq!(evaluate(&mut sim, chip, &[1, 1]).0[0].value(1), 1);
    assert_eq!(evaluate(&mut sim, chip, &[-1, 1]).0[0].value(1), 1, "holds");
    assert_eq!(evaluate(&mut sim, chip, &[-1, -1]).0[0].value(1), -1, "clears");
}

#[test]
fn options_and_named_arguments() {
    let src = r#"
chip DEVICE
  in  ADDR:6, EN
  out HI:6, LO:6, K, P
  r = ROM(ADDR) with data=[5, -265720, 265720]
  HI = r."OUT B"
  LO = r."OUT A"
  k = KEY() with key=q
  b = TRISTATE("IN"=k, ENABLE=EN)
  K = b
  P = PULSE(EN) with width=3
end
"#;
    let lib = library_with(src);
    let chip = lib.get("DEVICE").expect("chip");
    let rom = chip.sub_chips.iter().find(|s| s.name.starts_with("ROM")).expect("rom");
    let words = rom.internal_data.as_ref().expect("data");
    assert_eq!(PinState::from_word(words[1]).value(12), -265_720);
    let key = chip.sub_chips.iter().find(|s| s.name == "KEY").expect("key");
    assert_eq!(key.internal_data.as_deref(), Some(&[u32::from('Q')][..]));
    let text = to_text(chip, &lib);
    assert!(text.contains("with data=[5, -265720, 265720]"), "{text}");
    assert!(text.contains("with key=Q"), "{text}");
    assert!(text.contains("with width=3"), "{text}");
}

#[test]
fn helpful_errors() {
    let cases = [
        ("chip A\n in X\n out Y\n Y = FOO(X)\nend\n", "unknown chip 'FOO'"),
        ("chip A\n in X\n out Y\n Y = MIN(X, Z)\nend\n", "unknown signal 'Z'"),
        ("chip A\n in X:3\n out Y\n Y = NEG(X)\nend\n", "width mismatch"),
        ("chip A\n in X\n out Y, Z\n Y = X\n Z = NEG(Y)\nend\n", "cannot be read"),
        ("chip A\n in X\n out Y\nend\n", "never assigned"),
        ("chip A\n in X\n out Y\n Y = MIN(X, X, X)\nend\n", "takes 2 input(s)"),
        ("chip A\n in X:6\n out Y\n r = ROM(X)\n Y = r\nend\n", "several outputs"),
        ("chip A\n in X\n out Y\n Y = NEG(X)\n", "has no 'end'"),
        ("chip MIN\n in X\n out Y\n Y = X\nend\n", "built-in"),
        ("chip A\n in X\n out Y\n Y = A(X)\nend\n", "cannot contain itself"),
    ];
    for (src, expected) in cases {
        let e = errors(src);
        assert!(e.iter().any(|m| m.contains(expected)), "expected '{expected}' in {e:?}");
    }
    let e = errors("chip A\n in X\n out Y\n Y = NEG(X)\n W = FOO()\nend\n");
    assert!(e.iter().any(|m| m.starts_with("line 5:")), "{e:?}");
}

#[test]
fn displays_are_shown_on_the_chip() {
    let lib = library_with("chip SHOW\n in A\n out O\n LED(A)\n O = A\nend\n");
    let chip = lib.get("SHOW").expect("chip");
    assert_eq!(chip.displays.len(), 1);
    let led = chip
        .sub_chips
        .iter()
        .find(|s| s.name == ChipType::DisplayLed.name())
        .expect("led");
    assert_eq!(chip.displays[0].sub_chip_id, led.id);
}

#[test]
fn buttons_in_text_show_on_the_chip() {
    let lib = library_with("chip PANEL\n out GO\n go = BUTTON()\n GO = go\nend\n");
    let chip = lib.get("PANEL").expect("chip");
    let button = chip.sub_chips.iter().find(|s| s.name == "BUTTON").expect("button");
    assert_eq!(button.label, "go");
    assert!(chip.displays.iter().any(|d| d.sub_chip_id == button.id));
}

#[test]
fn verify_spreads_its_examples() {
    let lib = library_with(ARITHMETIC);
    let half = lib.get("HALF_ADD").expect("half");
    // Wrong on purpose: fails wherever B is not 0 (6 of 9 combinations).
    let r = dtl_core::verify::verify(half, &lib, "S == A", 3).expect("verify");
    assert_eq!(r.combinations, 9);
    assert_eq!(r.failed, 6, "{r:?}");
    assert_eq!(r.failures.len(), 3);
    // First and last failing combinations are both shown.
    let first = &r.failures[0].values;
    let last = &r.failures[2].values;
    assert_ne!(first, last);
}

#[test]
fn recompiling_a_chip_keeps_its_pin_ids() {
    // A user chip wired to GATE's outputs must survive GATE gaining an input.
    let mut lib = library_with("chip GATE\n in A, B\n out MN, MX\n MN = MIN(A, B)\n MX = MAX(A, B)\nend\n");
    for c in compile(
        "chip USER\n in A, B\n out LO, HI\n g = GATE(A, B)\n LO = g.MN\n HI = g.MX\nend\n",
        &lib,
    )
    .expect("user")
    {
        lib.insert(c);
    }
    let before = lib.get("GATE").expect("gate").clone();
    // New version: an extra input first, outputs listed in the other order.
    let v2 = "chip GATE\n in EN, A, B\n out MX, MN\n MN = MIN(A, B)\n MX = MAX(MAX(A, B), MIN(EN, -1))\nend\n";
    for c in compile(v2, &lib).expect("gate v2") {
        lib.insert(c);
    }
    let after = lib.get("GATE").expect("gate");
    for p in before.input_pins.iter().chain(&before.output_pins) {
        assert_eq!(after.pin_by_name(&p.name).map(|q| q.id), Some(p.id), "{}", p.name);
    }
    // USER, compiled against the old GATE, still computes MIN and MAX.
    let user = lib.get("USER").expect("user");
    for r in truth_table(user, &lib).expect("table") {
        let (a, b) = (r.inputs[0], r.inputs[1]);
        assert_eq!(r.outputs[0].value(1), a.min(b));
        assert_eq!(r.outputs[1].value(1), a.max(b));
    }
}
