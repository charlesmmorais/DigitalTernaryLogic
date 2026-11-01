//! `.dtl`: a small text format for chips, meant to be written by people and
//! by AI models, and compiled into the editor's [`ChipDescription`]s.
//!
//! ```text
//! # A ternary NAND
//! chip TNAND
//!   in  A, B
//!   out OUT
//!   OUT = NEG(MIN(A, B))
//! end
//! ```
//!
//! The format holds logic only. Ids, positions, sizes and wire paths are
//! generated: chips are laid out left to right by depth. See
//! `docs/DTL-FORMAT.md` for the full reference.

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write as _};

use crate::builtins::{self, ADDRESS_SPACE, GRID};
use crate::chip_type::ChipType;
use crate::description::{
    ChipDescription, Colour, NameDisplayLocation, PinAddress, PinColour, PinDescription, PinValueDisplayMode,
    SubChipDescription, TritCount, Vec2, WireConnectionType, WireDescription,
};
use crate::library::ChipLibrary;
use crate::trit::{PinState, Trit};

/// Largest source accepted (1 MiB).
pub const MAX_SOURCE_BYTES: usize = 1024 * 1024;
/// Largest 12-trit ROM word.
pub const ROM_WORD_MAX: i64 = 265_720;

/// A problem in a `.dtl` source, with its 1-based line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DtlError {
    /// Line number (1-based, 0 when not tied to a line).
    pub line: usize,
    /// What is wrong and, when possible, how to fix it.
    pub message: String,
}

impl fmt::Display for DtlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line > 0 {
            write!(f, "line {}: {}", self.line, self.message)
        } else {
            f.write_str(&self.message)
        }
    }
}

fn err(line: usize, message: impl Into<String>) -> DtlError {
    DtlError {
        line,
        message: message.into(),
    }
}

// ------------------------------------------------------------------------
// Lexer
// ------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Str(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Eq,
    Dot,
    Colon,
    Arrow,
    Plus,
    Minus,
    Newline,
}

#[derive(Clone, Debug)]
struct Token {
    tok: Tok,
    line: usize,
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn lex(src: &str) -> Result<Vec<Token>, DtlError> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut line = 1;
    let mut depth = 0i32;
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        match c {
            '\n' => {
                if depth <= 0 {
                    out.push(Token {
                        tok: Tok::Newline,
                        line,
                    });
                }
                line += 1;
                i += 1;
            }
            c if c.is_whitespace() => i += 1,
            '#' => {
                while chars.get(i).is_some_and(|&c| c != '\n') {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'/') => {
                while chars.get(i).is_some_and(|&c| c != '\n') {
                    i += 1;
                }
            }
            '"' => {
                let start = line;
                let mut s = String::new();
                i += 1;
                loop {
                    match chars.get(i) {
                        Some('"') => break,
                        Some('\n') | None => return Err(err(start, "unterminated quoted name")),
                        Some(&c) => s.push(c),
                    }
                    i += 1;
                }
                i += 1;
                out.push(Token { tok: Tok::Str(s), line });
            }
            '(' | '[' => {
                depth += 1;
                out.push(Token {
                    tok: if c == '(' { Tok::LParen } else { Tok::LBracket },
                    line,
                });
                i += 1;
            }
            ')' | ']' => {
                depth -= 1;
                out.push(Token {
                    tok: if c == ')' { Tok::RParen } else { Tok::RBracket },
                    line,
                });
                i += 1;
            }
            ',' => {
                out.push(Token { tok: Tok::Comma, line });
                i += 1;
            }
            '=' => {
                out.push(Token { tok: Tok::Eq, line });
                i += 1;
            }
            '.' => {
                out.push(Token { tok: Tok::Dot, line });
                i += 1;
            }
            ':' => {
                out.push(Token { tok: Tok::Colon, line });
                i += 1;
            }
            '+' => {
                out.push(Token { tok: Tok::Plus, line });
                i += 1;
            }
            '-' if chars.get(i + 1) == Some(&'>') => {
                out.push(Token { tok: Tok::Arrow, line });
                i += 2;
            }
            '-' => {
                out.push(Token { tok: Tok::Minus, line });
                i += 1;
            }
            c if word_char(c) => {
                let mut s = String::new();
                while let Some(&c) = chars.get(i) {
                    // A word may contain '-' (RAM-6, 3-1TRIT) but stops at "->".
                    let dash =
                        c == '-' && chars.get(i + 1) != Some(&'>') && chars.get(i + 1).is_some_and(|&n| word_char(n));
                    if !(word_char(c) || dash) {
                        break;
                    }
                    s.push(c);
                    i += 1;
                }
                out.push(Token {
                    tok: Tok::Word(s),
                    line,
                });
            }
            other => return Err(err(line, format!("unexpected character '{other}'"))),
        }
    }
    out.push(Token {
        tok: Tok::Newline,
        line,
    });
    Ok(out)
}

// ------------------------------------------------------------------------
// Syntax tree
// ------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct ChipAst {
    name: String,
    line: usize,
    colour: Option<Colour>,
    ports: Vec<PortAst>,
    stmts: Vec<Stmt>,
}

#[derive(Clone, Debug)]
struct PortAst {
    name: String,
    width: TritCount,
    is_input: bool,
    line: usize,
}

#[derive(Clone, Debug)]
enum Stmt {
    Assign {
        target: String,
        expr: Expr,
        opts: Vec<Opt>,
        line: usize,
    },
    Wire {
        src: Expr,
        dst: SignalRef,
        line: usize,
    },
    Call {
        call: Call,
        opts: Vec<Opt>,
    },
}

#[derive(Clone, Debug)]
enum Expr {
    Call(Call),
    Signal(SignalRef),
    Literal(Trit),
    Unconnected,
}

#[derive(Clone, Debug)]
struct Call {
    chip: String,
    args: Vec<(Option<String>, Expr)>,
    line: usize,
}

#[derive(Clone, Debug)]
struct SignalRef {
    name: String,
    pin: Option<PinSel>,
}

#[derive(Clone, Debug)]
enum PinSel {
    Name(String),
    Index(usize),
}

#[derive(Clone, Debug)]
struct Opt {
    key: String,
    value: OptValue,
    line: usize,
}

#[derive(Clone, Debug)]
enum OptValue {
    Word(String),
    Int(i64),
    List(Vec<i64>),
}

// ------------------------------------------------------------------------
// Parser
// ------------------------------------------------------------------------

struct Parser {
    toks: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.tok)
    }

    fn peek_at(&self, n: usize) -> Option<&Tok> {
        self.toks.get(self.pos + n).map(|t| &t.tok)
    }

    fn line(&self) -> usize {
        self.toks.get(self.pos).or(self.toks.last()).map_or(0, |t| t.line)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).map(|t| t.tok.clone());
        self.pos += 1;
        t
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, t: &Tok, what: &str) -> Result<(), DtlError> {
        if self.eat(t) {
            Ok(())
        } else {
            Err(err(self.line(), format!("expected {what}")))
        }
    }

    fn skip_newlines(&mut self) {
        while self.eat(&Tok::Newline) {}
    }

    fn end_of_statement(&mut self) -> Result<(), DtlError> {
        match self.peek() {
            Some(Tok::Newline) | None => {
                self.pos += 1;
                Ok(())
            }
            Some(t) => Err(err(
                self.line(),
                format!("unexpected {} at end of statement", describe(t)),
            )),
        }
    }

    /// A name: a word or a quoted string.
    fn name(&mut self, what: &str) -> Result<String, DtlError> {
        match self.next() {
            Some(Tok::Word(w)) | Some(Tok::Str(w)) => Ok(w),
            other => {
                self.pos -= 1;
                Err(err(
                    self.line(),
                    format!(
                        "expected {what}, found {}",
                        other.as_ref().map_or("end of file", describe)
                    ),
                ))
            }
        }
    }

    fn file(&mut self) -> Result<Vec<ChipAst>, DtlError> {
        let mut chips = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                None => return Ok(chips),
                Some(Tok::Word(w)) if w.eq_ignore_ascii_case("chip") => chips.push(self.chip()?),
                Some(t) => return Err(err(self.line(), format!("expected 'chip', found {}", describe(t)))),
            }
        }
    }

    fn chip(&mut self) -> Result<ChipAst, DtlError> {
        let line = self.line();
        self.next();
        let name = self.name("a chip name")?;
        self.end_of_statement()?;
        let mut chip = ChipAst {
            name,
            line,
            colour: None,
            ports: Vec::new(),
            stmts: Vec::new(),
        };
        loop {
            self.skip_newlines();
            let line = self.line();
            let Some(tok) = self.peek().cloned() else {
                return Err(err(chip.line, format!("chip {} has no 'end'", chip.name)));
            };
            match &tok {
                Tok::Word(w) if w.eq_ignore_ascii_case("end") => {
                    self.next();
                    self.end_of_statement()?;
                    return Ok(chip);
                }
                Tok::Word(w) if w.eq_ignore_ascii_case("chip") => {
                    return Err(err(
                        line,
                        format!("chip {} is missing 'end' before the next chip", chip.name),
                    ));
                }
                Tok::Word(w)
                    if (w.eq_ignore_ascii_case("in") || w.eq_ignore_ascii_case("out")) && self.is_port_decl() =>
                {
                    let is_input = w.eq_ignore_ascii_case("in");
                    self.next();
                    loop {
                        let line = self.line();
                        let name = self.name("a pin name")?;
                        let width = if self.eat(&Tok::Colon) {
                            self.width()?
                        } else {
                            TritCount::T1
                        };
                        chip.ports.push(PortAst {
                            name,
                            width,
                            is_input,
                            line,
                        });
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.end_of_statement()?;
                }
                Tok::Word(w)
                    if (w.eq_ignore_ascii_case("colour") || w.eq_ignore_ascii_case("color"))
                        && self.peek_at(1) != Some(&Tok::Eq) =>
                {
                    self.next();
                    let hex = self.name("a colour like ff8800")?;
                    chip.colour =
                        Some(parse_colour(&hex).ok_or_else(|| err(line, "colour must be 6 hex digits, like ff8800"))?);
                    self.end_of_statement()?;
                }
                Tok::Word(w) if w.eq_ignore_ascii_case("wire") && self.peek_at(1) != Some(&Tok::Eq) => {
                    self.next();
                    let src = self.expr()?;
                    self.expect(&Tok::Arrow, "'->'")?;
                    let dst = self.signal()?;
                    self.end_of_statement()?;
                    chip.stmts.push(Stmt::Wire { src, dst, line });
                }
                _ => {
                    // Either `name = expr` or a bare call.
                    if matches!(self.peek_at(1), Some(Tok::Eq)) {
                        let target = self.name("a name")?;
                        self.next();
                        let expr = self.expr()?;
                        let opts = self.options()?;
                        self.end_of_statement()?;
                        chip.stmts.push(Stmt::Assign {
                            target,
                            expr,
                            opts,
                            line,
                        });
                    } else {
                        match self.expr()? {
                            Expr::Call(call) => {
                                let opts = self.options()?;
                                self.end_of_statement()?;
                                chip.stmts.push(Stmt::Call { call, opts });
                            }
                            _ => {
                                return Err(err(
                                    line,
                                    "expected a statement: 'in', 'out', 'colour', 'wire', 'name = ...', a chip call or 'end'",
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    /// `in`/`out` followed by a pin name (not `in = ...`).
    fn is_port_decl(&self) -> bool {
        matches!(self.peek_at(1), Some(Tok::Word(_)) | Some(Tok::Str(_)))
    }

    fn width(&mut self) -> Result<TritCount, DtlError> {
        let line = self.line();
        match self.next() {
            Some(Tok::Word(w)) => match w.as_str() {
                "1" => Ok(TritCount::T1),
                "3" => Ok(TritCount::T3),
                "6" => Ok(TritCount::T6),
                _ => Err(err(line, format!("width must be 1, 3 or 6 trits, not {w}"))),
            },
            _ => Err(err(line, "expected a width (1, 3 or 6) after ':'")),
        }
    }

    fn expr(&mut self) -> Result<Expr, DtlError> {
        let line = self.line();
        match self.peek().cloned() {
            Some(Tok::Plus) => {
                self.next();
                if matches!(self.peek(), Some(Tok::Word(w)) if w == "1") {
                    self.next();
                }
                Ok(Expr::Literal(Trit::Pos))
            }
            Some(Tok::Minus) => {
                self.next();
                if matches!(self.peek(), Some(Tok::Word(w)) if w == "1") {
                    self.next();
                }
                Ok(Expr::Literal(Trit::Neg))
            }
            Some(Tok::Word(w)) if w == "0" => {
                self.next();
                Ok(Expr::Literal(Trit::Zero))
            }
            Some(Tok::Word(w)) if w == "1" => Err(err(line, "write +1 (with the sign) for the constant one")),
            Some(Tok::Word(w)) if w == "_" => {
                self.next();
                Ok(Expr::Unconnected)
            }
            Some(Tok::Word(_)) | Some(Tok::Str(_)) => {
                if self.peek_at(1) == Some(&Tok::LParen) {
                    let chip = self.name("a chip name")?;
                    self.next();
                    let mut args = Vec::new();
                    if !self.eat(&Tok::RParen) {
                        loop {
                            let named = matches!(self.peek(), Some(Tok::Word(_)) | Some(Tok::Str(_)))
                                && self.peek_at(1) == Some(&Tok::Eq);
                            let name = if named {
                                let n = self.name("a pin name")?;
                                self.next();
                                Some(n)
                            } else {
                                None
                            };
                            args.push((name, self.expr()?));
                            if self.eat(&Tok::RParen) {
                                break;
                            }
                            self.expect(&Tok::Comma, "',' or ')'")?;
                        }
                    }
                    Ok(Expr::Call(Call { chip, args, line }))
                } else {
                    Ok(Expr::Signal(self.signal()?))
                }
            }
            Some(t) => Err(err(
                line,
                format!("expected a signal, constant or chip call, found {}", describe(&t)),
            )),
            None => Err(err(line, "unexpected end of file")),
        }
    }

    fn signal(&mut self) -> Result<SignalRef, DtlError> {
        let name = self.name("a signal name")?;
        let pin = if self.eat(&Tok::Dot) {
            let line = self.line();
            match self.next() {
                Some(Tok::Word(w)) => Some(match w.parse::<usize>() {
                    Ok(i) => PinSel::Index(i),
                    Err(_) => PinSel::Name(w),
                }),
                Some(Tok::Str(s)) => Some(PinSel::Name(s)),
                _ => return Err(err(line, "expected a pin name or index after '.'")),
            }
        } else {
            None
        };
        Ok(SignalRef { name, pin })
    }

    fn options(&mut self) -> Result<Vec<Opt>, DtlError> {
        let mut opts = Vec::new();
        if !matches!(self.peek(), Some(Tok::Word(w)) if w.eq_ignore_ascii_case("with")) {
            return Ok(opts);
        }
        self.next();
        loop {
            let line = self.line();
            let key = self.name("an option name")?.to_ascii_lowercase();
            self.expect(&Tok::Eq, "'='")?;
            let value = if self.eat(&Tok::LBracket) {
                let mut list = Vec::new();
                if !self.eat(&Tok::RBracket) {
                    loop {
                        list.push(self.int()?);
                        if self.eat(&Tok::RBracket) {
                            break;
                        }
                        self.expect(&Tok::Comma, "',' or ']'")?;
                    }
                }
                OptValue::List(list)
            } else if matches!(self.peek(), Some(Tok::Minus) | Some(Tok::Plus))
                || matches!(self.peek(), Some(Tok::Word(w)) if w.parse::<i64>().is_ok())
            {
                OptValue::Int(self.int()?)
            } else {
                OptValue::Word(self.name("an option value")?)
            };
            opts.push(Opt { key, value, line });
            if !self.eat(&Tok::Comma) {
                return Ok(opts);
            }
        }
    }

    fn int(&mut self) -> Result<i64, DtlError> {
        let line = self.line();
        let neg = if self.eat(&Tok::Minus) {
            true
        } else {
            self.eat(&Tok::Plus);
            false
        };
        match self.next() {
            Some(Tok::Word(w)) => {
                let v: i64 = w.parse().map_err(|_| err(line, format!("'{w}' is not a number")))?;
                Ok(if neg { -v } else { v })
            }
            _ => Err(err(line, "expected a number")),
        }
    }
}

fn describe(t: &Tok) -> &'static str {
    match t {
        Tok::Word(_) => "a name",
        Tok::Str(_) => "a quoted name",
        Tok::LParen => "'('",
        Tok::RParen => "')'",
        Tok::LBracket => "'['",
        Tok::RBracket => "']'",
        Tok::Comma => "','",
        Tok::Eq => "'='",
        Tok::Dot => "'.'",
        Tok::Colon => "':'",
        Tok::Arrow => "'->'",
        Tok::Plus => "'+'",
        Tok::Minus => "'-'",
        Tok::Newline => "end of line",
    }
}

fn parse_colour(hex: &str) -> Option<Colour> {
    let hex = hex.trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    let c = |s: u32| ((v >> s) & 0xFF) as f32 / 255.0;
    Some(Colour::rgb(c(16), c(8), c(0)))
}

fn parse(src: &str) -> Result<Vec<ChipAst>, DtlError> {
    if src.len() > MAX_SOURCE_BYTES {
        return Err(err(0, format!("source is larger than {MAX_SOURCE_BYTES} bytes")));
    }
    let toks = lex(src)?;
    Parser { toks, pos: 0 }.file()
}

// ------------------------------------------------------------------------
// Compiler
// ------------------------------------------------------------------------

/// Finds a chip by its library name or a friendlier alias
/// (`TRISTATE`, `RAM`, `ROM`, underscores for spaces).
pub fn lookup_chip<'a>(lib: &'a ChipLibrary, name: &str) -> Option<&'a ChipDescription> {
    if let Some(c) = lib.get(name) {
        return Some(c);
    }
    let alias = match name.to_ascii_uppercase().as_str() {
        "TRISTATE" | "TRI" | "BUFFER" => ChipType::TriStateBuffer.name(),
        "RAM" => ChipType::Ram6Trit.name(),
        "ROM" => ChipType::Rom729x12.name(),
        "SEG7" | "SEVEN_SEGMENT" => ChipType::SevenSegmentDisplay.name(),
        _ => "",
    };
    if !alias.is_empty() {
        return lib.get(alias);
    }
    lib.get(&name.replace('_', " "))
}

#[derive(Clone, Debug)]
enum Sym {
    Input { id: i32, width: TritCount },
    Output { id: i32 },
    Instance { id: i32 },
    Alias { target: SignalRef, line: usize },
}

#[derive(Clone, Copy, Debug)]
struct Src {
    address: PinAddress,
    width: TritCount,
}

struct Ctx<'a> {
    lib: &'a ChipLibrary,
    chip: ChipDescription,
    next_id: i32,
    syms: HashMap<String, Sym>,
    instances: HashMap<i32, ChipDescription>,
    consts: HashMap<Trit, i32>,
    errors: Vec<DtlError>,
}

impl Ctx<'_> {
    fn id(&mut self) -> i32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn instance(&mut self, chip_name: &str, line: usize) -> Option<i32> {
        if chip_name.eq_ignore_ascii_case(&self.chip.name) {
            self.errors
                .push(err(line, format!("chip {} cannot contain itself", self.chip.name)));
            return None;
        }
        let Some(desc) = lookup_chip(self.lib, chip_name) else {
            self.errors.push(err(
                line,
                format!(
                    "unknown chip '{chip_name}'; see the available chips with list_chips (MCP) or `dtl chips` (CLI)"
                ),
            ));
            return None;
        };
        if desc.chip_type.dev_pin().is_some() {
            self.errors.push(err(
                line,
                format!("'{chip_name}' is a pin; declare pins with 'in' and 'out'"),
            ));
            return None;
        }
        if desc.chip_type.is_bus() {
            self.errors.push(err(
                line,
                "buses are drawn in the editor; in text, connect signals directly",
            ));
            return None;
        }
        if desc.name.eq_ignore_ascii_case(&self.chip.name) || self.lib.uses(&desc.name, &self.chip.name) {
            self.errors
                .push(err(line, format!("chip {} cannot contain itself", self.chip.name)));
            return None;
        }
        let desc = desc.clone();
        let id = self.id();
        self.chip.sub_chips.push(SubChipDescription {
            name: desc.name.clone(),
            id,
            label: String::new(),
            position: Vec2::default(),
            rotation: 0,
            output_pin_colour_info: Vec::new(),
            internal_data: builtins::default_internal_data(desc.chip_type),
        });
        self.instances.insert(id, desc);
        Some(id)
    }

    fn wire(&mut self, src: PinAddress, dst: PinAddress) {
        self.chip.wires.push(WireDescription {
            source_pin_address: src,
            target_pin_address: dst,
            connection_type: WireConnectionType::ToPins,
            connected_wire_index: -1,
            connected_wire_segment_index: -1,
            points: Vec::new(),
        });
    }

    fn constant(&mut self, t: Trit, line: usize) -> Option<Src> {
        // Gates read an unconnected input as 0: NEG gives 0, NTI gives -1, PTI gives +1.
        let id = match self.consts.get(&t) {
            Some(&id) => id,
            None => {
                let gate = match t {
                    Trit::Zero => ChipType::Neg,
                    Trit::Neg => ChipType::Nti,
                    Trit::Pos => ChipType::Pti,
                };
                let id = self.instance(gate.name(), line)?;
                self.consts.insert(t, id);
                id
            }
        };
        let out = self.instances.get(&id)?.output_pins.first()?.id;
        Some(Src {
            address: PinAddress::new(id, out),
            width: TritCount::T1,
        })
    }

    fn output_of(&mut self, id: i32, pin: Option<&PinSel>, name: &str, line: usize) -> Option<Src> {
        let desc = self.instances.get(&id)?;
        let outs = &desc.output_pins;
        let p = match pin {
            None if outs.len() == 1 => outs.first(),
            None if outs.is_empty() => {
                let m = format!("{name} ({}) has no outputs", desc.name);
                self.errors.push(err(line, m));
                return None;
            }
            None => {
                let names: Vec<String> = outs.iter().map(|p| quote_name(&p.name)).collect();
                let m = format!(
                    "{name} ({}) has several outputs; pick one: {name}.{}",
                    desc.name,
                    names.join(format!(", {name}.").as_str())
                );
                self.errors.push(err(line, m));
                return None;
            }
            Some(PinSel::Index(i)) => outs.get(*i),
            Some(PinSel::Name(n)) => outs.iter().find(|p| p.name.eq_ignore_ascii_case(n)),
        };
        match p {
            Some(p) => Some(Src {
                address: PinAddress::new(id, p.id),
                width: p.trit_count,
            }),
            None => {
                let names: Vec<String> = outs.iter().map(|p| quote_name(&p.name)).collect();
                let m = format!(
                    "{name} ({}) has no output {}; outputs: {}",
                    desc.name,
                    sel_text(pin),
                    names.join(", ")
                );
                self.errors.push(err(line, m));
                None
            }
        }
    }

    fn resolve(&mut self, s: &SignalRef, line: usize, depth: usize) -> Option<Src> {
        if depth > 64 {
            self.errors
                .push(err(line, format!("'{}' is an alias of itself", s.name)));
            return None;
        }
        match self.syms.get(&s.name).cloned() {
            Some(Sym::Input { id, width }) => {
                if s.pin.is_some() {
                    self.errors
                        .push(err(line, format!("input '{}' has no pins; use it directly", s.name)));
                    return None;
                }
                Some(Src {
                    address: PinAddress::dev_pin(id),
                    width,
                })
            }
            Some(Sym::Output { .. }) => {
                self.errors.push(err(
                    line,
                    format!(
                        "'{}' is an output and cannot be read inside the chip; give the value a name and use that",
                        s.name
                    ),
                ));
                None
            }
            Some(Sym::Instance { id }) => self.output_of(id, s.pin.as_ref(), &s.name, line),
            Some(Sym::Alias { target, line: l }) => {
                if s.pin.is_some() {
                    self.errors.push(err(
                        line,
                        format!("'{}' is a signal, not a chip; it has no pins", s.name),
                    ));
                    return None;
                }
                self.resolve(&target, l, depth + 1)
            }
            None => {
                self.errors.push(err(line, format!("unknown signal '{}'", s.name)));
                None
            }
        }
    }

    /// Value of an expression used as a source.
    fn eval(&mut self, e: &Expr, line: usize) -> Option<Src> {
        match e {
            Expr::Literal(t) => self.constant(*t, line),
            Expr::Signal(s) => self.resolve(s, line, 0),
            Expr::Call(c) => {
                let id = self.instance(&c.chip, c.line)?;
                self.connect_args(id, c);
                let name = c.chip.clone();
                self.output_of(id, None, &name, c.line)
            }
            Expr::Unconnected => {
                self.errors
                    .push(err(line, "'_' (unconnected) can only be used as a chip argument"));
                None
            }
        }
    }

    fn connect_args(&mut self, id: i32, call: &Call) {
        let Some(desc) = self.instances.get(&id).cloned() else {
            return;
        };
        let mut bound: HashSet<i32> = HashSet::new();
        let mut positional = 0;
        for (name, value) in &call.args {
            let pin = match name {
                Some(n) => match desc.input_pins.iter().find(|p| p.name.eq_ignore_ascii_case(n)) {
                    Some(p) => p,
                    None => {
                        let names: Vec<String> = desc.input_pins.iter().map(|p| quote_name(&p.name)).collect();
                        self.errors.push(err(
                            call.line,
                            format!(
                                "{} has no input {}; inputs: {}",
                                desc.name,
                                quote_name(n),
                                names.join(", ")
                            ),
                        ));
                        continue;
                    }
                },
                None => {
                    let Some(p) = desc.input_pins.get(positional) else {
                        let names: Vec<String> = desc.input_pins.iter().map(|p| quote_name(&p.name)).collect();
                        self.errors.push(err(
                            call.line,
                            format!(
                                "{} takes {} input(s): {}",
                                desc.name,
                                desc.input_pins.len(),
                                names.join(", ")
                            ),
                        ));
                        return;
                    };
                    positional += 1;
                    p
                }
            };
            if !bound.insert(pin.id) {
                self.errors.push(err(
                    call.line,
                    format!("input {} of {} is connected twice", quote_name(&pin.name), desc.name),
                ));
                continue;
            }
            if matches!(value, Expr::Unconnected) {
                continue;
            }
            let Some(src) = self.eval(value, call.line) else {
                continue;
            };
            if src.width != pin.trit_count {
                self.errors.push(err(
                    call.line,
                    format!(
                        "width mismatch: input {} of {} takes {} trit(s) but the signal has {}",
                        quote_name(&pin.name),
                        desc.name,
                        pin.trit_count.get(),
                        src.width.get()
                    ),
                ));
                continue;
            }
            self.wire(src.address, PinAddress::new(id, pin.id));
        }
    }

    fn apply_options(&mut self, id: i32, opts: &[Opt]) {
        let Some(t) = self.instances.get(&id).map(|d| d.chip_type) else {
            return;
        };
        for o in opts {
            let data = match (t, o.key.as_str(), &o.value) {
                (ChipType::Key, "key", OptValue::Word(w)) if w.chars().count() == 1 => w
                    .chars()
                    .next()
                    .filter(char::is_ascii_alphanumeric)
                    .map(|c| vec![u32::from(c.to_ascii_uppercase())]),
                (ChipType::Key, "key", OptValue::Int(v)) if (0..=9).contains(v) => {
                    char::from_digit(*v as u32, 10).map(|c| vec![u32::from(c)])
                }
                (ChipType::Pulse, "width", OptValue::Int(v)) if (1..=10_000).contains(v) => Some(vec![*v as u32, 0, 0]),
                (ChipType::Rom729x12, "data", OptValue::List(values)) => {
                    if values.len() > ADDRESS_SPACE {
                        self.errors.push(err(
                            o.line,
                            format!("ROM holds {ADDRESS_SPACE} words, got {}", values.len()),
                        ));
                        continue;
                    }
                    if let Some(bad) = values.iter().find(|v| v.abs() > ROM_WORD_MAX) {
                        self.errors.push(err(
                            o.line,
                            format!("ROM word {bad} is outside ±{ROM_WORD_MAX} (12 trits)"),
                        ));
                        continue;
                    }
                    let mut words: Vec<u32> = values
                        .iter()
                        .map(|&v| PinState::from_value(v as i32, 12).to_word())
                        .collect();
                    words.resize(ADDRESS_SPACE, 0);
                    Some(words)
                }
                _ => None,
            };
            match data {
                Some(d) => {
                    if let Some(s) = self.chip.sub_chips.iter_mut().find(|s| s.id == id) {
                        s.internal_data = Some(d);
                    }
                }
                None => self.errors.push(err(
                    o.line,
                    format!(
                        "option '{}' is not valid for {} (KEY: key=A; PULSE: width=1..10000; ROM: data=[...])",
                        o.key,
                        t.name()
                    ),
                )),
            }
        }
    }

    fn target_pin(&mut self, dst: &SignalRef, line: usize) -> Option<(PinAddress, TritCount)> {
        match (self.syms.get(&dst.name).cloned(), &dst.pin) {
            (Some(Sym::Output { id }), None) => {
                let p = self.chip.output_pins.iter().find(|p| p.id == id)?;
                Some((PinAddress::dev_pin(id), p.trit_count))
            }
            (Some(Sym::Instance { id }), Some(sel)) => {
                let desc = self.instances.get(&id)?;
                let p = match sel {
                    PinSel::Index(i) => desc.input_pins.get(*i),
                    PinSel::Name(n) => desc.input_pins.iter().find(|p| p.name.eq_ignore_ascii_case(n)),
                };
                match p {
                    Some(p) => Some((PinAddress::new(id, p.id), p.trit_count)),
                    None => {
                        let m = format!("{} ({}) has no input {}", dst.name, desc.name, sel_text(Some(sel)));
                        self.errors.push(err(line, m));
                        None
                    }
                }
            }
            _ => {
                self.errors
                    .push(err(line, "a wire must end at an output pin or at chip.INPUT"));
                None
            }
        }
    }
}

fn sel_text(sel: Option<&PinSel>) -> String {
    match sel {
        Some(PinSel::Index(i)) => format!("#{i}"),
        Some(PinSel::Name(n)) => quote_name(n),
        None => String::new(),
    }
}

fn default_colour(name: &str) -> Colour {
    let h = name
        .bytes()
        .fold(2166136261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16777619));
    let hue = (h % 360) as f32 / 60.0;
    let (s, v) = (0.5, 0.72);
    let c = v * s;
    let x = c * (1.0 - (hue % 2.0 - 1.0).abs());
    let (r, g, b) = match hue as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    Colour::rgb(r + m, g + m, b + m)
}

fn compile_chip(ast: &ChipAst, lib: &ChipLibrary) -> Result<ChipDescription, Vec<DtlError>> {
    let name = ast.name.trim().to_uppercase();
    let mut ctx = Ctx {
        lib,
        chip: ChipDescription {
            dtl_version: String::new(),
            name: name.clone(),
            name_location: NameDisplayLocation::Centre,
            chip_type: ChipType::Custom,
            size: Vec2::new(1.0, 1.0),
            colour: ast.colour.unwrap_or_else(|| default_colour(&name)),
            input_pins: Vec::new(),
            output_pins: Vec::new(),
            sub_chips: Vec::new(),
            wires: Vec::new(),
            displays: Vec::new(),
        },
        next_id: 1,
        syms: HashMap::new(),
        instances: HashMap::new(),
        consts: HashMap::new(),
        errors: Vec::new(),
    };
    if name.is_empty() || name.len() > 64 {
        ctx.errors
            .push(err(ast.line, "chip names must have 1 to 64 characters"));
    }
    if lib.is_builtin(&name) {
        ctx.errors
            .push(err(ast.line, format!("'{name}' is the name of a built-in chip")));
    }

    // Pin ids of an earlier version of this chip are kept (matched by name):
    // chips that already use it refer to its pins by id, so adding, removing
    // or reordering pins must not shift the ids of the others.
    let previous: HashMap<String, i32> = lib
        .get(&name)
        .filter(|c| c.chip_type == ChipType::Custom)
        .map(|c| {
            c.input_pins
                .iter()
                .chain(&c.output_pins)
                .map(|p| (p.name.to_uppercase(), p.id))
                .collect()
        })
        .unwrap_or_default();
    ctx.next_id = previous.values().copied().max().unwrap_or(0) + 1;

    // Pass 1: pins and named instances, so signals can be used before they
    // are defined (feedback loops need that).
    for p in &ast.ports {
        let pin_name = p.name.trim().to_uppercase();
        if ctx.syms.contains_key(&p.name) {
            ctx.errors.push(err(p.line, format!("'{}' is declared twice", p.name)));
            continue;
        }
        let id = match previous.get(&pin_name) {
            Some(&id) => id,
            None => ctx.id(),
        };
        let desc = PinDescription {
            name: pin_name,
            id,
            position: Vec2::default(),
            trit_count: p.width,
            colour: PinColour::Ternary,
            value_display_mode: PinValueDisplayMode::Decimal,
        };
        if p.is_input {
            ctx.chip.input_pins.push(desc);
            ctx.syms.insert(p.name.clone(), Sym::Input { id, width: p.width });
        } else {
            ctx.chip.output_pins.push(desc);
            ctx.syms.insert(p.name.clone(), Sym::Output { id });
        }
    }
    let mut named: HashMap<usize, i32> = HashMap::new();
    for (i, st) in ast.stmts.iter().enumerate() {
        let Stmt::Assign { target, expr, line, .. } = st else {
            continue;
        };
        match ctx.syms.get(target) {
            Some(Sym::Output { .. }) => {}
            Some(Sym::Input { .. }) => ctx
                .errors
                .push(err(*line, format!("'{target}' is an input and cannot be assigned"))),
            Some(_) => ctx.errors.push(err(*line, format!("'{target}' is defined twice"))),
            None => match expr {
                Expr::Call(c) => {
                    if let Some(id) = ctx.instance(&c.chip, c.line) {
                        if let Some(s) = ctx.chip.sub_chips.iter_mut().find(|s| s.id == id)
                            && is_label(target)
                        {
                            s.label = target.clone();
                        }
                        ctx.syms.insert(target.clone(), Sym::Instance { id });
                        named.insert(i, id);
                    }
                }
                Expr::Signal(s) => {
                    ctx.syms.insert(
                        target.clone(),
                        Sym::Alias {
                            target: s.clone(),
                            line: *line,
                        },
                    );
                }
                Expr::Literal(t) => {
                    if let Some(src) = ctx.constant(*t, *line) {
                        let sref = SignalRef {
                            name: format!("\u{0}const{}", t.value()),
                            pin: None,
                        };
                        ctx.syms
                            .insert(sref.name.clone(), Sym::Instance { id: src.address.owner });
                        ctx.syms.insert(
                            target.clone(),
                            Sym::Alias {
                                target: sref,
                                line: *line,
                            },
                        );
                    }
                }
                Expr::Unconnected => ctx.errors.push(err(*line, "'_' cannot be assigned to a name")),
            },
        }
    }

    // Pass 2: connections.
    for (i, st) in ast.stmts.iter().enumerate() {
        match st {
            Stmt::Assign {
                target,
                expr,
                opts,
                line,
            } => {
                if let Some(&id) = named.get(&i) {
                    if let Expr::Call(c) = expr {
                        ctx.connect_args(id, c);
                    }
                    ctx.apply_options(id, opts);
                } else if let Some(Sym::Output { id }) = ctx.syms.get(target).cloned() {
                    let width = ctx.chip.output_pins.iter().find(|p| p.id == id).map(|p| p.trit_count);
                    let src = match expr {
                        // A call straight into an output may carry options.
                        Expr::Call(c) => ctx.instance(&c.chip, c.line).and_then(|sub| {
                            ctx.connect_args(sub, c);
                            ctx.apply_options(sub, opts);
                            ctx.output_of(sub, None, &c.chip, c.line)
                        }),
                        _ => {
                            if !opts.is_empty() {
                                ctx.errors
                                    .push(err(*line, "options ('with ...') need a chip call on the right"));
                            }
                            ctx.eval(expr, *line)
                        }
                    };
                    if let (Some(src), Some(w)) = (src, width) {
                        if src.width == w {
                            ctx.wire(src.address, PinAddress::dev_pin(id));
                        } else {
                            ctx.errors.push(err(
                                *line,
                                format!(
                                    "width mismatch: output '{target}' has {} trit(s) but the value has {}",
                                    w.get(),
                                    src.width.get()
                                ),
                            ));
                        }
                    }
                } else if !opts.is_empty() {
                    ctx.errors
                        .push(err(*line, "options ('with ...') need a chip call on the right"));
                }
            }
            Stmt::Wire { src, dst, line } => {
                let s = ctx.eval(src, *line);
                let d = ctx.target_pin(dst, *line);
                if let (Some(s), Some((addr, w))) = (s, d) {
                    if s.width == w {
                        ctx.wire(s.address, addr);
                    } else {
                        ctx.errors.push(err(
                            *line,
                            format!("width mismatch: {} trit(s) into {} trit(s)", s.width.get(), w.get()),
                        ));
                    }
                }
            }
            Stmt::Call { call, opts, .. } => {
                if let Some(id) = ctx.instance(&call.chip, call.line) {
                    ctx.connect_args(id, call);
                    ctx.apply_options(id, opts);
                }
            }
        }
    }
    // Outputs with no assignment at all (a failed assignment already reported its own error).
    let assigned: HashSet<&str> = ast
        .stmts
        .iter()
        .filter_map(|s| match s {
            Stmt::Assign { target, .. } => Some(target.as_str()),
            Stmt::Wire { dst, .. } if dst.pin.is_none() => Some(dst.name.as_str()),
            _ => None,
        })
        .collect();
    for p in ctx.chip.output_pins.clone() {
        let named = ast
            .ports
            .iter()
            .any(|x| !x.is_input && x.name.eq_ignore_ascii_case(&p.name) && assigned.contains(x.name.as_str()));
        if !named
            && !ctx
                .chip
                .wires
                .iter()
                .any(|w| w.target_pin_address == PinAddress::dev_pin(p.id))
        {
            let line = ast
                .ports
                .iter()
                .find(|x| x.name.eq_ignore_ascii_case(&p.name))
                .map_or(ast.line, |x| x.line);
            ctx.errors
                .push(err(line, format!("output '{}' is never assigned", p.name)));
        }
    }
    if !ctx.errors.is_empty() {
        ctx.errors.sort_by_key(|e| e.line);
        ctx.errors.dedup();
        return Err(ctx.errors);
    }
    let mut chip = ctx.chip;
    layout(&mut chip, lib);
    let displays: Vec<i32> = chip
        .sub_chips
        .iter()
        .filter(|s| lib.get(&s.name).is_some_and(builtins::has_display))
        .map(|s| s.id)
        .collect();
    builtins::finish_custom_chip(&mut chip, &displays, lib);
    Ok(chip)
}

fn is_label(s: &str) -> bool {
    !s.starts_with('\u{0}')
}

/// Places subchips in columns by depth, inputs on the left, outputs on the right.
fn layout(chip: &mut ChipDescription, lib: &ChipLibrary) {
    let ids: Vec<i32> = chip.sub_chips.iter().map(|s| s.id).collect();
    let mut depth: HashMap<i32, usize> = ids.iter().map(|&id| (id, 1)).collect();
    // Longest path from the inputs; feedback edges stop growing after n rounds.
    for _ in 0..ids.len().min(256) {
        let mut changed = false;
        for w in &chip.wires {
            let (s, t) = (w.source_pin_address.owner, w.target_pin_address.owner);
            if let (Some(&ds), Some(&dt)) = (depth.get(&s), depth.get(&t))
                && ds + 1 > dt
                && ds < ids.len()
            {
                depth.insert(t, ds + 1);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let columns = depth.values().copied().max().unwrap_or(0);
    let size = |name: &str| lib.get(name).map_or(Vec2::new(1.0, 0.5), |d| d.size);
    let mut col_width = vec![0.0f32; columns + 1];
    for s in &chip.sub_chips {
        let d = depth.get(&s.id).copied().unwrap_or(1);
        if let Some(w) = col_width.get_mut(d) {
            *w = w.max(size(&s.name).x);
        }
    }
    let gap = 1.75;
    let mut col_x = vec![0.0f32; columns + 2];
    let mut x = 0.0;
    for c in 1..=columns {
        let w = col_width.get(c).copied().unwrap_or(1.0);
        x += gap + w / 2.0;
        if let Some(cx) = col_x.get_mut(c) {
            *cx = x;
        }
        x += w / 2.0;
    }
    let right = x + gap;
    for c in 1..=columns {
        let members: Vec<usize> = chip
            .sub_chips
            .iter()
            .enumerate()
            .filter(|(_, s)| depth.get(&s.id).copied() == Some(c))
            .map(|(i, _)| i)
            .collect();
        let total: f32 = members
            .iter()
            .filter_map(|&i| chip.sub_chips.get(i))
            .map(|s| size(&s.name).y + 0.5)
            .sum();
        let mut y = total / 2.0;
        let cx = col_x.get(c).copied().unwrap_or(0.0);
        for i in members {
            if let Some(s) = chip.sub_chips.get_mut(i) {
                let h = size(&s.name).y;
                s.position = snap(Vec2::new(cx, y - h / 2.0 - 0.25));
                y -= h + 0.5;
            }
        }
    }
    let stack = |pins: &mut [PinDescription], x: f32| {
        let n = pins.len() as f32;
        for (i, p) in pins.iter_mut().enumerate() {
            p.position = snap(Vec2::new(x, (n - 1.0) / 2.0 * 1.0 - i as f32 * 1.0));
        }
    };
    stack(&mut chip.input_pins, -1.5);
    stack(&mut chip.output_pins, right + 0.5);
}

fn snap(v: Vec2) -> Vec2 {
    Vec2::new((v.x / GRID).round() * GRID, (v.y / GRID).round() * GRID)
}

/// Names of the chips defined in `src` (upper case), without compiling them.
pub fn chip_names(src: &str) -> Result<Vec<String>, DtlError> {
    Ok(parse(src)?.into_iter().map(|c| c.name.trim().to_uppercase()).collect())
}

/// Compiles every chip in `src`. Later chips may use earlier ones. On
/// success, returns the chips in file order; otherwise every error found.
pub fn compile(src: &str, lib: &ChipLibrary) -> Result<Vec<ChipDescription>, Vec<DtlError>> {
    let asts = parse(src).map_err(|e| vec![e])?;
    if asts.is_empty() {
        return Err(vec![err(0, "no chips found; a file starts with 'chip NAME'")]);
    }
    let mut lib = lib.clone();
    let mut out = Vec::new();
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    for ast in &asts {
        if !seen.insert(ast.name.to_ascii_uppercase()) {
            errors.push(err(
                ast.line,
                format!("chip {} is defined twice in this file", ast.name),
            ));
            continue;
        }
        match compile_chip(ast, &lib) {
            Ok(c) => {
                lib.insert(c.clone());
                out.push(c);
            }
            Err(e) => errors.extend(e),
        }
    }
    if errors.is_empty() { Ok(out) } else { Err(errors) }
}

// ------------------------------------------------------------------------
// Exporter
// ------------------------------------------------------------------------

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(word_char)
        && !matches!(
            s.to_ascii_lowercase().as_str(),
            "chip" | "end" | "wire" | "with" | "colour" | "color" | "_"
        )
}

/// A pin or signal name, quoted when it is not a plain identifier.
pub fn quote_name(s: &str) -> String {
    if is_ident(s) {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('"', "'"))
    }
}

fn quote_chip(s: &str) -> String {
    let plain = s.chars().next().is_some_and(word_char)
        && s.chars().all(|c| word_char(c) || c == '-')
        && !s.ends_with('-')
        && !s.contains("--");
    if plain {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('"', "'"))
    }
}

fn colour_hex(c: Colour) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

/// Writes a chip as `.dtl` text. Positions are not kept; everything that
/// affects behaviour is. Unnamed chips with one output used once become nested
/// calls, and the constant gates the compiler adds become `+1`, `0`, `-1`, so a
/// compiled chip reads much like its source.
pub fn to_text(chip: &ChipDescription, lib: &ChipLibrary) -> String {
    Exporter::new(chip, lib).text()
}

struct Exporter<'a> {
    chip: &'a ChipDescription,
    lib: &'a ChipLibrary,
    names: HashMap<i32, String>,
    constants: HashMap<i32, &'static str>,
    inline: HashSet<i32>,
}

impl<'a> Exporter<'a> {
    fn new(chip: &'a ChipDescription, lib: &'a ChipLibrary) -> Exporter<'a> {
        let drivers_of = |target: PinAddress| chip.wires.iter().filter(move |w| w.target_pin_address == target);
        let uses_of = |id: i32| chip.wires.iter().filter(move |w| w.source_pin_address.owner == id);

        // Constant gates: an unnamed NEG, NTI or PTI with nothing on its input.
        let mut constants = HashMap::new();
        for s in &chip.sub_chips {
            let Some(d) = lib.get(&s.name) else { continue };
            let literal = match d.chip_type {
                ChipType::Neg => "0",
                ChipType::Nti => "-1",
                ChipType::Pti => "+1",
                _ => continue,
            };
            let fed = d
                .input_pins
                .iter()
                .any(|p| drivers_of(PinAddress::new(s.id, p.id)).next().is_some());
            if s.label.is_empty() && !fed {
                constants.insert(s.id, literal);
            }
        }

        // Inline candidates: unnamed, one output, used by exactly one wire,
        // at most one driver per input, and no settings to write.
        let mut inline: HashSet<i32> = chip
            .sub_chips
            .iter()
            .filter(|s| {
                let Some(d) = lib.get(&s.name) else { return false };
                s.label.is_empty()
                    && !constants.contains_key(&s.id)
                    && d.output_pins.len() == 1
                    && uses_of(s.id).count() == 1
                    && !matches!(d.chip_type, ChipType::Key | ChipType::Pulse | ChipType::Rom729x12)
                    && d.input_pins
                        .iter()
                        .all(|p| drivers_of(PinAddress::new(s.id, p.id)).count() <= 1)
            })
            .map(|s| s.id)
            .collect();
        // A loop made only of inline candidates would nest forever: name them.
        let consumer = |id: i32| uses_of(id).next().map(|w| w.target_pin_address.owner);
        let candidates: Vec<i32> = inline.iter().copied().collect();
        for start in candidates {
            let mut at = start;
            for _ in 0..=chip.sub_chips.len() {
                match consumer(at) {
                    Some(next) if next == start => {
                        inline.remove(&start);
                        break;
                    }
                    Some(next) if inline.contains(&next) => at = next,
                    _ => break,
                }
            }
        }

        // Names for the chips that get their own line.
        let mut used: HashSet<String> = chip
            .input_pins
            .iter()
            .chain(&chip.output_pins)
            .map(|p| p.name.clone())
            .collect();
        let mut names = HashMap::new();
        for s in &chip.sub_chips {
            if inline.contains(&s.id) || constants.contains_key(&s.id) {
                continue;
            }
            let n = if is_ident(&s.label) && !used.contains(&s.label) {
                s.label.clone()
            } else {
                format!("u{}", s.id)
            };
            used.insert(n.clone());
            names.insert(s.id, n);
        }
        Exporter {
            chip,
            lib,
            names,
            constants,
            inline,
        }
    }

    /// Text of the signal driven by `a`.
    fn source(&self, a: PinAddress, depth: usize) -> String {
        if let Some(p) = self.chip.input_pins.iter().find(|p| p.id == a.owner) {
            return quote_name(&p.name);
        }
        if let Some(lit) = self.constants.get(&a.owner) {
            return (*lit).to_string();
        }
        let Some(s) = self.chip.sub_chips.iter().find(|s| s.id == a.owner) else {
            return "_".into();
        };
        if self.inline.contains(&s.id) && depth < 64 {
            return self.call(s.id, depth + 1);
        }
        let n = self.names.get(&s.id).cloned().unwrap_or_else(|| format!("u{}", s.id));
        match self.lib.get(&s.name) {
            Some(d) if d.output_pins.len() > 1 => d
                .output_pins
                .iter()
                .find(|p| p.id == a.pin)
                .map_or(n.clone(), |p| format!("{n}.{}", quote_name(&p.name))),
            _ => n,
        }
    }

    /// `CHIP(args)` for a subchip.
    fn call(&self, id: i32, depth: usize) -> String {
        let Some(s) = self.chip.sub_chips.iter().find(|s| s.id == id) else {
            return "_".into();
        };
        let Some(d) = self.lib.get(&s.name) else {
            return "_".into();
        };
        let mut args: Vec<String> = d
            .input_pins
            .iter()
            .map(|p| {
                self.chip
                    .wires
                    .iter()
                    .find(|w| w.target_pin_address == PinAddress::new(id, p.id))
                    .map_or_else(|| "_".to_string(), |w| self.source(w.source_pin_address, depth))
            })
            .collect();
        while args.last().is_some_and(|a| a == "_") {
            args.pop();
        }
        format!("{}({})", quote_chip(&d.name), args.join(", "))
    }

    fn options(&self, id: i32) -> String {
        let Some(s) = self.chip.sub_chips.iter().find(|s| s.id == id) else {
            return String::new();
        };
        let Some(d) = self.lib.get(&s.name) else {
            return String::new();
        };
        let data = s.internal_data.as_deref().unwrap_or(&[]);
        match d.chip_type {
            ChipType::Key => data
                .first()
                .and_then(|&k| char::from_u32(k))
                .map_or(String::new(), |c| format!(" with key={c}")),
            ChipType::Pulse => data.first().map_or(String::new(), |w| format!(" with width={w}")),
            ChipType::Rom729x12 => {
                let mut values: Vec<i32> = data.iter().map(|&w| PinState::from_word(w).value(12)).collect();
                while values.last() == Some(&0) {
                    values.pop();
                }
                if values.is_empty() {
                    String::new()
                } else {
                    let list: Vec<String> = values.iter().map(i32::to_string).collect();
                    format!(" with data=[{}]", list.join(", "))
                }
            }
            _ => String::new(),
        }
    }

    fn text(&self) -> String {
        let chip = self.chip;
        let mut out = String::new();
        let _ = writeln!(out, "chip {}", quote_chip(&chip.name));
        if colour_hex(chip.colour) != colour_hex(default_colour(&chip.name)) {
            let _ = writeln!(out, "  colour {}", colour_hex(chip.colour));
        }
        let ports = |pins: &[PinDescription]| {
            pins.iter()
                .map(|p| match p.trit_count {
                    TritCount::T1 => quote_name(&p.name),
                    w => format!("{}:{}", quote_name(&p.name), w.get()),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        if !chip.input_pins.is_empty() {
            let _ = writeln!(out, "  in  {}", ports(&chip.input_pins));
        }
        if !chip.output_pins.is_empty() {
            let _ = writeln!(out, "  out {}", ports(&chip.output_pins));
        }

        let mut extra = Vec::new();
        for s in &chip.sub_chips {
            if self.inline.contains(&s.id) || self.constants.contains_key(&s.id) {
                continue;
            }
            let Some(d) = self.lib.get(&s.name) else { continue };
            let n = self.names.get(&s.id).cloned().unwrap_or_default();
            // Extra drivers on an input become `wire` lines.
            for p in &d.input_pins {
                let drivers: Vec<PinAddress> = chip
                    .wires
                    .iter()
                    .filter(|w| w.target_pin_address == PinAddress::new(s.id, p.id))
                    .map(|w| w.source_pin_address)
                    .collect();
                for a in drivers.iter().skip(1) {
                    extra.push(format!("  wire {} -> {n}.{}", self.source(*a, 0), quote_name(&p.name)));
                }
            }
            let call = self.call(s.id, 0);
            let opts = self.options(s.id);
            if d.output_pins.is_empty() && s.label.is_empty() {
                let _ = writeln!(out, "  {call}{opts}");
            } else {
                let _ = writeln!(out, "  {n} = {call}{opts}");
            }
        }
        for p in &chip.output_pins {
            let drivers: Vec<PinAddress> = chip
                .wires
                .iter()
                .filter(|w| w.target_pin_address == PinAddress::dev_pin(p.id))
                .map(|w| w.source_pin_address)
                .collect();
            if let Some(a) = drivers.first() {
                let _ = writeln!(out, "  {} = {}", quote_name(&p.name), self.source(*a, 0));
            }
            for a in drivers.iter().skip(1) {
                extra.push(format!("  wire {} -> {}", self.source(*a, 0), quote_name(&p.name)));
            }
        }
        for e in extra {
            let _ = writeln!(out, "{e}");
        }
        out.push_str("end\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexes_chip_names_and_arrows() {
        let toks: Vec<Tok> = lex("a->b RAM-6 3-1TRIT -1")
            .expect("lex")
            .into_iter()
            .map(|t| t.tok)
            .collect();
        assert_eq!(
            toks,
            vec![
                Tok::Word("a".into()),
                Tok::Arrow,
                Tok::Word("b".into()),
                Tok::Word("RAM-6".into()),
                Tok::Word("3-1TRIT".into()),
                Tok::Minus,
                Tok::Word("1".into()),
                Tok::Newline
            ]
        );
    }

    #[test]
    fn errors_have_lines() {
        let lib = ChipLibrary::with_builtins();
        let e = compile("chip X\n  in A\n  out O\n  O = FOO(A)\nend\n", &lib).expect_err("unknown chip");
        assert_eq!(e.first().map(|e| e.line), Some(4));
    }
}
