//! A reference model of the T27 computer (`docs/T27.md`), used to check
//! that the specification and its example programs agree. A circuit built
//! from the spec should produce the same `OUT` values.
#![allow(clippy::panic)]

/// Wraps a value into the balanced range of `n` trits.
fn wrap(v: i32, n: u32) -> i32 {
    let m = 3i32.pow(n);
    let h = (m - 1) / 2;
    (v + h).rem_euclid(m) - h
}

/// Trit-wise MIN or MAX of two 3-trit values.
fn tritwise(a: i32, b: i32, f: fn(i32, i32) -> i32) -> i32 {
    let digits = |mut v: i32| {
        let mut d = [0; 3];
        for t in &mut d {
            let r = v.rem_euclid(3);
            *t = if r == 2 { -1 } else { r };
            v = (v - *t) / 3;
        }
        d
    };
    let (x, y) = (digits(a), digits(b));
    (0..3).rev().fold(0, |acc, i| acc * 3 + f(x[i], y[i]))
}

struct T27 {
    mem: [i32; 27],
    a: i32,
    pc: i32,
    out: Vec<i32>,
    run: bool,
    switches: i32,
}

impl T27 {
    fn new(program: &[(i32, i32)]) -> T27 {
        let mut mem = [0; 27];
        for &(addr, word) in program {
            mem[(addr + 13) as usize] = word;
        }
        T27 {
            mem,
            a: 0,
            pc: 0,
            out: Vec::new(),
            run: true,
            switches: 0,
        }
    }

    fn m(&self, a: i32) -> i32 {
        wrap(self.mem[(a + 13) as usize], 3)
    }

    /// Runs one instruction (fetch + execute).
    fn step(&mut self) {
        let word = self.mem[(self.pc + 13) as usize];
        let arg = wrap(word, 3);
        let op = (word - arg) / 27;
        self.pc = wrap(self.pc + 1, 3);
        match op {
            1 => self.a = self.m(arg),
            2 => self.mem[(arg + 13) as usize] = self.a,
            3 => self.a = wrap(self.a + self.m(arg), 3),
            4 => self.a = wrap(self.a - self.m(arg), 3),
            5 => self.a = arg,
            6 => self.a = wrap(self.a + arg, 3),
            7 => self.a = tritwise(self.a, self.m(arg), i32::min),
            8 => self.a = tritwise(self.a, self.m(arg), i32::max),
            9 => self.a = -self.a,
            10 => self.pc = arg,
            11 => self.pc = wrap(arg + self.a.signum(), 3),
            12 => self.out.push(self.a),
            13 => self.a = wrap(self.switches, 3),
            -1 => self.run = false,
            _ => {}
        }
    }

    fn run(&mut self, limit: usize) -> &[i32] {
        for _ in 0..limit {
            if !self.run {
                return &self.out;
            }
            self.step();
        }
        panic!("program did not halt within {limit} instructions");
    }
}

#[test]
fn count_down_from_five() {
    let program = [
        (0, 140),
        (1, 275),
        (2, 0),
        (3, -27),
        (4, -27),
        (5, 324),
        (6, 161),
        (7, 301),
    ];
    let mut m = T27::new(&program);
    assert_eq!(m.run(100), [5, 4, 3, 2, 1]);
    assert_eq!(m.pc, 5, "stops past the HLT at address 4");
}

#[test]
fn add_two_numbers() {
    let program = [(0, 26), (1, 79), (2, 324), (3, -27), (-1, 7), (-2, 4)];
    assert_eq!(T27::new(&program).run(10), [11]);
}

#[test]
fn arithmetic_wraps_and_tritwise_ops() {
    // LDI 13, ADI 1, OUT, HLT
    let program = [(0, 5 * 27 + 13), (1, 6 * 27 + 1), (2, 324), (3, -27)];
    assert_eq!(T27::new(&program).run(10), [-13]);
    // MIN/MAX are trit by trit: 5 = +--, 7 = +-+ ; MIN = +-- (5), MAX = +-+ (7)
    assert_eq!(tritwise(5, 7, i32::min), 5);
    assert_eq!(tritwise(5, 7, i32::max), 7);
    // 4 = ++, -4 = --: MIN = -- = -4, MAX = ++ = 4; 2 = +-, -2 = -+
    assert_eq!(tritwise(2, -2, i32::min), -4);
    assert_eq!(tritwise(2, -2, i32::max), 4);
}

#[test]
fn every_word_fits_six_trits() {
    for op in -13i32..=13 {
        for arg in -13..=13 {
            let w = op * 27 + arg;
            assert!(w.abs() <= 364);
            assert_eq!(wrap(w, 3), arg);
            assert_eq!((w - arg) / 27, op);
        }
    }
}
