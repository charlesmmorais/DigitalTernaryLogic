#![allow(clippy::expect_used, clippy::type_complexity)]
//! End-to-end tests of the simulator, built from chip descriptions the same
//! way the editor builds them.

use dtl_core::builtins::ADDRESS_TRITS;
use dtl_core::project::Project;
use dtl_core::{
    ChipDescription, ChipLibrary, ChipType, Colour, NameDisplayLocation, PinAddress, PinColour, PinDescription,
    PinState, PinValueDisplayMode, Simulator, SubChipDescription, TritCount, Vec2, WireConnectionType, WireDescription,
};

/// Small helper to describe a chip in code.
struct Builder {
    chip: ChipDescription,
    next_id: i32,
}

impl Builder {
    fn new(name: &str) -> Builder {
        Builder {
            chip: ChipDescription {
                dtl_version: String::new(),
                name: name.into(),
                name_location: NameDisplayLocation::Centre,
                chip_type: ChipType::Custom,
                size: Vec2::new(1.0, 1.0),
                colour: Colour::rgb(0.5, 0.5, 0.5),
                input_pins: Vec::new(),
                output_pins: Vec::new(),
                sub_chips: Vec::new(),
                wires: Vec::new(),
                displays: Vec::new(),
            },
            next_id: 1,
        }
    }

    fn id(&mut self) -> i32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn pin(&mut self, name: &str, width: TritCount, input: bool) -> PinAddress {
        let id = self.id();
        let p = PinDescription {
            name: name.into(),
            id,
            position: Vec2::default(),
            trit_count: width,
            colour: PinColour::Red,
            value_display_mode: PinValueDisplayMode::Decimal,
        };
        if input {
            self.chip.input_pins.push(p)
        } else {
            self.chip.output_pins.push(p)
        }
        PinAddress::dev_pin(id)
    }

    fn input(&mut self, name: &str) -> PinAddress {
        self.pin(name, TritCount::T1, true)
    }

    fn output(&mut self, name: &str) -> PinAddress {
        self.pin(name, TritCount::T1, false)
    }

    /// Places `name` and returns its id.
    fn sub(&mut self, name: &str) -> i32 {
        let id = self.id();
        self.chip.sub_chips.push(SubChipDescription {
            name: name.into(),
            id,
            label: String::new(),
            position: Vec2::default(),
            rotation: 0,
            output_pin_colour_info: Vec::new(),
            internal_data: None,
        });
        id
    }

    fn wire(&mut self, from: PinAddress, to: PinAddress) {
        self.chip.wires.push(WireDescription {
            source_pin_address: from,
            target_pin_address: to,
            connection_type: WireConnectionType::ToPins,
            connected_wire_index: -1,
            connected_wire_segment_index: -1,
            points: Vec::new(),
        });
    }

    fn build(self) -> ChipDescription {
        self.chip
    }
}

fn t(v: i32) -> PinState {
    PinState::from_value(v, 1)
}

fn read(sim: &Simulator, pin: PinAddress) -> i32 {
    sim.pin_state(sim.root(), pin).map_or(99, |s| s.value(6))
}

/// MIN gate pin ids: inputs A (1) and B (0), output OUT (2).
const IN_B: i32 = 0;
const IN_A: i32 = 1;

/// Builds "NMIN" = NEG(MIN(a, b)), a ternary NAND.
fn nmin() -> ChipDescription {
    let mut b = Builder::new("NMIN");
    let a_in = b.input("A");
    let b_in = b.input("B");
    let out = b.output("OUT");
    let min = b.sub("MIN");
    let neg = b.sub("NEG");
    b.wire(a_in, PinAddress::new(min, IN_A));
    b.wire(b_in, PinAddress::new(min, IN_B));
    b.wire(PinAddress::new(min, 2), PinAddress::new(neg, 0));
    b.wire(PinAddress::new(neg, 1), out);
    b.build()
}

#[test]
fn basic_gates_through_dev_pins() {
    let lib = ChipLibrary::with_builtins();
    for (gate, f) in [("MIN", i32::min as fn(i32, i32) -> i32), ("MAX", i32::max)] {
        let mut b = Builder::new("T");
        let a_in = b.input("A");
        let b_in = b.input("B");
        let out = b.output("OUT");
        let g = b.sub(gate);
        b.wire(a_in, PinAddress::new(g, IN_A));
        b.wire(b_in, PinAddress::new(g, IN_B));
        b.wire(PinAddress::new(g, 2), out);
        let mut sim = Simulator::build(&b.build(), &lib, 1).expect("build");
        for x in -1..=1 {
            for y in -1..=1 {
                sim.set_dev_input(a_in.owner, t(x));
                sim.set_dev_input(b_in.owner, t(y));
                sim.step();
                assert_eq!(read(&sim, out), f(x, y), "{gate}({x},{y})");
            }
        }
    }
}

#[test]
fn unary_gates() {
    let lib = ChipLibrary::with_builtins();
    let cases: [(&str, fn(i32) -> i32); 3] = [
        ("NEG", |x| -x),
        ("PTI", |x| if x == 1 { -1 } else { 1 }),
        ("NTI", |x| if x == -1 { 1 } else { -1 }),
    ];
    for (gate, f) in cases {
        let mut b = Builder::new("T");
        let a_in = b.input("A");
        let out = b.output("OUT");
        let g = b.sub(gate);
        b.wire(a_in, PinAddress::new(g, 0));
        b.wire(PinAddress::new(g, 1), out);
        let mut sim = Simulator::build(&b.build(), &lib, 1).expect("build");
        for x in -1..=1 {
            sim.set_dev_input(a_in.owner, t(x));
            sim.step();
            assert_eq!(read(&sim, out), f(x), "{gate}({x})");
        }
    }
}

#[test]
fn nested_custom_chips() {
    let mut lib = ChipLibrary::with_builtins();
    lib.insert(nmin());
    // Use NMIN twice: NMIN(NMIN(a, b), NMIN(a, b)) = MIN(a, b).
    let mut b = Builder::new("TOP");
    let a_in = b.input("A");
    let b_in = b.input("B");
    let out = b.output("OUT");
    let n1 = b.sub("NMIN");
    let n2 = b.sub("NMIN");
    b.wire(a_in, PinAddress::new(n1, 1));
    b.wire(b_in, PinAddress::new(n1, 2));
    b.wire(PinAddress::new(n1, 3), PinAddress::new(n2, 1));
    b.wire(PinAddress::new(n1, 3), PinAddress::new(n2, 2));
    b.wire(PinAddress::new(n2, 3), out);
    let mut sim = Simulator::build(&b.build(), &lib, 7).expect("build");
    for x in -1..=1 {
        for y in -1..=1 {
            sim.set_dev_input(a_in.owner, t(x));
            sim.set_dev_input(b_in.owner, t(y));
            sim.step();
            assert_eq!(read(&sim, out), x.min(y), "MIN via NMIN({x},{y})");
        }
    }
}

/// A ternary latch: OUT = MAX(SET, MIN(OUT, KEEP)). Holds its value through
/// a feedback loop, the case that needs the random ordering pass.
#[test]
fn feedback_latch_holds_value() {
    let lib = ChipLibrary::with_builtins();
    let mut b = Builder::new("LATCH");
    let set = b.input("SET");
    let keep = b.input("KEEP");
    let out = b.output("OUT");
    let max = b.sub("MAX");
    let min = b.sub("MIN");
    b.wire(set, PinAddress::new(max, IN_A));
    b.wire(PinAddress::new(min, 2), PinAddress::new(max, IN_B));
    b.wire(PinAddress::new(max, 2), PinAddress::new(min, IN_A));
    b.wire(keep, PinAddress::new(min, IN_B));
    b.wire(PinAddress::new(max, 2), out);
    for seed in 0..20 {
        let mut sim = Simulator::build(&b.chip, &lib, seed).expect("build");
        // Clear: SET=-1, KEEP=-1 → OUT=-1.
        sim.set_dev_input(set.owner, t(-1));
        sim.set_dev_input(keep.owner, t(-1));
        for _ in 0..5 {
            sim.step();
        }
        assert_eq!(read(&sim, out), -1);
        // Set to +1, then release SET while KEEP=+1: value is held.
        sim.set_dev_input(keep.owner, t(1));
        sim.set_dev_input(set.owner, t(1));
        for _ in 0..5 {
            sim.step();
        }
        sim.set_dev_input(set.owner, t(-1));
        for _ in 0..250 {
            sim.step();
        }
        assert_eq!(read(&sim, out), 1, "seed {seed}");
    }
}

#[test]
fn same_seed_same_run() {
    let lib = ChipLibrary::with_builtins();
    let mut b = Builder::new("RAMTEST");
    let o = b.pin("OUT", TritCount::T6, false);
    let ram = b.sub("RAM-6");
    b.wire(PinAddress::new(ram, 5), o);
    let chip = b.build();
    let run = |seed| {
        let mut sim = Simulator::build(&chip, &lib, seed).expect("build");
        sim.step();
        read(&sim, o)
    };
    assert_eq!(run(42), run(42));
}

#[test]
fn ram_writes_on_rising_clock_edge() {
    let lib = ChipLibrary::with_builtins();
    let mut b = Builder::new("RAMTEST");
    let addr = b.pin("ADDR", TritCount::T6, true);
    let data = b.pin("DATA", TritCount::T6, true);
    let write = b.input("WRITE");
    let clock = b.input("CLOCK");
    let out = b.pin("OUT", TritCount::T6, false);
    let ram = b.sub("RAM-6");
    b.wire(addr, PinAddress::new(ram, 0));
    b.wire(data, PinAddress::new(ram, 1));
    b.wire(write, PinAddress::new(ram, 2));
    b.wire(clock, PinAddress::new(ram, 4));
    b.wire(PinAddress::new(ram, 5), out);
    let mut sim = Simulator::build(&b.build(), &lib, 3).expect("build");
    sim.set_dev_input(write.owner, t(1));
    for (a, v) in [(-364, 100), (0, -7), (364, 364)] {
        sim.set_dev_input(addr.owner, PinState::from_value(a, ADDRESS_TRITS));
        sim.set_dev_input(data.owner, PinState::from_value(v, 6));
        sim.set_dev_input(clock.owner, t(-1));
        sim.step();
        sim.set_dev_input(clock.owner, t(1));
        sim.step();
    }
    sim.set_dev_input(write.owner, t(-1));
    for (a, v) in [(-364, 100), (0, -7), (364, 364)] {
        sim.set_dev_input(addr.owner, PinState::from_value(a, ADDRESS_TRITS));
        sim.step();
        assert_eq!(read(&sim, out), v);
    }
}

#[test]
fn split_and_merge_round_trip() {
    let lib = ChipLibrary::with_builtins();
    let mut b = Builder::new("SM");
    let input = b.pin("IN", TritCount::T6, true);
    let out = b.pin("OUT", TritCount::T6, false);
    let top = b.pin("TOP", TritCount::T1, false);
    let split = b.sub("6-1TRIT");
    let merge = b.sub("1-6TRIT");
    b.wire(input, PinAddress::new(split, 0));
    for i in 0..6 {
        b.wire(PinAddress::new(split, 1 + i), PinAddress::new(merge, i));
    }
    b.wire(PinAddress::new(split, 1), top);
    b.wire(PinAddress::new(merge, 6), out);
    let mut sim = Simulator::build(&b.build(), &lib, 0).expect("build");
    for v in [-364, -100, 0, 1, 243, 364] {
        sim.set_dev_input(input.owner, PinState::from_value(v, 6));
        sim.step();
        assert_eq!(read(&sim, out), v);
        assert_eq!(read(&sim, top), PinState::from_value(v, 6).trit_or_zero(5).value());
    }
}

#[test]
fn tristate_buffers_share_a_wire() {
    let lib = ChipLibrary::with_builtins();
    let mut b = Builder::new("TRI");
    let a = b.input("A");
    let ea = b.input("EA");
    let c = b.input("C");
    let ec = b.input("EC");
    let out = b.output("OUT");
    let ba = b.sub("3-STATE BUFFER");
    let bc = b.sub("3-STATE BUFFER");
    b.wire(a, PinAddress::new(ba, 0));
    b.wire(ea, PinAddress::new(ba, 1));
    b.wire(c, PinAddress::new(bc, 0));
    b.wire(ec, PinAddress::new(bc, 1));
    b.wire(PinAddress::new(ba, 2), out);
    b.wire(PinAddress::new(bc, 2), out);
    let mut sim = Simulator::build(&b.build(), &lib, 0).expect("build");
    sim.set_dev_input(a.owner, t(1));
    sim.set_dev_input(c.owner, t(-1));
    for (en_a, en_c, expected) in [(1, -1, 1), (-1, 1, -1), (0, 0, 99)] {
        sim.set_dev_input(ea.owner, t(en_a));
        sim.set_dev_input(ec.owner, t(en_c));
        sim.step();
        let s = sim.pin_state(sim.root(), out).expect("pin");
        if expected == 99 {
            assert_eq!(s.trit(0), None, "both disabled: disconnected");
        } else {
            assert_eq!(s.value(1), expected);
        }
    }
}

#[test]
fn clock_alternates() {
    let lib = ChipLibrary::with_builtins();
    let mut b = Builder::new("CLK");
    let out = b.output("OUT");
    let clk = b.sub("CLOCK");
    b.wire(PinAddress::new(clk, 0), out);
    let mut sim = Simulator::build(&b.build(), &lib, 0).expect("build");
    sim.steps_per_clock_transition = 2;
    let mut seen = Vec::new();
    for _ in 0..6 {
        sim.step();
        seen.push(read(&sim, out));
    }
    assert_eq!(seen, [1, 0, 0, -1, -1, 0]);
}

#[test]
fn live_edits_match_a_fresh_build() {
    let lib = ChipLibrary::with_builtins();
    let mut b = Builder::new("EDIT");
    let a_in = b.input("A");
    let out = b.output("OUT");
    let chip = b.build();
    let mut sim = Simulator::build(&chip, &lib, 0).expect("build");
    let neg = lib.get("NEG").expect("NEG").clone();
    sim.add_subchip(&neg, &lib, 10, None).expect("add");
    sim.add_connection(a_in, PinAddress::new(10, 0));
    sim.add_connection(PinAddress::new(10, 1), out);
    sim.set_dev_input(a_in.owner, t(1));
    sim.step();
    assert_eq!(read(&sim, out), -1);
    sim.remove_subchip(10);
    sim.step();
    assert_eq!(sim.pin_state(sim.root(), out).and_then(|s| s.trit(0)), None);
}

#[test]
fn self_reference_is_rejected() {
    let mut lib = ChipLibrary::with_builtins();
    let mut b = Builder::new("LOOP");
    b.sub("LOOP");
    let chip = b.build();
    lib.insert(chip.clone());
    assert!(Simulator::build(&chip, &lib, 0).is_err());
    assert!(lib.uses("LOOP", "LOOP"));
}

#[test]
fn project_save_load_rename_delete() {
    let root = std::env::temp_dir().join(format!("dtl-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut p = Project::create(&root, "Test").expect("create");
    p.save_chip(nmin()).expect("save nmin");
    let mut user = Builder::new("USER: A/B");
    user.sub("NMIN");
    p.save_chip(user.build()).expect("save user");

    let (mut loaded, problems) = Project::load(p.dir()).expect("load");
    assert!(problems.is_empty(), "{problems:?}");
    assert!(loaded.library.get("nmin").is_some());
    assert!(loaded.library.get("USER: A/B").is_some());

    loaded.rename_chip("NMIN", "TNAND").expect("rename");
    let user = loaded.library.get("USER: A/B").expect("user");
    assert_eq!(user.sub_chips[0].name, "TNAND");

    loaded.delete_chip("TNAND").expect("delete");
    assert!(loaded.library.get("USER: A/B").expect("user").sub_chips.is_empty());
    let (again, _) = Project::load(loaded.dir()).expect("reload");
    assert!(again.library.get("TNAND").is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn button_is_high_only_while_held() {
    let lib = ChipLibrary::with_builtins();
    let mut b = Builder::new("PANEL");
    let out = b.output("OUT");
    let inner = b.sub("BUTTON");
    b.wire(PinAddress::new(inner, 0), out);
    let mut sim = Simulator::build(&b.build(), &lib, 0).expect("build");
    sim.step();
    assert_eq!(read(&sim, out), -1, "released");
    let button = sim.child(sim.root(), inner).expect("button");
    sim.set_button(button, true);
    sim.step();
    assert_eq!(read(&sim, out), 1, "held");
    sim.set_button(button, false);
    sim.step();
    assert_eq!(read(&sim, out), -1, "released again");
    // Pressing something that is not a button does nothing.
    sim.set_button(sim.root(), true);
}

#[test]
fn old_projects_gain_new_builtins() {
    let root = std::env::temp_dir().join(format!("dtl-test-old-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let p = Project::create(&root, "Old").expect("create");
    // Simulate a project saved before BUTTON existed.
    let file = p.dir().join("ProjectDescription.json");
    let text = std::fs::read_to_string(&file).expect("read");
    std::fs::write(&file, text.replace(",\n        \"BUTTON\"", "")).expect("write");
    assert!(!std::fs::read_to_string(&file).expect("read").contains("\"BUTTON\""));
    let (loaded, _) = Project::load(p.dir()).expect("load");
    assert!(
        loaded
            .description
            .chip_collections
            .iter()
            .any(|c| c.name == "IN/OUT" && c.chips.iter().any(|n| n == "BUTTON"))
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn chips_from_one_file_share_a_bottom_bar_group() {
    let root = std::env::temp_dir().join(format!("dtl-test-groups-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut p = Project::create(&root, "Groups").expect("create");
    let src = "chip ONE\n in A\n out Y\n Y = NEG(A)\nend\nchip TWO\n in A\n out Y\n Y = ONE(ONE(A))\nend\n";
    let chips = dtl_core::netlist::compile(src, &p.library).expect("compile");
    p.save_chips_from_file(chips, "pair").expect("save");
    let d = &p.description;
    assert!(d.starred_list.iter().any(|s| s.is_collection && s.name == "PAIR"));
    assert!(
        !d.starred_list
            .iter()
            .any(|s| !s.is_collection && (s.name == "ONE" || s.name == "TWO"))
    );
    let group = d.chip_collections.iter().find(|c| c.name == "PAIR").expect("group");
    assert_eq!(group.chips, ["ONE", "TWO"]);

    // A single-chip file goes to the shared CIRCUITS group.
    let one = dtl_core::netlist::compile("chip SOLO\n in A\n out Y\n Y = A\nend\n", &p.library).expect("solo");
    p.save_chips_from_file(one, "solo").expect("save solo");
    assert!(
        !p.description
            .starred_list
            .iter()
            .any(|s| !s.is_collection && s.name == "SOLO")
    );
    let shared = p
        .description
        .chip_collections
        .iter()
        .find(|c| c.name == "CIRCUITS")
        .expect("group");
    assert!(shared.chips.iter().any(|n| n == "SOLO"));

    // Organizing regroups chips saved one by one, using the Circuits files.
    let loose = dtl_core::netlist::compile(
        "chip L1\n in A\n out Y\n Y = A\nend\nchip L2\n in A\n out Y\n Y = A\nend\n",
        &p.library,
    )
    .expect("loose");
    for c in loose {
        p.save_chip(c).expect("save loose");
    }
    std::fs::create_dir_all(p.dir().join("Circuits")).expect("dir");
    std::fs::write(
        p.dir().join("Circuits/loose.dtl"),
        "chip L1\n in A\n out Y\n Y = A\nend\nchip L2\n in A\n out Y\n Y = A\nend\n",
    )
    .expect("write");
    assert!(
        p.organize_by_circuit_files()
            .expect("organize")
            .contains(&"LOOSE".to_string())
    );
    assert!(
        !p.description
            .starred_list
            .iter()
            .any(|s| !s.is_collection && s.name == "L1")
    );
    let _ = std::fs::remove_dir_all(&root);
}
