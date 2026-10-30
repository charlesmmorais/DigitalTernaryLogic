//! `dtl`: command-line tools for Digital Ternary Logic.
//!
//! Lets people and AI models write circuits as `.dtl` text, check them,
//! print their truth tables and import them into a project.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use dtl_core::analysis::{format_table, truth_table};
use dtl_core::netlist::{self, quote_name};
use dtl_core::project::{Project, default_projects_dir};
use dtl_core::{ChipDescription, ChipLibrary, ChipType, PinDescription};

const HELP: &str = "\
dtl - Digital Ternary Logic command-line tools

USAGE:
  dtl check  <file.dtl>... [-p <project>]   Validate files; print each chip's pins
  dtl table  <file.dtl> [CHIP] [-p <project>]
                                             Print the truth table of CHIP (default: last chip)
  dtl verify <file.dtl> CHIP 'RULE' [-p <project>]
                                             Check RULE (e.g. 'Y == -X') for every input combination
  dtl chips  [-p <project>]                 List the chips you can use, with their pins
  dtl import <file.dtl>... -p <project>     Compile and save the chips into a project
  dtl export <CHIP> -p <project>            Print a project chip as .dtl text
  dtl new    <project>                      Create a project (with its Circuits folder)
  dtl organize -p <project>                 Group bottom-bar chips by their .dtl file
  dtl projects                              List projects

<project> is a project name (looked up in the default projects folder) or a
path to a project folder. Without -p only the built-in chips are available.
Format reference: docs/DTL-FORMAT.md
";

struct Args {
    positional: Vec<String>,
    project: Option<String>,
}

fn parse_args(raw: &[String]) -> Result<Args, String> {
    let mut positional = Vec::new();
    let mut project = None;
    let mut it = raw.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-p" | "--project" => project = Some(it.next().ok_or("-p needs a project name or folder")?.clone()),
            _ => positional.push(a.clone()),
        }
    }
    Ok(Args { positional, project })
}

fn project_dir(spec: &str) -> PathBuf {
    let p = Path::new(spec);
    if p.join("ProjectDescription.json").is_file() || spec.contains(['/', '\\']) {
        p.to_path_buf()
    } else {
        default_projects_dir().join(spec)
    }
}

fn load_project(spec: &str) -> Result<Project, String> {
    let dir = project_dir(spec);
    let (p, problems) = Project::load(&dir).map_err(|e| format!("cannot open project {}: {e}", dir.display()))?;
    for problem in problems {
        eprintln!("warning: skipped {problem}");
    }
    Ok(p)
}

fn library(args: &Args) -> Result<ChipLibrary, String> {
    match &args.project {
        Some(spec) => Ok(load_project(spec)?.library),
        None => Ok(ChipLibrary::with_builtins()),
    }
}

fn read(path: &str) -> Result<String, String> {
    let len = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?.len();
    if len as usize > netlist::MAX_SOURCE_BYTES {
        return Err(format!("{path}: file is too large"));
    }
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

fn pins(pins: &[PinDescription]) -> String {
    if pins.is_empty() {
        return "(none)".into();
    }
    pins.iter()
        .map(|p| match p.trit_count.get() {
            1 => quote_name(&p.name),
            w => format!("{}:{w}", quote_name(&p.name)),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn summary(c: &ChipDescription) -> String {
    format!("{}  in: {}  out: {}", c.name, pins(&c.input_pins), pins(&c.output_pins))
}

/// Compiles files in order, each seeing the chips of the previous ones.
fn compile_files(files: &[String], lib: &mut ChipLibrary) -> Result<Vec<ChipDescription>, ()> {
    let mut all = Vec::new();
    let mut failed = false;
    for f in files {
        let src = match read(f) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: {e}");
                failed = true;
                continue;
            }
        };
        match netlist::compile(&src, lib) {
            Ok(chips) => {
                for c in chips {
                    lib.insert(c.clone());
                    all.push(c);
                }
            }
            Err(errors) => {
                failed = true;
                for e in errors {
                    if e.line > 0 {
                        eprintln!("{f}:{}: error: {}", e.line, e.message);
                    } else {
                        eprintln!("{f}: error: {}", e.message);
                    }
                }
            }
        }
    }
    if failed { Err(()) } else { Ok(all) }
}

fn run(raw: &[String]) -> Result<(), String> {
    let Some((cmd, rest)) = raw.split_first() else {
        print!("{HELP}");
        return Ok(());
    };
    let args = parse_args(rest)?;
    match cmd.as_str() {
        "check" => {
            if args.positional.is_empty() {
                return Err("check needs at least one .dtl file".into());
            }
            let mut lib = library(&args)?;
            let chips = compile_files(&args.positional, &mut lib).map_err(|()| "check failed".to_string())?;
            for c in chips {
                println!("ok  {}  ({} parts)", summary(&c), c.sub_chips.len());
            }
            Ok(())
        }
        "table" => {
            let file = args.positional.first().ok_or("table needs a .dtl file")?;
            let mut lib = library(&args)?;
            let chips = compile_files(std::slice::from_ref(file), &mut lib).map_err(|()| "table failed".to_string())?;
            let chip = match args.positional.get(1) {
                Some(name) => lib.get(name).cloned().ok_or(format!("no chip named {name}"))?,
                None => chips.last().cloned().ok_or("the file has no chips")?,
            };
            let rows = truth_table(&chip, &lib).map_err(|e| e.to_string())?;
            println!("{}", summary(&chip));
            print!("{}", format_table(&chip, &rows));
            if rows.iter().any(|r| !r.settled) {
                println!("note: some rows did not settle (the chip may oscillate or depend on a clock)");
            }
            Ok(())
        }
        "verify" => {
            let (Some(file), Some(name), Some(rule)) =
                (args.positional.first(), args.positional.get(1), args.positional.get(2))
            else {
                return Err("usage: dtl verify <file.dtl> CHIP \"RULE\"".into());
            };
            let mut lib = library(&args)?;
            compile_files(std::slice::from_ref(file), &mut lib).map_err(|()| "verify failed".to_string())?;
            let chip = lib.get(name).cloned().ok_or(format!("no chip named {name}"))?;
            let r = dtl_core::verify::verify(&chip, &lib, rule, 20).map_err(|e| e.to_string())?;
            println!("{}: {} of {} combinations pass", chip.name, r.passed, r.combinations);
            if r.failed > r.failures.len() {
                println!(
                    "  showing {} of {} failures, spread over all of them",
                    r.failures.len(),
                    r.failed
                );
            }
            for f in &r.failures {
                let values: Vec<String> = f
                    .values
                    .iter()
                    .map(|(k, v)| format!("{k}={}", v.map_or("?".to_string(), |v| v.to_string())))
                    .collect();
                println!("  FAIL {}  ({})", values.join(" "), f.message);
            }
            if r.failed > 0 {
                Err(format!("{} combinations fail", r.failed))
            } else {
                Ok(())
            }
        }
        "chips" => {
            let lib = library(&args)?;
            let mut chips: Vec<&ChipDescription> = lib
                .iter()
                .filter(|c| c.chip_type.dev_pin().is_none() && !c.chip_type.is_bus())
                .collect();
            chips.sort_by_key(|c| (c.chip_type == ChipType::Custom, c.name.clone()));
            let mut custom_header = false;
            println!("# built-in");
            for c in chips {
                if c.chip_type == ChipType::Custom && !custom_header {
                    println!("\n# project");
                    custom_header = true;
                }
                println!("{}", summary(c));
            }
            Ok(())
        }
        "import" => {
            let spec = args.project.as_deref().ok_or("import needs -p <project>")?;
            let mut project = load_project(spec)?;
            // Check every file first, so nothing is saved if one fails.
            let mut lib = project.library.clone();
            compile_files(&args.positional, &mut lib).map_err(|()| "import failed; nothing saved".to_string())?;
            for file in &args.positional {
                let mut lib = project.library.clone();
                let chips = compile_files(std::slice::from_ref(file), &mut lib)
                    .map_err(|()| format!("import of {file} failed"))?;
                let group = Path::new(file)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("CIRCUITS")
                    .to_string();
                let names = project
                    .save_chips_from_file(chips, &group)
                    .map_err(|e| format!("saving {file}: {e}"))?;
                for name in names {
                    println!("saved {name}");
                }
            }
            Ok(())
        }
        "export" => {
            let spec = args.project.as_deref().ok_or("export needs -p <project>")?;
            let name = args.positional.first().ok_or("export needs a chip name")?;
            let project = load_project(spec)?;
            let chip = project.library.get(name).ok_or(format!("no chip named {name}"))?;
            if chip.chip_type != ChipType::Custom {
                return Err(format!("{name} is a built-in chip"));
            }
            print!("{}", netlist::to_text(chip, &project.library));
            Ok(())
        }
        "organize" => {
            let spec = args.project.as_deref().ok_or("organize needs -p <project>")?;
            let mut project = load_project(spec)?;
            let groups = project.organize_by_circuit_files().map_err(|e| e.to_string())?;
            if groups.is_empty() {
                println!("nothing to group: no .dtl files in Circuits");
            } else {
                println!("grouped by file: {}", groups.join(", "));
            }
            Ok(())
        }
        "new" => {
            let name = args.positional.first().ok_or("new needs a project name")?;
            let p = Project::create(&default_projects_dir(), name).map_err(|e| e.to_string())?;
            let circuits = p.dir().join("Circuits");
            std::fs::create_dir_all(&circuits).map_err(|e| e.to_string())?;
            println!("created {}", p.dir().display());
            println!("drop .dtl files into {} and the app imports them", circuits.display());
            Ok(())
        }
        "projects" => {
            let dir = default_projects_dir();
            println!("# {}", dir.display());
            for p in Project::list(&dir) {
                println!("{p}");
            }
            Ok(())
        }
        "help" | "-h" | "--help" => {
            print!("{HELP}");
            Ok(())
        }
        other => Err(format!("unknown command '{other}'. Run `dtl help`")),
    }
}

fn main() -> ExitCode {
    for name in dtl_core::project::migrate_legacy_projects(&default_projects_dir()) {
        eprintln!("copied project '{name}' to {}", default_projects_dir().display());
    }
    let raw: Vec<String> = std::env::args().skip(1).collect();
    match run(&raw) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
