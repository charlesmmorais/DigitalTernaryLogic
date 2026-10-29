//! MCP server for Digital Ternary Logic.
//!
//! Lets an AI model design balanced-ternary circuits in the `.dtl` text
//! format, check them, simulate them and save them into a project that the
//! Digital Ternary Logic app opens. Built with FlyMCPRust.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use dtl_core::analysis::{self, MAX_TABLE_TRITS};
use dtl_core::netlist::{self, quote_name};
use dtl_core::project::{Project, chip_file_name};
use dtl_core::{ChipDescription, ChipLibrary, ChipType, PinDescription, PinState, Simulator};
use flymcprust::prelude::*;
use flymcprust::{BuildError, ServerBuilder};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The `.dtl` format reference served as a resource.
pub const FORMAT_DOC: &str = include_str!("../../../docs/DTL-FORMAT.md");
/// The full-adder example served as a resource.
pub const EXAMPLE: &str = include_str!("../../../examples/arithmetic.dtl");

/// Most input trits `truth_table` enumerates (729 rows), to keep replies small.
pub const TABLE_LIMIT_TRITS: u32 = 6;
/// Most cases one `test_circuit` call runs.
pub const MAX_CASES: usize = 2000;

/// Where projects live, and which one is used when a call names none.
pub struct Workspace {
    projects_dir: PathBuf,
    default_project: Option<PathBuf>,
    write_lock: Mutex<()>,
}

impl Workspace {
    /// A workspace over `projects_dir`. `default_project` is a project name
    /// inside it or a path to a project folder (trusted: it comes from the
    /// server's command line, not from the model).
    pub fn new(projects_dir: PathBuf, default_project: Option<&str>) -> Workspace {
        let default_project = default_project.map(|p| {
            let path = Path::new(p);
            if path.join("ProjectDescription.json").is_file() {
                path.to_path_buf()
            } else {
                projects_dir.join(p)
            }
        });
        Workspace {
            projects_dir,
            default_project,
            write_lock: Mutex::new(()),
        }
    }

    /// Folder of the project a call refers to. Names from the model must be
    /// plain names inside the projects folder: no paths.
    fn project_dir(&self, name: Option<&str>) -> Result<Option<PathBuf>, ToolError> {
        let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else {
            return Ok(self.default_project.clone());
        };
        if name.len() > 64 || name == "." || name == ".." || name.contains(['/', '\\', ':']) {
            return Err(ToolError::user(
                "`project` must be a project name from list_projects, not a path",
            ));
        }
        let dir = self.projects_dir.join(name);
        if !dir.join("ProjectDescription.json").is_file() {
            return Err(ToolError::user(format!(
                "there is no project named '{name}'; call list_projects, or create_project to make one"
            )));
        }
        Ok(Some(dir))
    }

    fn load(&self, dir: &Path) -> Result<Project, ToolError> {
        Project::load(dir)
            .map(|(p, _)| p)
            .map_err(|e| ToolError::user(format!("cannot open the project: {e}")))
    }

    /// The chip library for a call: built-ins plus the project's chips.
    fn library(&self, project: Option<&str>) -> Result<ChipLibrary, ToolError> {
        match self.project_dir(project)? {
            Some(dir) => Ok(self.load(&dir)?.library),
            None => Ok(ChipLibrary::with_builtins()),
        }
    }

    fn require_project(&self, project: Option<&str>) -> Result<PathBuf, ToolError> {
        self.project_dir(project)?.ok_or_else(|| {
            ToolError::user(
                "no project selected: pass `project` (see list_projects) or start the server with --project",
            )
        })
    }
}

// ------------------------------------------------------------------------
// Shared output types
// ------------------------------------------------------------------------

/// A pin of a chip.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PinInfo {
    /// Pin name, as used in `.dtl` (quote it if it has spaces).
    pub name: String,
    /// Width in trits: 1, 3 or 6.
    pub width: u32,
}

/// A chip and its pins.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChipInfo {
    /// Chip name.
    pub name: String,
    /// `builtin` or `custom`.
    pub kind: String,
    /// How to call it in `.dtl`, e.g. `HALF_ADD(A, B) -> S, C`.
    pub signature: String,
    /// Inputs, in argument order.
    pub inputs: Vec<PinInfo>,
    /// Outputs.
    pub outputs: Vec<PinInfo>,
}

fn pin_infos(pins: &[PinDescription]) -> Vec<PinInfo> {
    pins.iter()
        .map(|p| PinInfo {
            name: p.name.clone(),
            width: p.trit_count.get(),
        })
        .collect()
}

fn signature(c: &ChipDescription) -> String {
    let list = |pins: &[PinDescription]| {
        pins.iter()
            .map(|p| match p.trit_count.get() {
                1 => quote_name(&p.name),
                w => format!("{}:{w}", quote_name(&p.name)),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let name = if c
        .name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        c.name.clone()
    } else {
        format!("\"{}\"", c.name)
    };
    let outs = if c.output_pins.is_empty() {
        "(no outputs)".to_string()
    } else {
        list(&c.output_pins)
    };
    format!("{name}({}) -> {outs}", list(&c.input_pins))
}

fn chip_info(c: &ChipDescription) -> ChipInfo {
    ChipInfo {
        name: c.name.clone(),
        kind: if c.chip_type == ChipType::Custom {
            "custom"
        } else {
            "builtin"
        }
        .into(),
        signature: signature(c),
        inputs: pin_infos(&c.input_pins),
        outputs: pin_infos(&c.output_pins),
    }
}

/// A problem in a `.dtl` source.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceError {
    /// 1-based line (0 when not tied to a line).
    pub line: usize,
    /// What is wrong and how to fix it.
    pub message: String,
}

fn error_text(errors: &[netlist::DtlError]) -> String {
    let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
    format!("the circuit has errors:\n{}", lines.join("\n"))
}

/// Compiles `source` (if any) on top of `lib` and picks the chip to use:
/// `chip` if named, else the last chip of the source.
fn compile_and_pick(
    lib: &mut ChipLibrary,
    source: Option<&str>,
    chip: Option<&str>,
) -> Result<ChipDescription, ToolError> {
    let mut last = None;
    if let Some(src) = source.filter(|s| !s.trim().is_empty()) {
        let chips = netlist::compile(src, lib).map_err(|e| ToolError::user(error_text(&e)))?;
        for c in chips {
            lib.insert(c.clone());
            last = Some(c);
        }
    }
    match chip {
        Some(name) => lib.get(name).cloned().ok_or_else(|| {
            ToolError::user(format!(
                "no chip named '{name}' in the source or the project; call list_chips"
            ))
        }),
        None => last.ok_or_else(|| ToolError::user("pass `source` with at least one chip, or name an existing `chip`")),
    }
}

// ------------------------------------------------------------------------
// Tools
// ------------------------------------------------------------------------

/// Chips that can be used in `.dtl` files.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChipList {
    /// Built-in chips, then the project's own chips.
    pub chips: Vec<ChipInfo>,
}

/// Lists the chips available to a circuit, with their pins in argument
/// order: the built-in gates and devices, plus the project's own chips.
///
/// # Arguments
/// * `project` - Project name; omit to use the server's default project.
#[tool(read_only, idempotent, open_world = false)]
pub async fn list_chips(project: Option<String>, ws: State<Workspace>) -> Result<Json<ChipList>, ToolError> {
    let lib = ws.library(project.as_deref())?;
    let mut chips: Vec<&ChipDescription> = lib
        .iter()
        .filter(|c| c.chip_type.dev_pin().is_none() && !c.chip_type.is_bus())
        .collect();
    chips.sort_by_key(|c| (c.chip_type == ChipType::Custom, c.name.clone()));
    Ok(Json(ChipList {
        chips: chips.into_iter().map(chip_info).collect(),
    }))
}

/// Result of checking a `.dtl` source.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckResult {
    /// True when the source compiled.
    pub ok: bool,
    /// The chips defined by the source (when ok).
    pub chips: Vec<ChipInfo>,
    /// Problems found (when not ok).
    pub errors: Vec<SourceError>,
}

/// Checks a circuit written in the `.dtl` format (see the resource
/// `dtl://docs/format`) without saving it. Reports every error with its line
/// and a hint, or the pins of each chip defined.
///
/// # Arguments
/// * `source` - The `.dtl` text: one or more `chip ... end` blocks.
/// * `project` - Project whose chips the source may use; omit for the default.
#[tool(read_only, idempotent, open_world = false)]
pub async fn check_circuit(
    source: String,
    project: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<CheckResult>, ToolError> {
    let lib = ws.library(project.as_deref())?;
    Ok(Json(match netlist::compile(&source, &lib) {
        Ok(chips) => CheckResult {
            ok: true,
            chips: chips.iter().map(chip_info).collect(),
            errors: Vec::new(),
        },
        Err(errors) => CheckResult {
            ok: false,
            chips: Vec::new(),
            errors: errors
                .into_iter()
                .map(|e| SourceError {
                    line: e.line,
                    message: e.message,
                })
                .collect(),
        },
    }))
}

/// Prints the full truth table of a combinational chip: every input
/// combination and the settled outputs (`-`, `0`, `+` for single trits,
/// balanced decimal for wider pins, `?` for disconnected). Limited to 6 input
/// trits (729 rows); use test_circuit for larger chips.
///
/// # Arguments
/// * `source` - Optional `.dtl` text to compile first (not saved).
/// * `chip` - Chip to tabulate; defaults to the last chip of `source`.
/// * `project` - Project whose chips may be used; omit for the default.
#[tool(read_only, idempotent, open_world = false)]
pub async fn truth_table(
    source: Option<String>,
    chip: Option<String>,
    project: Option<String>,
    ws: State<Workspace>,
) -> Result<String, ToolError> {
    let mut lib = ws.library(project.as_deref())?;
    let c = compile_and_pick(&mut lib, source.as_deref(), chip.as_deref())?;
    let trits: u32 = c.input_pins.iter().map(|p| p.trit_count.get()).sum();
    if trits > TABLE_LIMIT_TRITS.min(MAX_TABLE_TRITS) {
        return Err(ToolError::user(format!(
            "{} has {trits} input trits ({} rows); the limit is {TABLE_LIMIT_TRITS}. Use test_circuit with chosen cases",
            c.name,
            3u64.pow(trits)
        )));
    }
    let rows = analysis::truth_table(&c, &lib).map_err(|e| ToolError::user(e.to_string()))?;
    let mut text = format!("{}\n{}", signature(&c), analysis::format_table(&c, &rows));
    if rows.iter().any(|r| !r.settled) {
        text.push_str("note: rows marked (unstable) never settled: the chip oscillates or depends on a CLOCK\n");
    }
    Ok(text)
}

/// One step of a test: inputs to apply and outputs expected after they settle.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub struct TestCase {
    /// Input values by pin name, as balanced integers (1-trit pins: -1, 0 or 1;
    /// 3 trits: -13..=13; 6 trits: -364..=364). Inputs not given keep their
    /// previous value (0 at the start).
    #[serde(default)]
    pub inputs: BTreeMap<String, i32>,
    /// Expected output values by pin name. Outputs not listed are reported
    /// but not checked.
    #[serde(default)]
    pub expect: BTreeMap<String, i32>,
}

/// Outcome of one test case.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CaseResult {
    /// Position of the case in the list (0-based).
    pub index: usize,
    /// True when every expected output matched.
    pub ok: bool,
    /// False if the outputs were still changing after 256 steps.
    pub settled: bool,
    /// All outputs (null when a trit is disconnected).
    pub outputs: BTreeMap<String, Option<i32>>,
    /// Human-readable differences.
    pub mismatches: Vec<String>,
}

/// Summary of a test run.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TestReport {
    /// Chip tested.
    pub chip: String,
    /// Cases that passed.
    pub passed: usize,
    /// Cases that failed.
    pub failed: usize,
    /// Every failed case first, then up to 20 passing ones.
    pub results: Vec<CaseResult>,
    /// Passing cases left out of `results` (failures are never left out).
    pub omitted_passing: usize,
}

/// Runs test cases against a chip, in order, on one simulation: state carries
/// from case to case, so sequential circuits can be tested by driving their
/// clock input (CLOCK chips stay low in tests; use an input pin as the clock,
/// going -1, 0, +1, 0). For checking every input combination of a
/// combinational chip against a formula, verify_circuit is simpler.
///
/// Each case: `{"inputs": {"A": 1, "B": -1}, "expect": {"Y": 0}}`. Values are
/// balanced integers; inputs not given keep their previous value. The report
/// lists every failure, then up to 20 passing cases.
///
/// With `clock` set to the name of the clock input, each case is one whole
/// clock cycle: its inputs are applied, the clock goes -1, 0, +1, 0 (inputs
/// are taken during -1, outputs change at +1) and `expect` is checked at the
/// end of the cycle. Do not give the clock in `inputs` then.
///
/// # Arguments
/// * `cases` - Inputs to apply and outputs to expect, in order.
/// * `clock` - Optional clock input: each case becomes one full clock cycle.
/// * `source` - Optional `.dtl` text to compile first (not saved).
/// * `chip` - Chip to test; defaults to the last chip of `source`.
/// * `project` - Project whose chips may be used; omit for the default.
#[tool(read_only, idempotent, open_world = false)]
pub async fn test_circuit(
    cases: Vec<TestCase>,
    clock: Option<String>,
    source: Option<String>,
    chip: Option<String>,
    project: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<TestReport>, ToolError> {
    if cases.is_empty() || cases.len() > MAX_CASES {
        return Err(ToolError::user(format!("give between 1 and {MAX_CASES} cases")));
    }
    let mut lib = ws.library(project.as_deref())?;
    let c = compile_and_pick(&mut lib, source.as_deref(), chip.as_deref())?;
    let mut sim = Simulator::build(&c, &lib, 1).map_err(|e| ToolError::user(e.to_string()))?;
    sim.steps_per_clock_transition = 0;

    let find = |pins: &[PinDescription], name: &str| pins.iter().position(|p| p.name.eq_ignore_ascii_case(name));
    let clock_pin = match clock.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => match find(&c.input_pins, name) {
            Some(i) if c.input_pins.get(i).is_some_and(|p| p.trit_count.get() == 1) => Some(i),
            Some(_) => return Err(ToolError::user(format!("clock '{name}' must be a 1-trit input"))),
            None => {
                return Err(ToolError::user(format!(
                    "{} has no input '{name}' to use as the clock",
                    c.name
                )));
            }
        },
        None => None,
    };
    let mut current = vec![0i32; c.input_pins.len()];
    if let Some(ci) = clock_pin
        && let Some(slot) = current.get_mut(ci)
    {
        // Start between cycles, with every latch closed.
        *slot = 0;
    }
    let (mut passed, mut failed) = (0, 0);
    let (mut bad, mut good) = (Vec::new(), Vec::new());
    for (index, case) in cases.iter().enumerate() {
        for (name, &value) in &case.inputs {
            let Some(i) = find(&c.input_pins, name) else {
                return Err(ToolError::user(format!(
                    "case {index}: {} has no input '{name}'",
                    c.name
                )));
            };
            if Some(i) == clock_pin {
                return Err(ToolError::user(format!(
                    "case {index}: '{name}' is the clock; with `clock` set, each case already runs a full cycle"
                )));
            }
            let width = c.input_pins.get(i).map_or(1, |p| p.trit_count.get());
            let half = (3i32.pow(width) - 1) / 2;
            if value.abs() > half {
                return Err(ToolError::user(format!(
                    "case {index}: input '{name}' has {width} trit(s); values go from -{half} to {half}"
                )));
            }
            if let Some(slot) = current.get_mut(i) {
                *slot = value;
            }
        }
        for name in case.expect.keys() {
            if find(&c.output_pins, name).is_none() {
                return Err(ToolError::user(format!(
                    "case {index}: {} has no output '{name}'",
                    c.name
                )));
            }
        }
        let (outs, settled) = match clock_pin {
            None => analysis::evaluate(&mut sim, &c, &current),
            Some(ci) => {
                let mut all_settled = true;
                let mut last = Vec::new();
                for phase in [-1, 0, 1, 0] {
                    if let Some(slot) = current.get_mut(ci) {
                        *slot = phase;
                    }
                    let (outs, settled) = analysis::evaluate(&mut sim, &c, &current);
                    all_settled &= settled;
                    last = outs;
                }
                (last, all_settled)
            }
        };
        let mut outputs = BTreeMap::new();
        let mut mismatches = Vec::new();
        for (p, s) in c.output_pins.iter().zip(&outs) {
            let w = p.trit_count.get();
            let value = (!s.any_disconnected(w)).then(|| s.value(w));
            if let Some((_, &want)) = case.expect.iter().find(|(n, _)| n.eq_ignore_ascii_case(&p.name))
                && value != Some(want)
            {
                let got = value.map_or("disconnected".to_string(), |v| v.to_string());
                mismatches.push(format!(
                    "{}: expected {want} ({}), got {got} ({})",
                    p.name,
                    PinState::from_value(want, w).to_trit_string(w),
                    s.to_trit_string(w)
                ));
            }
            outputs.insert(p.name.clone(), value);
        }
        let ok = mismatches.is_empty();
        let result = CaseResult {
            index,
            ok,
            settled,
            outputs,
            mismatches,
        };
        if ok {
            passed += 1;
            if good.len() < 20 {
                good.push(result);
            }
        } else {
            failed += 1;
            bad.push(result);
        }
    }
    let omitted_passing = passed - good.len();
    bad.extend(good);
    Ok(Json(TestReport {
        chip: c.name,
        passed,
        failed,
        results: bad,
        omitted_passing,
    }))
}

/// A combination that broke the rule.
#[derive(Debug, Serialize, JsonSchema)]
pub struct VerifyFailure {
    /// Every pin value (null for a disconnected output).
    pub values: BTreeMap<String, Option<i64>>,
    /// Which rule failed, with both sides evaluated.
    pub message: String,
}

/// Result of checking a rule over every input combination.
#[derive(Debug, Serialize, JsonSchema)]
pub struct VerifyResult {
    /// Chip checked.
    pub chip: String,
    /// Input combinations tried.
    pub combinations: usize,
    /// Combinations where every rule held.
    pub passed: usize,
    /// Combinations where a rule failed.
    pub failed: usize,
    /// Up to 20 example failures, spread over all the failing combinations.
    pub failures: Vec<VerifyFailure>,
    /// How many failures are in `failures` (the rest are left out).
    pub shown: usize,
}

/// Checks a combinational chip against a rule for EVERY input combination
/// (up to 10 input trits, 59049 combinations) and reports only the failures:
/// the count, plus up to 20 examples spread over them. Much cheaper than
/// listing test cases.
///
/// The rule is an integer relation over pin names (balanced values), with
/// `+ - *`, parentheses and `==` / `!=`; several rules can be separated by
/// `;`. Functions: `min`, `max`, `sign`, `abs`, `wrap(x, n)` (wrap into n
/// trits), `tmin(a, b)` / `tmax(a, b)` (trit-wise MIN/MAX), `trit(x, i)`
/// (trit i, 0 = lowest) and `select(s, n, z, p)` (n, z or p for s < 0, = 0,
/// > 0). Quote pin names with spaces: `"OUT 2"`.
///
/// Examples: `S + 27*COUT == X + Y + CIN` (adder), `Y == wrap(X + 1, 3)`
/// (incrementer), `Y == select(S, A, B, C)` (3-way mux).
///
/// # Arguments
/// * `rule` - The rule(s) every combination must satisfy.
/// * `source` - Optional `.dtl` text to compile first (not saved).
/// * `chip` - Chip to check; defaults to the last chip of `source`.
/// * `project` - Project whose chips may be used; omit for the default.
#[tool(read_only, idempotent, open_world = false)]
pub async fn verify_circuit(
    rule: String,
    source: Option<String>,
    chip: Option<String>,
    project: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<VerifyResult>, ToolError> {
    let mut lib = ws.library(project.as_deref())?;
    let c = compile_and_pick(&mut lib, source.as_deref(), chip.as_deref())?;
    let report = dtl_core::verify::verify(&c, &lib, &rule, 20).map_err(|e| ToolError::user(e.to_string()))?;
    let shown = report.failures.len();
    Ok(Json(VerifyResult {
        shown,
        chip: c.name,
        combinations: report.combinations,
        passed: report.passed,
        failed: report.failed,
        failures: report
            .failures
            .into_iter()
            .map(|f| VerifyFailure {
                values: f.values,
                message: f.message,
            })
            .collect(),
    }))
}

/// Result of saving a circuit.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SaveResult {
    /// Project the chips were saved into.
    pub project: String,
    /// Chips added to (or replaced in) the project library.
    pub saved: Vec<String>,
    /// The `.dtl` file written in the project's Circuits folder.
    pub file: String,
}

/// Saves a `.dtl` circuit into a project: its chips join the project library
/// (replacing chips with the same names), and the source is written to the
/// project's `Circuits/` folder, so the Digital Ternary Logic app shows them
/// at once if it is open. Check and test the circuit first.
///
/// # Arguments
/// * `source` - The `.dtl` text.
/// * `file` - File name in Circuits/ (without .dtl); defaults to the first chip's name.
/// * `project` - Project name; omit for the server's default project.
#[tool(destructive, idempotent, open_world = false)]
pub async fn save_circuit(
    source: String,
    file: Option<String>,
    project: Option<String>,
    ws: State<Workspace>,
) -> Result<Json<SaveResult>, ToolError> {
    let dir = ws.require_project(project.as_deref())?;
    let _guard = ws.write_lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut proj = ws.load(&dir)?;
    let chips = netlist::compile(&source, &proj.library).map_err(|e| ToolError::user(error_text(&e)))?;
    let base = file
        .as_deref()
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(|f| f.trim_end_matches(".dtl").to_string())
        .or_else(|| chips.first().map(|c| c.name.clone()))
        .unwrap_or_else(|| "circuit".into());
    let file_name = chip_file_name(&base).replace(".json", ".dtl");
    let circuits = dir.join("Circuits");
    std::fs::create_dir_all(&circuits).map_err(|_| ToolError::user("cannot create the Circuits folder"))?;
    std::fs::write(circuits.join(&file_name), &source).map_err(|_| ToolError::user("cannot write the circuit file"))?;
    let mut saved = Vec::new();
    for c in chips {
        let name = c.name.clone();
        proj.save_chip(c)
            .map_err(|_| ToolError::user(format!("cannot save chip {name}")))?;
        saved.push(name);
    }
    let project = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    Ok(Json(SaveResult {
        project,
        saved,
        file: format!("Circuits/{file_name}"),
    }))
}

/// Returns a project chip as `.dtl` text (ready to edit and save again), or
/// the signature of a built-in chip.
///
/// # Arguments
/// * `name` - Chip name.
/// * `project` - Project name; omit for the server's default project.
#[tool(read_only, idempotent, open_world = false)]
pub async fn get_chip(name: String, project: Option<String>, ws: State<Workspace>) -> Result<String, ToolError> {
    let lib = ws.library(project.as_deref())?;
    let Some(c) = netlist::lookup_chip(&lib, &name) else {
        return Err(ToolError::user(format!("no chip named '{name}'; call list_chips")));
    };
    if c.chip_type == ChipType::Custom {
        Ok(netlist::to_text(c, &lib))
    } else {
        Ok(format!("built-in chip: {}", signature(c)))
    }
}

/// Deletes a chip from a project and removes it from every chip that uses it.
/// A `.dtl` file in Circuits/ that defines it brings it back when that file
/// changes.
///
/// # Arguments
/// * `name` - Chip name.
/// * `project` - Project name; omit for the server's default project.
#[tool(destructive, open_world = false)]
pub async fn delete_chip(name: String, project: Option<String>, ws: State<Workspace>) -> Result<String, ToolError> {
    let dir = ws.require_project(project.as_deref())?;
    let _guard = ws.write_lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut proj = ws.load(&dir)?;
    if proj.library.is_builtin(&name) {
        return Err(ToolError::user(format!("{name} is a built-in chip")));
    }
    proj.delete_chip(&name)
        .map_err(|_| ToolError::user(format!("no project chip named '{name}'")))?;
    Ok(format!("deleted {name}"))
}

/// Projects on this machine.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ProjectList {
    /// Project names.
    pub projects: Vec<String>,
    /// The project used when a call names none, if any.
    pub default_project: Option<String>,
}

/// Lists the Digital Ternary Logic projects.
#[tool(read_only, idempotent, open_world = false)]
pub async fn list_projects(ws: State<Workspace>) -> Json<ProjectList> {
    let default_project = ws
        .default_project
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(str::to_string);
    Json(ProjectList {
        projects: Project::list(&ws.projects_dir),
        default_project,
    })
}

/// Creates an empty project.
///
/// # Arguments
/// * `name` - Project name (letters, digits, spaces; no slashes).
#[tool(idempotent = false, open_world = false)]
pub async fn create_project(name: String, ws: State<Workspace>) -> Result<String, ToolError> {
    let name = name.trim();
    if name.is_empty() || name.len() > 64 || name.contains(['/', '\\', ':']) || name.starts_with('.') {
        return Err(ToolError::user(
            "use a plain name of up to 64 characters, without slashes",
        ));
    }
    let _guard = ws.write_lock.lock().unwrap_or_else(|e| e.into_inner());
    let p = Project::create(&ws.projects_dir, name).map_err(|e| ToolError::user(e.to_string()))?;
    let _ = std::fs::create_dir_all(p.dir().join("Circuits"));
    Ok(format!("created project '{name}'"))
}

// ------------------------------------------------------------------------
// Resources and prompts
// ------------------------------------------------------------------------

/// Complete reference of the `.dtl` circuit format: values, gates, syntax,
/// built-in chips and workflow. Read this before writing circuits.
#[resource("dtl://docs/format", mime_type = "text/markdown")]
fn format_reference() -> String {
    FORMAT_DOC.to_string()
}

/// A worked example: a balanced-ternary half adder and full adder built from
/// the five basic gates.
#[resource("dtl://examples/arithmetic", mime_type = "text/plain")]
fn example_arithmetic() -> String {
    EXAMPLE.to_string()
}

/// Tested storage chips: latch, edge-triggered flip-flop and 1/3/6-trit
/// registers, with the ternary two-phase clocking they rely on.
#[resource("dtl://examples/storage", mime_type = "text/plain")]
fn example_storage() -> String {
    include_str!("../../../examples/storage.dtl").to_string()
}

/// Specification of T27, a small front-panel computer (3-trit data, 27
/// words): instruction set, execution, panel, build plan and test programs.
#[resource("dtl://docs/t27", mime_type = "text/markdown")]
fn t27_spec() -> String {
    include_str!("../../../docs/T27.md").to_string()
}

/// Guides the model through designing, verifying and saving a ternary chip.
///
/// # Arguments
/// * `goal` - What the chip should do.
#[prompt]
fn design_chip(goal: String) -> String {
    format!(
        "Design a balanced-ternary chip for Digital Ternary Logic.\n\
         Goal: {goal}\n\n\
         1. Read the resource dtl://docs/format (and dtl://examples/arithmetic for a worked example).\n\
         2. Call list_chips to see what you can build from.\n\
         3. Write the circuit in .dtl. Prefer small helper chips you can test one by one.\n\
         4. Call check_circuit and fix every error.\n\
         5. Verify behaviour: truth_table for small chips, verify_circuit with a formula for larger combinational chips, test_circuit for sequential chips.\n\
         6. When the results are right, call save_circuit and summarise the chip's pins and behaviour."
    )
}

/// The server, with every tool, resource and prompt registered.
pub fn builder(ws: Workspace) -> ServerBuilder {
    Server::builder("digital-ternary-logic", env!("CARGO_PKG_VERSION"))
        .title("Digital Ternary Logic")
        .instructions(
            "Design balanced-ternary (-1, 0, +1) logic circuits for the Digital Ternary Logic simulator. \
             Read dtl://docs/format first. Workflow: list_chips -> write .dtl -> check_circuit -> \
             truth_table / verify_circuit / test_circuit -> save_circuit. Storage chips: dtl://examples/storage. \
             For the T27 computer project, follow dtl://docs/t27.",
        )
        .state(ws)
        .tool::<list_chips>()
        .tool::<check_circuit>()
        .tool::<truth_table>()
        .tool::<test_circuit>()
        .tool::<verify_circuit>()
        .tool::<save_circuit>()
        .tool::<get_chip>()
        .tool::<delete_chip>()
        .tool::<list_projects>()
        .tool::<create_project>()
        .resource::<format_reference>()
        .resource::<example_arithmetic>()
        .resource::<example_storage>()
        .resource::<t27_spec>()
        .prompt::<design_chip>()
}

/// Builds the server.
///
/// # Errors
///
/// Fails only if the tool definitions are invalid.
pub fn server(ws: Workspace) -> Result<Server, BuildError> {
    builder(ws).build()
}
