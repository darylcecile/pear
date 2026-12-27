//! The Pear command line and its shared, check-only compiler pipeline.

pub mod lsp;
mod options;
mod output;
mod testing;

use options::{Command, Options};
use output::Report;
use pear_core::{
    Diagnostic, SourceFile, Span,
    contracts::{CheckOptions, CheckResult, ModuleUnit, Target},
};
use std::{
    fs,
    io::{self, IsTerminal, Write},
    path::Path,
};

pub const HELP: &str = "\
Pear — check and compile Pear source

Usage: pear <check|expand|test|run|compile|lint|fmt> [FILE ...] [OPTIONS]
       pear lsp [serve|install]

  check              Check types, ownership, effects, and required proofs.
  expand             Show annotations and generated Pear declarations.
  test               Run @test functions in files or directories with LLVM ORC.
  run                Run checked code with LLVM ORC.
  compile            Build a native executable or a WebAssembly module.
  lint               Check source and report unused imports.
  fmt                Format source with two spaces per level.
  lsp                Run the language server; `pear lsp install` sets up editors.

Options:
  --json             Write one JSON result to standard output.
  --proof-limit N    Stop a model search after N states (default: 100000).
  --cache-dir DIR    Store reusable proof results in DIR.
  --no-cache         Do not read or write the proof cache.
  -I, --search-path DIR
                     Add a module search directory.
  --target TARGET    Compile for native (default) or wasm.
  -o, --output FILE  Set the compile output path.
  --record FILE      Record actual effect calls during run for Replay.
  -O, --optimize N   Set optimization level 0 through 3.
  --debug            Keep backend debug information.
  --check            For fmt, fail if a file needs formatting.
  --stdout           For fmt, print one formatted file without changing it.
  --                 Pass the remaining arguments to the program with run.
  -h, --help         Show this help.
  -V, --version      Show the compiler version.

With no file, check, expand, test, lint, and fmt use .pr files in the current directory.
Run and compile use main.pr, or the sole .pr file in that directory.
";

pub fn check_file(path: &Path, options: &CheckOptions) -> Result<CheckResult, Vec<Diagnostic>> {
    options
        .validate()
        .map_err(|message| vec![file_error(path, message)])?;
    let source = read_source(path)?;
    let program = pear_parser::parse(&source)?;
    check_entry(path, ModuleUnit { source, program }, options)
}

fn check_entry(
    path: &Path,
    mut entry: ModuleUnit,
    options: &CheckOptions,
) -> Result<CheckResult, Vec<Diagnostic>> {
    let mut search_paths = vec![path.parent().unwrap_or(Path::new(".")).to_path_buf()];
    search_paths.extend(options.search_paths.iter().cloned());
    let mut modules = pear_checker::load_modules(&entry, &search_paths)?;
    pear_checker::expand_macros(&mut entry, &mut modules)?;
    pear_checker::lower_views(&mut entry, &mut modules)?;
    let mut cache = options
        .cache_dir
        .as_ref()
        .map(|directory| pear_verifier::IncrementalCache::new(directory.clone()));
    let previous = match &mut cache {
        Some(cache) => cache.prepare(&entry, &modules)?,
        None => None,
    };
    let program = match previous {
        Some((previous, reusable)) => {
            pear_checker::check_reusing(entry, modules, &previous, &reusable)
        }
        None => pear_checker::check(entry, modules),
    };
    let (proofs, reused, repeated) = if !program.is_ok() {
        (vec![], vec![], vec![])
    } else if let Some(cache) = &mut cache {
        cache.verify(&program, options.proof_limit)?
    } else {
        (
            pear_verifier::verify(&program, options.proof_limit),
            vec![],
            vec![],
        )
    };
    Ok(CheckResult {
        program,
        proofs,
        diagnostics: vec![],
        reused,
        repeated,
    })
}

fn read_source(path: &Path) -> Result<SourceFile, Vec<Diagnostic>> {
    fs::read_to_string(path)
        .map(|text| SourceFile::new(path.to_string_lossy(), text))
        .map_err(|error| vec![file_error(path, format!("Cannot read source: {error}"))])
}

fn file_error(path: &Path, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(
        "P500",
        message,
        Span {
            file: path.to_string_lossy().into_owned(),
            ..Span::default()
        },
    )
}

/// Execute a command with explicit output streams for embedding and testing.
pub fn run_with_io(arguments: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    run(arguments, stdout, stderr, false)
}

fn run(
    arguments: &[String],
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
    live_stdout: bool,
) -> i32 {
    if arguments.first().is_some_and(|command| command == "lsp") {
        return lsp::run(&arguments[1..], stdout, stderr);
    }
    let json = arguments
        .iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--json");
    let options = match Options::parse(arguments) {
        Ok(options) => options,
        Err(message) => return output::usage_error(&message, json, stdout, stderr),
    };
    if options.command == Command::Help {
        return if stdout.write_all(HELP.as_bytes()).is_ok() {
            0
        } else {
            3
        };
    }
    if options.command == Command::Version {
        return if writeln!(stdout, "pear {}", env!("CARGO_PKG_VERSION")).is_ok() {
            0
        } else {
            3
        };
    }
    let paths = match options.paths() {
        Ok(paths) => paths,
        Err(message) => return output::usage_error(&message, options.json, stdout, stderr),
    };
    let mut report = Report::default();
    if options.command == Command::Test {
        testing::run(&paths, &options, &mut report);
        return report.write(options.json, stdout, stderr);
    }
    for path in paths {
        if options.command == Command::Format {
            format_file(&path, &options, &mut report);
        } else {
            check_and_execute(&path, &options, &mut report, live_stdout);
        }
    }
    report.write(options.json, stdout, stderr)
}

pub fn run_cli(arguments: &[String]) -> i32 {
    run(
        arguments,
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
        true,
    )
}

fn format_file(path: &Path, options: &Options, report: &mut Report) {
    let source = match read_source(path) {
        Ok(source) => source,
        Err(diagnostics) => return report.fail(diagnostics),
    };
    let formatted = match pear_parser::format(&source) {
        Ok(formatted) => formatted,
        Err(diagnostics) => return report.fail(diagnostics),
    };
    let changed = source.text != formatted;
    if options.format_stdout {
        report.stdout.push_str(&formatted);
    } else if changed && !options.format_check {
        if let Err(error) = fs::write(path, formatted) {
            return report.fail(vec![file_error(
                path,
                format!("Cannot write source: {error}"),
            )]);
        }
    }
    if options.format_check && changed {
        report.exit_code = report.exit_code.max(1);
    }
    report
        .files
        .push(serde_json::json!({"file": path, "changed": changed}));
}

fn check_and_execute(path: &Path, options: &Options, report: &mut Report, live_stdout: bool) {
    let mut checked = match check_file(path, &options.check) {
        Ok(checked) => checked,
        Err(diagnostics) => return report.fail(diagnostics),
    };
    if options.command == Command::Lint {
        checked
            .diagnostics
            .extend(pear_verifier::lint(&checked.program.entry.program));
    }
    report.add_check(&checked);
    if options.command == Command::Expand {
        report.add_expansions(&checked);
    }
    if !checked.is_ok() {
        report.exit_code = report.exit_code.max(1);
        return;
    }
    let mut build = options.build.clone();
    match options.command {
        Command::Run => {
            build.target = Target::Jit;
            let stream = live_stdout
                && !options.json
                && (checked.program.modules.contains_key("std.cli")
                    || (io::stdout().is_terminal()
                        && checked.program.modules.contains_key("std.terminal")));
            match pear_backend::run_with_output(&checked, &options.arguments, &build, stream) {
                Ok(result) => {
                    report.exit_code = if result.runtime_failed {
                        4
                    } else {
                        result.exit_code
                    };
                    report.stdout.push_str(&result.stdout);
                    report.stderr.push_str(&result.stderr);
                    report.execution = Some(serde_json::json!({
                        "exit_code": result.exit_code,
                        "runtime_failed": result.runtime_failed,
                        "startup_seconds": result.startup_seconds,
                        "execution_seconds": result.execution_seconds,
                        "compiled_functions": result.compiled_functions,
                        "recording": options.build.record_path
                    }));
                }
                Err(diagnostics) => report.fail(diagnostics),
            }
        }
        Command::Compile => match pear_backend::compile(&checked, &build) {
            Ok(artifact) => {
                report.artifact = Some(serde_json::json!({
                    "path": artifact.path,
                    "target": artifact.target,
                    "llvm_ir": artifact.llvm_ir,
                    "generated_c": artifact.generated_c
                }))
            }
            Err(diagnostics) => report.fail(diagnostics),
        },
        _ => {}
    }
}
