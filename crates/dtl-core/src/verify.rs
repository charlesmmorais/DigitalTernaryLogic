//! Checking a combinational chip against a rule, for every input combination.
//!
//! A rule is an integer relation over pin names, e.g.
//! `S + 27*COUT == X + Y + CIN`. Several rules are separated by `;` or new
//! lines; all must hold. Values are balanced integers.
//!
//! Operators: `+ - *`, parentheses, `==` and `!=`. Functions:
//!
//! | Function | Value |
//! | --- | --- |
//! | `min(a, b, ..)`, `max(a, b, ..)` | smallest / largest |
//! | `sign(x)`, `abs(x)` | -1/0/+1; absolute value |
//! | `wrap(x, n)` | `x` wrapped into the balanced range of `n` trits |
//! | `tmin(a, b)`, `tmax(a, b)` | trit-by-trit MIN / MAX |
//! | `trit(x, i)` | trit `i` of `x` (0 = least significant) |
//! | `select(s, n, z, p)` | `n`, `z` or `p` for `s` < 0, = 0, > 0 |

use std::collections::BTreeMap;
use std::fmt;

use crate::analysis::evaluate;
use crate::description::ChipDescription;
use crate::library::ChipLibrary;
use crate::sim::Simulator;
use crate::trit::pow3;

/// Most input trits checked (3^10 = 59049 combinations).
pub const MAX_VERIFY_TRITS: u32 = 10;
/// Longest rule text accepted.
pub const MAX_RULE_BYTES: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
enum Expr {
    Num(i64),
    Pin(String),
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Clone, Debug, PartialEq)]
struct Rule {
    text: String,
    left: Expr,
    right: Expr,
    equal: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(i64),
    Name(String),
    Sym(&'static str),
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        match c {
            c if c.is_whitespace() => i += 1,
            '0'..='9' => {
                let start = i;
                while chars.get(i).is_some_and(char::is_ascii_digit) {
                    i += 1;
                }
                let text: String = chars.get(start..i).unwrap_or_default().iter().collect();
                out.push(Tok::Num(text.parse().map_err(|_| format!("number too large: {text}"))?));
            }
            c if c.is_alphabetic() || c == '_' => {
                let start = i;
                while chars.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_') {
                    i += 1;
                }
                out.push(Tok::Name(chars.get(start..i).unwrap_or_default().iter().collect()));
            }
            '"' => {
                let start = i + 1;
                i += 1;
                while chars.get(i).is_some_and(|&c| c != '"') {
                    i += 1;
                }
                if chars.get(i).is_none() {
                    return Err("unterminated quoted pin name".into());
                }
                out.push(Tok::Name(chars.get(start..i).unwrap_or_default().iter().collect()));
                i += 1;
            }
            '=' | '!' if chars.get(i + 1) == Some(&'=') => {
                out.push(Tok::Sym(if c == '=' { "==" } else { "!=" }));
                i += 2;
            }
            '+' => {
                out.push(Tok::Sym("+"));
                i += 1;
            }
            '-' => {
                out.push(Tok::Sym("-"));
                i += 1;
            }
            '*' => {
                out.push(Tok::Sym("*"));
                i += 1;
            }
            '(' => {
                out.push(Tok::Sym("("));
                i += 1;
            }
            ')' => {
                out.push(Tok::Sym(")"));
                i += 1;
            }
            ',' => {
                out.push(Tok::Sym(","));
                i += 1;
            }
            '=' => return Err(format!("single '=' at column {}: use '==' to compare", i + 1)),
            other => return Err(format!("unexpected character '{other}' at column {}", i + 1)),
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn eat(&mut self, sym: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Sym(s)) if *s == sym) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expr(&mut self, depth: usize) -> Result<Expr, String> {
        if depth > 64 {
            return Err("expression is nested too deeply".into());
        }
        let mut e = self.term(depth)?;
        loop {
            let op = if self.eat("+") {
                '+'
            } else if self.eat("-") {
                '-'
            } else {
                return Ok(e);
            };
            e = Expr::Bin(op, Box::new(e), Box::new(self.term(depth)?));
        }
    }

    fn term(&mut self, depth: usize) -> Result<Expr, String> {
        let mut e = self.unary(depth)?;
        while self.eat("*") {
            e = Expr::Bin('*', Box::new(e), Box::new(self.unary(depth)?));
        }
        Ok(e)
    }

    fn unary(&mut self, depth: usize) -> Result<Expr, String> {
        if self.eat("-") {
            return Ok(Expr::Neg(Box::new(self.unary(depth + 1)?)));
        }
        if self.eat("+") {
            return self.unary(depth + 1);
        }
        match self.toks.get(self.pos).cloned() {
            Some(Tok::Num(n)) => {
                self.pos += 1;
                Ok(Expr::Num(n))
            }
            Some(Tok::Name(n)) => {
                self.pos += 1;
                if self.eat("(") {
                    let mut args = Vec::new();
                    if !self.eat(")") {
                        loop {
                            args.push(self.expr(depth + 1)?);
                            if self.eat(")") {
                                break;
                            }
                            if !self.eat(",") {
                                return Err(format!("expected ',' or ')' in {n}(...)"));
                            }
                        }
                    }
                    Ok(Expr::Call(n.to_ascii_lowercase(), args))
                } else {
                    Ok(Expr::Pin(n))
                }
            }
            Some(Tok::Sym("(")) => {
                self.pos += 1;
                let e = self.expr(depth + 1)?;
                if !self.eat(")") {
                    return Err("missing ')'".into());
                }
                Ok(e)
            }
            Some(t) => Err(format!("unexpected {t:?}")),
            None => Err("unexpected end of rule".into()),
        }
    }
}

fn parse_rules(text: &str) -> Result<Vec<Rule>, String> {
    if text.len() > MAX_RULE_BYTES {
        return Err(format!("rules are longer than {MAX_RULE_BYTES} bytes"));
    }
    let mut rules = Vec::new();
    for part in text.split([';', '\n']).map(str::trim).filter(|p| !p.is_empty()) {
        let toks = lex(part).map_err(|e| format!("in '{part}': {e}"))?;
        let mut p = Parser { toks, pos: 0 };
        let left = p.expr(0).map_err(|e| format!("in '{part}': {e}"))?;
        let equal = if p.eat("==") {
            true
        } else if p.eat("!=") {
            false
        } else {
            return Err(format!("'{part}' needs '==' or '!='"));
        };
        let right = p.expr(0).map_err(|e| format!("in '{part}': {e}"))?;
        if p.pos != p.toks.len() {
            return Err(format!("unexpected text at the end of '{part}'"));
        }
        rules.push(Rule {
            text: part.to_string(),
            left,
            right,
            equal,
        });
    }
    if rules.is_empty() {
        return Err("give at least one rule, e.g. 'Y == -X'".into());
    }
    Ok(rules)
}

fn digits(mut v: i64) -> [i64; 12] {
    let mut d = [0; 12];
    for t in &mut d {
        let r = v.rem_euclid(3);
        *t = if r == 2 { -1 } else { r };
        v = (v - *t) / 3;
    }
    d
}

fn tritwise(a: i64, b: i64, f: fn(i64, i64) -> i64) -> i64 {
    let (x, y) = (digits(a), digits(b));
    (0..12).rev().fold(0, |acc, i| acc * 3 + f(x[i], y[i]))
}

fn wrap(x: i64, n: i64) -> i64 {
    let m = 3i64.pow(n.clamp(1, 12) as u32);
    let h = (m - 1) / 2;
    (x + h).rem_euclid(m) - h
}

fn eval(e: &Expr, vars: &BTreeMap<String, i64>) -> Result<i64, String> {
    Ok(match e {
        Expr::Num(n) => *n,
        Expr::Pin(n) => *vars
            .get(&n.to_ascii_uppercase())
            .ok_or_else(|| format!("unknown pin '{n}'"))?,
        Expr::Neg(x) => eval(x, vars)?.saturating_neg(),
        Expr::Bin(op, a, b) => {
            let (a, b) = (eval(a, vars)?, eval(b, vars)?);
            match op {
                '+' => a.saturating_add(b),
                '-' => a.saturating_sub(b),
                _ => a.saturating_mul(b),
            }
        }
        Expr::Call(f, args) => {
            let v: Vec<i64> = args.iter().map(|a| eval(a, vars)).collect::<Result<_, _>>()?;
            let arity = |n: usize| {
                if v.len() == n {
                    Ok(())
                } else {
                    Err(format!("{f}() takes {n} argument(s)"))
                }
            };
            match f.as_str() {
                "min" => v.iter().copied().min().ok_or("min() needs arguments")?,
                "max" => v.iter().copied().max().ok_or("max() needs arguments")?,
                "sign" => {
                    arity(1)?;
                    v[0].signum()
                }
                "abs" => {
                    arity(1)?;
                    v[0].saturating_abs()
                }
                "wrap" => {
                    arity(2)?;
                    wrap(v[0], v[1])
                }
                "tmin" => {
                    arity(2)?;
                    tritwise(v[0], v[1], i64::min)
                }
                "tmax" => {
                    arity(2)?;
                    tritwise(v[0], v[1], i64::max)
                }
                "trit" => {
                    arity(2)?;
                    digits(v[0]).get(v[1].clamp(0, 11) as usize).copied().unwrap_or(0)
                }
                "select" => {
                    arity(4)?;
                    match v[0].signum() {
                        -1 => v[1],
                        0 => v[2],
                        _ => v[3],
                    }
                }
                other => {
                    return Err(format!(
                        "unknown function '{other}'; use min, max, sign, abs, wrap, tmin, tmax, trit or select"
                    ));
                }
            }
        }
    })
}

/// One input combination that broke a rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// Every pin value (inputs and outputs); `None` for a disconnected output.
    pub values: BTreeMap<String, Option<i64>>,
    /// The rule that failed, with both sides evaluated.
    pub message: String,
}

/// Result of [`verify`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// Combinations checked.
    pub combinations: usize,
    /// Combinations that met every rule.
    pub passed: usize,
    /// Combinations that broke a rule.
    pub failed: usize,
    /// Example failures (up to the limit given), spread over all of them.
    pub failures: Vec<Failure>,
}

/// Why verification could not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyError(pub String);

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for VerifyError {}

/// Checks `rules` for every input combination of a combinational chip.
/// Reports up to `max_failures` failures, spread evenly over all the
/// failing combinations (not just the first ones).
pub fn verify(
    chip: &ChipDescription,
    lib: &ChipLibrary,
    rules: &str,
    max_failures: usize,
) -> Result<Report, VerifyError> {
    let rules = parse_rules(rules).map_err(VerifyError)?;
    let trits: u32 = chip.input_pins.iter().map(|p| p.trit_count.get()).sum();
    if trits > MAX_VERIFY_TRITS {
        return Err(VerifyError(format!(
            "{} has {trits} input trits; verify handles up to {MAX_VERIFY_TRITS}. Use test cases instead",
            chip.name
        )));
    }
    // Check pin names before running anything.
    let known: Vec<String> = chip
        .input_pins
        .iter()
        .chain(&chip.output_pins)
        .map(|p| p.name.to_ascii_uppercase())
        .collect();
    let probe: BTreeMap<String, i64> = known.iter().map(|n| (n.clone(), 0)).collect();
    for r in &rules {
        for side in [&r.left, &r.right] {
            eval(side, &probe).map_err(|e| {
                VerifyError(format!(
                    "in '{}': {e} (pins of {}: {})",
                    r.text,
                    chip.name,
                    known.join(", ")
                ))
            })?;
        }
    }

    let mut sim = Simulator::build(chip, lib, 1).map_err(|e| VerifyError(e.to_string()))?;
    sim.steps_per_clock_transition = 0;
    let rows = pow3(trits) as usize;
    let mut report = Report {
        combinations: rows,
        passed: 0,
        failed: 0,
        failures: Vec::new(),
    };
    let mut failures: Vec<Failure> = Vec::new();
    for n in 0..rows {
        let mut rest = n;
        let mut inputs = vec![0i32; chip.input_pins.len()];
        for (i, p) in chip.input_pins.iter().enumerate().rev() {
            let size = pow3(p.trit_count.get()) as usize;
            let half = (size as i32 - 1) / 2;
            if let Some(slot) = inputs.get_mut(i) {
                *slot = (rest % size) as i32 - half;
            }
            rest /= size;
        }
        let (outs, _) = evaluate(&mut sim, chip, &inputs);
        let mut values: BTreeMap<String, Option<i64>> = BTreeMap::new();
        for (p, &v) in chip.input_pins.iter().zip(&inputs) {
            values.insert(p.name.to_ascii_uppercase(), Some(i64::from(v)));
        }
        for (p, s) in chip.output_pins.iter().zip(&outs) {
            let w = p.trit_count.get();
            let v = (!s.any_disconnected(w)).then(|| i64::from(s.value(w)));
            values.insert(p.name.to_ascii_uppercase(), v);
        }
        let disconnected: Vec<&String> = values.iter().filter(|(_, v)| v.is_none()).map(|(k, _)| k).collect();
        let message = if !disconnected.is_empty() {
            Some(format!(
                "output(s) disconnected: {}",
                disconnected.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            ))
        } else {
            let vars: BTreeMap<String, i64> = values.iter().filter_map(|(k, v)| v.map(|v| (k.clone(), v))).collect();
            rules.iter().find_map(|r| {
                let (l, rv) = match (eval(&r.left, &vars), eval(&r.right, &vars)) {
                    (Ok(l), Ok(rv)) => (l, rv),
                    (Err(e), _) | (_, Err(e)) => return Some(e),
                };
                ((l == rv) != r.equal).then(|| format!("{} is false: left side = {l}, right side = {rv}", r.text))
            })
        };
        match message {
            None => report.passed += 1,
            Some(message) => {
                report.failed += 1;
                failures.push(Failure { values, message });
            }
        }
    }
    // Pick examples spread over the failures, first and last included.
    let n = failures.len();
    let shown = n.min(max_failures);
    let picks: Vec<usize> = match shown {
        0 => Vec::new(),
        1 => vec![0],
        k => (0..k).map(|i| i * (n - 1) / (k - 1)).collect(),
    };
    report.failures = picks.into_iter().filter_map(|i| failures.get(i).cloned()).collect();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, i64)]) -> BTreeMap<String, i64> {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    #[test]
    fn parses_and_evaluates() {
        let rules = parse_rules("S + 27*COUT == X + Y + CIN; sign(X) != 2").expect("parse");
        assert_eq!(rules.len(), 2);
        let v = vars(&[("S", -1), ("COUT", 1), ("X", 13), ("Y", 13), ("CIN", 0)]);
        let r = &rules[0];
        assert_eq!(eval(&r.left, &v), eval(&r.right, &v));
    }

    #[test]
    fn functions() {
        let v = vars(&[]);
        let e = |s: &str| {
            let r = parse_rules(&format!("{s} == 0")).expect("parse");
            eval(&r[0].left, &v).expect("eval")
        };
        assert_eq!(e("wrap(14, 3)"), -13);
        assert_eq!(e("tmin(2, -2)"), -4);
        assert_eq!(e("tmax(2, -2)"), 4);
        assert_eq!(e("trit(8, 0)"), -1);
        assert_eq!(e("trit(8, 2)"), 1);
        assert_eq!(e("select(-5, 1, 2, 3)"), 1);
        assert_eq!(e("select(0, 1, 2, 3)"), 2);
        assert_eq!(e("min(3, -2, 7) + max(1, 4)"), 2);
        assert_eq!(e("-(2 - 5) * 2"), 6);
    }

    #[test]
    fn single_equals_gets_a_hint() {
        let e = parse_rules("Y = X").expect_err("single =");
        assert!(e.contains("use '=='"), "{e}");
        assert!(e.contains("column 3"), "{e}");
    }

    #[test]
    fn bad_rules_are_explained() {
        assert!(parse_rules("X + 1").is_err());
        assert!(parse_rules("X == (1").is_err());
        assert!(parse_rules("").is_err());
        let r = parse_rules("foo(X) == 1").expect("parse");
        assert!(eval(&r[0].left, &vars(&[("X", 1)])).is_err());
    }
}
