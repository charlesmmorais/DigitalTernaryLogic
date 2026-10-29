//! The simulation engine.
//!
//! A port of Digital Logic Sim's simulator to balanced ternary. The algorithm
//! is unchanged:
//!
//! 1. Player-controlled input pins push their state to the pins they drive.
//! 2. Every subchip whose inputs have all arrived this step is processed.
//! 3. Its outputs are pushed on, and steps 2–3 repeat.
//! 4. If chips remain but none is ready (a feedback loop such as a latch),
//!    one of them is processed anyway, picked at random, and the loop resumes.
//!
//! The order found in step 2–4 is remembered, so later steps just walk the
//! chips in that order. Every 100 steps some neighbouring chips that were not
//! ready may swap, so race conditions do not always resolve the same way.
//!
//! Chips and pins live in two arenas and refer to each other by index, which
//! keeps the hot loop free of reference counting and of `unsafe`.

use std::fmt;

use crate::builtins::{self, ADDRESS_SPACE, ADDRESS_TRITS};
use crate::chip_type::ChipType;
use crate::description::{ChipDescription, PinAddress};
use crate::library::ChipLibrary;
use crate::trit::{PinState, Trit, gate};

/// Deepest chip nesting accepted when building a simulation.
pub const MAX_NESTING: usize = 128;

/// Sentinel for "this pin has not received input yet".
const NO_FRAME: u64 = u64::MAX;

/// Error building a simulation from a description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildError {
    /// A subchip names a chip the library does not have.
    MissingChip(String),
    /// Chips are nested deeper than [`MAX_NESTING`] (or contain themselves).
    TooDeep(String),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BuildError::MissingChip(n) => write!(f, "chip '{n}' is not in the library"),
            BuildError::TooDeep(n) => write!(f, "chip '{n}' is nested too deeply (or contains itself)"),
        }
    }
}

impl std::error::Error for BuildError {}

/// Index of a chip in the simulator's arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChipRef(u32);

#[derive(Clone, Debug)]
struct SimPin {
    id: i32,
    owner: u32,
    is_input: bool,
    state: PinState,
    targets: Vec<u32>,
    last_frame: u64,
    num_input_connections: u32,
    num_received: u32,
}

#[derive(Clone, Debug)]
struct SimChip {
    chip_type: ChipType,
    id: i32,
    inputs: Vec<u32>,
    outputs: Vec<u32>,
    subchips: Vec<u32>,
    internal: Vec<u32>,
    num_connected_inputs: u32,
    num_inputs_ready: u32,
}

/// Small, fast PCG-style generator. Seedable, so runs can be reproduced.
#[derive(Clone, Debug)]
struct Rng(u64);

impl Rng {
    fn next_u32(&mut self) -> u32 {
        // PCG-XSH-RR
        let old = self.0;
        self.0 = old.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rot = (old >> 59) as u32;
        xorshifted.rotate_right(rot)
    }

    fn bool(&mut self) -> bool {
        self.next_u32() & 1 == 1
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            ((self.next_u32() as u64 * n as u64) >> 32) as usize
        }
    }
}

/// A note requested by a buzzer during the last step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note {
    /// Pitch index, `0..729`.
    pub pitch: u32,
    /// Volume, `0..27`.
    pub volume: u32,
}

/// A running simulation of one chip and everything inside it.
#[derive(Clone, Debug)]
pub struct Simulator {
    chips: Vec<SimChip>,
    pins: Vec<SimPin>,
    root: u32,
    frame: u64,
    /// Simulation steps per clock half-period. 0 stops the clock.
    pub steps_per_clock_transition: u32,
    needs_order_pass: bool,
    can_reorder: bool,
    rng: Rng,
    keys_held: [bool; 128],
    notes: Vec<Note>,
}

impl Simulator {
    /// A simulation of an empty chip (no pins, no subchips).
    pub fn empty() -> Simulator {
        Simulator {
            chips: vec![SimChip {
                chip_type: ChipType::Custom,
                id: -1,
                inputs: Vec::new(),
                outputs: Vec::new(),
                subchips: Vec::new(),
                internal: Vec::new(),
                num_connected_inputs: 0,
                num_inputs_ready: 0,
            }],
            pins: Vec::new(),
            root: 0,
            frame: 0,
            steps_per_clock_transition: 250,
            needs_order_pass: true,
            can_reorder: false,
            rng: Rng(0x853c_49e6_748f_ea9b),
            keys_held: [false; 128],
            notes: Vec::new(),
        }
    }

    /// Builds a simulation of `desc`. The seed fixes every random choice
    /// (race outcomes, initial RAM contents), so equal seeds give equal runs.
    pub fn build(desc: &ChipDescription, library: &ChipLibrary, seed: u64) -> Result<Simulator, BuildError> {
        let mut sim = Simulator {
            chips: Vec::new(),
            pins: Vec::new(),
            root: 0,
            frame: 0,
            steps_per_clock_transition: 250,
            needs_order_pass: true,
            can_reorder: false,
            rng: Rng(seed ^ 0x853c_49e6_748f_ea9b),
            keys_held: [false; 128],
            notes: Vec::new(),
        };
        sim.root = sim.build_chip(desc, library, -1, None, 0)?;
        Ok(sim)
    }

    fn build_chip(
        &mut self,
        desc: &ChipDescription,
        library: &ChipLibrary,
        id: i32,
        internal_data: Option<&[u32]>,
        depth: usize,
    ) -> Result<u32, BuildError> {
        if depth > MAX_NESTING {
            return Err(BuildError::TooDeep(desc.name.clone()));
        }
        let mut subchips = Vec::with_capacity(desc.sub_chips.len());
        for s in &desc.sub_chips {
            let full = library
                .get(&s.name)
                .ok_or_else(|| BuildError::MissingChip(s.name.clone()))?;
            subchips.push(self.build_chip(full, library, s.id, s.internal_data.as_deref(), depth + 1)?);
        }

        let index = self.chips.len() as u32;
        let internal = self.initial_internal_state(desc.chip_type, internal_data);
        self.chips.push(SimChip {
            chip_type: desc.chip_type,
            id,
            inputs: Vec::new(),
            outputs: Vec::new(),
            subchips,
            internal,
            num_connected_inputs: 0,
            num_inputs_ready: 0,
        });
        for p in &desc.input_pins {
            self.add_pin_to(index, p.id, true);
        }
        for p in &desc.output_pins {
            self.add_pin_to(index, p.id, false);
        }
        for w in &desc.wires {
            self.connect(index, w.source_pin_address, w.target_pin_address);
        }
        Ok(index)
    }

    fn initial_internal_state(&mut self, t: ChipType, data: Option<&[u32]>) -> Vec<u32> {
        let len = match t {
            // display buffer, back buffer, last clock state
            ChipType::DisplayRgb | ChipType::DisplayDot => ADDRESS_SPACE * 2 + 1,
            // memory, last clock state
            ChipType::Ram6Trit => ADDRESS_SPACE + 1,
            // pressed flag (runtime only, never saved)
            ChipType::Button => 1,
            _ => 0,
        };
        if t == ChipType::Ram6Trit {
            // Memory powers up holding random values, as in the binary simulator.
            let half = (ADDRESS_SPACE as i32 - 1) / 2;
            let mut v: Vec<u32> = (0..ADDRESS_SPACE)
                .map(|_| {
                    let r = self.rng.below(ADDRESS_SPACE) as i32 - half;
                    PinState::from_value(r, ADDRESS_TRITS).to_word()
                })
                .collect();
            v.push(0);
            return v;
        }
        if len > 0 {
            return vec![0; len];
        }
        let default = builtins::default_internal_data(t);
        match (data, default) {
            (Some(d), Some(mut def)) => {
                // Keep the expected length even if the saved data is short or long.
                for (dst, src) in def.iter_mut().zip(d) {
                    *dst = *src;
                }
                def
            }
            (Some(d), None) => d.to_vec(),
            (None, Some(def)) => def,
            (None, None) => Vec::new(),
        }
    }

    fn add_pin_to(&mut self, chip: u32, id: i32, is_input: bool) {
        let index = self.pins.len() as u32;
        self.pins.push(SimPin {
            id,
            owner: chip,
            is_input,
            state: PinState::DISCONNECTED,
            targets: Vec::new(),
            last_frame: NO_FRAME,
            num_input_connections: 0,
            num_received: 0,
        });
        let c = &mut self.chips[chip as usize];
        if is_input {
            c.inputs.push(index)
        } else {
            c.outputs.push(index)
        }
    }

    /// Finds a pin by address inside `chip`: a subchip pin, or one of the
    /// chip's own dev pins. Also returns the subchip that owns it.
    fn find_pin(&self, chip: u32, address: PinAddress) -> Option<(u32, Option<u32>)> {
        let c = &self.chips[chip as usize];
        for &s in &c.subchips {
            let sub = &self.chips[s as usize];
            if sub.id == address.owner {
                let pin = sub
                    .inputs
                    .iter()
                    .chain(&sub.outputs)
                    .find(|&&p| self.pins[p as usize].id == address.pin)?;
                return Some((*pin, Some(s)));
            }
        }
        c.inputs
            .iter()
            .chain(&c.outputs)
            .find(|&&p| self.pins[p as usize].id == address.owner)
            .map(|&p| (p, None))
    }

    fn connect(&mut self, chip: u32, source: PinAddress, target: PinAddress) {
        // A missing pin happens when a chip was edited after being used
        // elsewhere: the wire is ignored, as in the original.
        let (Some((src, _)), Some((dst, dst_chip))) = (self.find_pin(chip, source), self.find_pin(chip, target)) else {
            return;
        };
        self.pins[src as usize].targets.push(dst);
        let t = &mut self.pins[dst as usize];
        t.num_input_connections += 1;
        if t.num_input_connections == 1 && dst_chip.is_some() {
            let owner = t.owner;
            self.chips[owner as usize].num_connected_inputs += 1;
        }
    }

    fn disconnect(&mut self, chip: u32, source: PinAddress, target: PinAddress) {
        let (Some((src, _)), Some((dst, dst_chip))) = (self.find_pin(chip, source), self.find_pin(chip, target)) else {
            return;
        };
        self.unlink(src, dst, dst_chip.is_some());
    }

    fn unlink(&mut self, src: u32, dst: u32, dst_is_subchip_pin: bool) {
        let targets = &mut self.pins[src as usize].targets;
        let Some(i) = targets.iter().position(|&t| t == dst) else {
            return;
        };
        targets.remove(i);
        let t = &mut self.pins[dst as usize];
        t.num_input_connections = t.num_input_connections.saturating_sub(1);
        if t.num_input_connections == 0 {
            t.state = PinState::DISCONNECTED;
            if dst_is_subchip_pin {
                let owner = t.owner;
                let c = &mut self.chips[owner as usize];
                c.num_connected_inputs = c.num_connected_inputs.saturating_sub(1);
            }
        }
    }

    // ---------------------------------------------------------------------
    // Editing (applied to the root chip, the one being edited)
    // ---------------------------------------------------------------------

    /// Adds a subchip to the root chip.
    pub fn add_subchip(
        &mut self,
        desc: &ChipDescription,
        library: &ChipLibrary,
        id: i32,
        internal_data: Option<&[u32]>,
    ) -> Result<(), BuildError> {
        let s = self.build_chip(desc, library, id, internal_data, 1)?;
        let root = self.root as usize;
        self.chips[root].subchips.push(s);
        self.needs_order_pass = true;
        Ok(())
    }

    /// Removes a subchip of the root chip, along with any wire touching it.
    pub fn remove_subchip(&mut self, id: i32) {
        let root = self.root;
        let Some(pos) = self.chips[root as usize]
            .subchips
            .iter()
            .position(|&s| self.chips[s as usize].id == id)
        else {
            return;
        };
        let s = self.chips[root as usize].subchips.remove(pos);
        let sub = self.chips[s as usize].clone();
        // Wires leaving the removed chip.
        for &out in &sub.outputs {
            for dst in self.pins[out as usize].targets.clone() {
                let to_subchip = self.pins[dst as usize].owner != root;
                self.unlink(out, dst, to_subchip);
            }
        }
        // Wires entering it.
        let sources: Vec<u32> = self.chips[root as usize]
            .inputs
            .iter()
            .copied()
            .chain(
                self.chips[root as usize]
                    .subchips
                    .iter()
                    .flat_map(|&c| self.chips[c as usize].outputs.clone()),
            )
            .collect();
        for src in sources {
            for &inp in &sub.inputs {
                while self.pins[src as usize].targets.contains(&inp) {
                    self.unlink(src, inp, true);
                }
            }
        }
        self.needs_order_pass = true;
    }

    /// Adds a wire inside the root chip.
    pub fn add_connection(&mut self, source: PinAddress, target: PinAddress) {
        self.connect(self.root, source, target);
        self.needs_order_pass = true;
    }

    /// Removes one wire inside the root chip.
    pub fn remove_connection(&mut self, source: PinAddress, target: PinAddress) {
        self.disconnect(self.root, source, target);
        self.needs_order_pass = true;
    }

    /// Adds a dev pin to the root chip.
    pub fn add_dev_pin(&mut self, id: i32, is_input: bool) {
        self.add_pin_to(self.root, id, is_input);
        self.needs_order_pass = true;
    }

    /// Removes a dev pin from the root chip, along with its wires.
    pub fn remove_dev_pin(&mut self, id: i32) {
        let root = self.root;
        let address = PinAddress::dev_pin(id);
        let Some((pin, _)) = self.find_pin(root, address) else {
            return;
        };
        for dst in self.pins[pin as usize].targets.clone() {
            let to_subchip = self.pins[dst as usize].owner != root;
            self.unlink(pin, dst, to_subchip);
        }
        let subs = self.chips[root as usize].subchips.clone();
        for s in subs {
            for out in self.chips[s as usize].outputs.clone() {
                while self.pins[out as usize].targets.contains(&pin) {
                    self.unlink(out, pin, false);
                }
            }
        }
        let c = &mut self.chips[root as usize];
        c.inputs.retain(|&p| p != pin);
        c.outputs.retain(|&p| p != pin);
        self.needs_order_pass = true;
    }

    /// Replaces the saved data of a root subchip (ROM contents, key, pulse width).
    pub fn set_internal_data(&mut self, id: i32, data: &[u32]) {
        if let Some(s) = self.subchip(id) {
            let internal = &mut self.chips[s as usize].internal;
            for (dst, src) in internal.iter_mut().zip(data) {
                *dst = *src;
            }
        }
    }

    fn subchip(&self, id: i32) -> Option<u32> {
        self.chips[self.root as usize]
            .subchips
            .iter()
            .copied()
            .find(|&s| self.chips[s as usize].id == id)
    }

    // ---------------------------------------------------------------------
    // Inputs and state queries
    // ---------------------------------------------------------------------

    /// Sets a player-controlled input pin of the root chip.
    pub fn set_dev_input(&mut self, id: i32, state: PinState) {
        if let Some((p, _)) = self.find_pin(self.root, PinAddress::dev_pin(id)) {
            self.pins[p as usize].state = state;
        }
    }

    /// Marks a keyboard key (ASCII, upper case) as held or released.
    pub fn set_key(&mut self, key: char, held: bool) {
        if let Some(k) = self.keys_held.get_mut(key.to_ascii_uppercase() as usize) {
            *k = held;
        }
    }

    /// Presses or releases a BUTTON chip (anywhere in the hierarchy).
    /// Does nothing if `chip` is not a button.
    pub fn set_button(&mut self, chip: ChipRef, held: bool) {
        if let Some(c) = self.chips.get_mut(chip.0 as usize)
            && c.chip_type == ChipType::Button
            && let Some(v) = c.internal.first_mut()
        {
            *v = u32::from(held);
        }
    }

    /// The root chip.
    pub fn root(&self) -> ChipRef {
        ChipRef(self.root)
    }

    /// Subchip `id` of `chip`.
    pub fn child(&self, chip: ChipRef, id: i32) -> Option<ChipRef> {
        let c = self.chips.get(chip.0 as usize)?;
        c.subchips
            .iter()
            .copied()
            .find(|&s| self.chips[s as usize].id == id)
            .map(ChipRef)
    }

    /// Follows a path of subchip ids down from the root.
    pub fn chip_at(&self, path: &[i32]) -> Option<ChipRef> {
        path.iter().try_fold(self.root(), |c, &id| self.child(c, id))
    }

    /// State of a pin addressed inside `chip`.
    pub fn pin_state(&self, chip: ChipRef, address: PinAddress) -> Option<PinState> {
        if chip.0 as usize >= self.chips.len() {
            return None;
        }
        self.find_pin(chip.0, address).map(|(p, _)| self.pins[p as usize].state)
    }

    /// States of a chip's own pins, by pin id.
    pub fn own_pins(&self, chip: ChipRef) -> impl Iterator<Item = (i32, PinState)> + '_ {
        self.chips
            .get(chip.0 as usize)
            .into_iter()
            .flat_map(|c| c.inputs.iter().chain(&c.outputs))
            .map(|&p| (self.pins[p as usize].id, self.pins[p as usize].state))
    }

    /// Internal memory of a chip (display buffers, RAM, ROM...).
    pub fn internal(&self, chip: ChipRef) -> &[u32] {
        self.chips.get(chip.0 as usize).map_or(&[], |c| &c.internal)
    }

    /// Kind of a chip.
    pub fn chip_type(&self, chip: ChipRef) -> Option<ChipType> {
        self.chips.get(chip.0 as usize).map(|c| c.chip_type)
    }

    /// A fingerprint of every pin and memory value in the simulation. It
    /// changes whenever anything anywhere changes, so equal fingerprints on
    /// consecutive steps mean the whole circuit has settled.
    pub fn fingerprint(&self) -> u64 {
        // FNV-1a over pin states and internal memory.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0100_0000_01b3);
        };
        for p in &self.pins {
            mix(p.state.to_word() as u64 | (u64::from(p.state.z()) << 32));
        }
        for c in &self.chips {
            for &v in &c.internal {
                mix(u64::from(v));
            }
        }
        h
    }

    /// Number of steps run so far.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Notes requested by buzzers during the last step.
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    // ---------------------------------------------------------------------
    // Stepping
    // ---------------------------------------------------------------------

    /// Runs one simulation step.
    pub fn step(&mut self) {
        self.frame += 1;
        self.can_reorder = self.frame.is_multiple_of(100);
        self.notes.clear();
        if self.needs_order_pass {
            self.step_chip_reorder(self.root);
            self.needs_order_pass = false;
        } else {
            self.step_chip(self.root);
        }
    }

    fn propagate(&mut self, pin: u32) {
        let n = self.pins[pin as usize].targets.len();
        let state = self.pins[pin as usize].state;
        for i in 0..n {
            let target = self.pins[pin as usize].targets[i];
            self.receive(target, state);
        }
    }

    fn receive(&mut self, pin: u32, source: PinState) {
        let frame = self.frame;
        let coin = self.rng.bool();
        let p = &mut self.pins[pin as usize];
        if p.last_frame != frame {
            p.last_frame = frame;
            p.num_received = 0;
        }
        p.state = if p.num_received > 0 {
            // Conflicting drivers: pick MAX or MIN at random.
            p.state.resolve(source, coin)
        } else {
            source
        };
        p.num_received += 1;
        if p.is_input && p.num_received == p.num_input_connections {
            let owner = p.owner;
            self.chips[owner as usize].num_inputs_ready += 1;
        }
    }

    fn propagate_inputs(&mut self, chip: u32) {
        for i in 0..self.chips[chip as usize].inputs.len() {
            let p = self.chips[chip as usize].inputs[i];
            self.propagate(p);
        }
    }

    fn propagate_outputs(&mut self, chip: u32) {
        for i in 0..self.chips[chip as usize].outputs.len() {
            let p = self.chips[chip as usize].outputs[i];
            self.propagate(p);
        }
        self.chips[chip as usize].num_inputs_ready = 0;
    }

    fn is_ready(&self, chip: u32) -> bool {
        let c = &self.chips[chip as usize];
        c.num_inputs_ready == c.num_connected_inputs
    }

    // Subchips are kept in reverse order of visit.
    fn step_chip(&mut self, chip: u32) {
        self.propagate_inputs(chip);
        let n = self.chips[chip as usize].subchips.len();
        for i in (0..n).rev() {
            let mut next = self.chips[chip as usize].subchips[i];
            if self.can_reorder && i > 0 && !self.is_ready(next) && self.rng.bool() {
                let other = self.chips[chip as usize].subchips[i - 1];
                if !self.chips[other as usize].chip_type.is_bus_origin() {
                    self.chips[chip as usize].subchips.swap(i, i - 1);
                    next = other;
                }
            }
            self.process(next);
        }
    }

    fn step_chip_reorder(&mut self, chip: u32) {
        self.propagate_inputs(chip);
        let mut remaining = self.chips[chip as usize].subchips.len();
        while remaining > 0 {
            let i = self.choose_next(chip, remaining);
            let subs = &mut self.chips[chip as usize].subchips;
            subs.swap(i, remaining - 1);
            let next = subs[remaining - 1];
            remaining -= 1;
            if self.chips[next as usize].chip_type == ChipType::Custom {
                self.step_chip_reorder(next);
                self.propagate_outputs(next);
            } else {
                self.process(next);
            }
        }
    }

    fn process(&mut self, chip: u32) {
        if self.chips[chip as usize].chip_type == ChipType::Custom {
            self.step_chip(chip);
        } else {
            self.process_builtin(chip);
        }
        self.propagate_outputs(chip);
    }

    fn choose_next(&mut self, chip: u32, num: usize) -> usize {
        let subs = &self.chips[chip as usize].subchips;
        let mut non_bus_remaining = false;
        for (i, &s) in subs.iter().take(num).enumerate() {
            if self.is_ready(s) {
                return i;
            }
            non_bus_remaining |= !self.chips[s as usize].chip_type.is_bus_origin();
        }
        // Nothing is ready: pick at random, leaving buses for last.
        let mut i = self.rng.below(num);
        if non_bus_remaining {
            for _ in 0..num {
                let s = self.chips[chip as usize].subchips[i];
                if !self.chips[s as usize].chip_type.is_bus_origin() {
                    break;
                }
                i = (i + 1) % num;
            }
        }
        i
    }

    fn input(&self, chip: &SimChip, i: usize) -> PinState {
        chip.inputs
            .get(i)
            .map_or(PinState::DISCONNECTED, |&p| self.pins[p as usize].state)
    }

    fn set_output(&mut self, chip: u32, i: usize, state: PinState) {
        if let Some(&p) = self.chips[chip as usize].outputs.get(i) {
            self.pins[p as usize].state = state;
        }
    }

    fn process_builtin(&mut self, chip: u32) {
        let c = &self.chips[chip as usize];
        let t = c.chip_type;
        let a = self.input(c, 0);
        let b = self.input(c, 1);
        match t {
            ChipType::Min => self.set_output(chip, 0, gate::min(a, b).masked(1)),
            ChipType::Max => self.set_output(chip, 0, gate::max(a, b).masked(1)),
            ChipType::Neg => self.set_output(chip, 0, gate::neg(a).masked(1)),
            ChipType::Pti => self.set_output(chip, 0, gate::pti(a).masked(1)),
            ChipType::Nti => self.set_output(chip, 0, gate::nti(a).masked(1)),
            ChipType::Clock => {
                // Two non-overlapping phases in one trit: +1, 0, -1, 0, ...
                // (0 separates the -1 and +1 phases; a stopped clock is -1).
                let n = self.steps_per_clock_transition as u64;
                let t = match (n != 0).then(|| (self.frame / n) % 4) {
                    Some(0) => Trit::Pos,
                    Some(2) | None => Trit::Neg,
                    _ => Trit::Zero,
                };
                self.set_output(chip, 0, PinState::single(t));
            }
            ChipType::Pulse => self.process_pulse(chip, a),
            ChipType::TriStateBuffer => {
                let out = if b.first_is_pos() { a } else { PinState::DISCONNECTED };
                self.set_output(chip, 0, out);
            }
            ChipType::Button => {
                let held = c.internal.first().is_some_and(|&v| v == 1);
                self.set_output(chip, 0, PinState::single(if held { Trit::Pos } else { Trit::Neg }));
            }
            ChipType::Key => {
                let key = c.internal.first().copied().unwrap_or(0);
                let held = self.keys_held.get(key as usize).copied().unwrap_or(false);
                self.set_output(chip, 0, PinState::single(if held { Trit::Pos } else { Trit::Neg }));
            }
            // Merge / split: index 0 is the most significant (top) pin.
            ChipType::Split3To1 => {
                for i in 0..3 {
                    self.set_output(chip, i, a.slice(2 - i as u32, 1));
                }
            }
            ChipType::Split6To1 => {
                for i in 0..6 {
                    self.set_output(chip, i, a.slice(5 - i as u32, 1));
                }
            }
            ChipType::Split6To3 => {
                self.set_output(chip, 0, a.slice(3, 3));
                self.set_output(chip, 1, a.slice(0, 3));
            }
            ChipType::Merge1To3 | ChipType::Merge1To6 => {
                // Input 0 is the most significant trit.
                let n: usize = if t == ChipType::Merge1To3 { 3 } else { 6 };
                let (mut pos, mut neg, mut z) = (0u16, 0u16, 0u16);
                for i in 0..n {
                    let s = self.input(c, i);
                    let shift = n - 1 - i;
                    pos |= (s.pos() & 1) << shift;
                    neg |= (s.neg() & 1) << shift;
                    z |= (s.z() & 1) << shift;
                }
                self.set_output(chip, 0, PinState::from_planes(pos, neg, z));
            }
            ChipType::Merge3To6 => self.set_output(chip, 0, PinState::concat(b.slice(0, 3), 3, a.slice(0, 3), 3)),
            ChipType::Ram6Trit => self.process_ram(chip),
            ChipType::Rom729x12 => {
                let word = c.internal.get(a.address(ADDRESS_TRITS)).copied().unwrap_or(0);
                let data = PinState::from_word(word);
                self.set_output(chip, 0, data.slice(6, 6));
                self.set_output(chip, 1, data.slice(0, 6));
            }
            ChipType::DisplayRgb | ChipType::DisplayDot => self.process_pixel_display(chip),
            ChipType::Buzzer => {
                // Inputs are declared PITCH (id 1) then VOLUME (id 0).
                let pitch = a.address(6) as u32;
                let volume = b.address(3) as u32;
                self.notes.push(Note { pitch, volume });
            }
            t if t.is_bus_origin() => self.set_output(chip, 0, a),
            _ => {}
        }
    }

    fn process_pulse(&mut self, chip: u32, input: PinState) {
        let high = input.first_is_pos();
        let c = &mut self.chips[chip as usize];
        let [width, remaining, old] = match c.internal.as_mut_slice() {
            [w, r, o, ..] => [w, r, o],
            _ => return,
        };
        if *remaining == 0 && high && *old == 0 {
            *remaining = *width;
        }
        let out = if *remaining > 0 {
            *remaining -= 1;
            PinState::POS
        } else if input.any_disconnected(1) {
            PinState::DISCONNECTED
        } else {
            PinState::NEG
        };
        *old = u32::from(high);
        self.set_output(chip, 0, out);
    }

    fn process_ram(&mut self, chip: u32) {
        let c = &self.chips[chip as usize];
        let (address, data, write, reset, clock) = (
            self.input(c, 0),
            self.input(c, 1),
            self.input(c, 2),
            self.input(c, 3),
            self.input(c, 4),
        );
        let addr = address.address(ADDRESS_TRITS);
        let c = &mut self.chips[chip as usize];
        let rising = clock_edge(&mut c.internal, clock);
        if rising {
            if reset.first_is_pos() {
                for v in c.internal.iter_mut().take(ADDRESS_SPACE) {
                    *v = 0;
                }
            } else if write.first_is_pos()
                && let Some(v) = c.internal.get_mut(addr)
            {
                *v = data.masked(ADDRESS_TRITS).to_word();
            }
        }
        let out = PinState::from_word(c.internal.get(addr).copied().unwrap_or(0));
        self.set_output(chip, 0, out);
    }

    fn process_pixel_display(&mut self, chip: u32) {
        let c = &self.chips[chip as usize];
        let rgb = c.chip_type == ChipType::DisplayRgb;
        let address = self.input(c, 0);
        let (data, reset, write, refresh, clock) = if rgb {
            let colour = PinState::concat(
                PinState::concat(self.input(c, 1).slice(0, 3), 3, self.input(c, 2).slice(0, 3), 3),
                6,
                self.input(c, 3).slice(0, 3),
                3,
            );
            (
                colour,
                self.input(c, 4),
                self.input(c, 5),
                self.input(c, 6),
                self.input(c, 7),
            )
        } else {
            (
                self.input(c, 1).slice(0, 1),
                self.input(c, 2),
                self.input(c, 3),
                self.input(c, 4),
                self.input(c, 5),
            )
        };
        let addr = address.address(ADDRESS_TRITS);
        let c = &mut self.chips[chip as usize];
        if clock_edge(&mut c.internal, clock) {
            if reset.first_is_pos() {
                for v in c.internal.iter_mut().skip(ADDRESS_SPACE).take(ADDRESS_SPACE) {
                    *v = 0;
                }
            } else if write.first_is_pos()
                && let Some(v) = c.internal.get_mut(ADDRESS_SPACE + addr)
            {
                *v = data.to_word();
            }
            if refresh.first_is_pos() {
                c.internal.copy_within(ADDRESS_SPACE..ADDRESS_SPACE * 2, 0);
            }
        }
        let shown = PinState::from_word(c.internal.get(addr).copied().unwrap_or(0));
        if rgb {
            self.set_output(chip, 0, shown.slice(0, 3));
            self.set_output(chip, 1, shown.slice(3, 3));
            self.set_output(chip, 2, shown.slice(6, 3));
        } else {
            self.set_output(chip, 0, shown.slice(0, 1));
        }
    }
}

/// Detects a rising clock edge (into `+1`) using the last slot of `internal`.
fn clock_edge(internal: &mut [u32], clock: PinState) -> bool {
    let high = clock.first_is_pos();
    let Some(last) = internal.last_mut() else { return false };
    let rising = high && *last == 0;
    *last = u32::from(high);
    rising
}
