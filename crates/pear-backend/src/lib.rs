//! LLVM code generation for the checked Pear syntax tree.

mod cache;
mod debug;
mod entry;
mod jit;
mod llvm;
mod lower;
mod toolchain;

use pear_core::{
    Diagnostic, Span,
    contracts::{BuildArtifact, BuildOptions, CheckResult, RunResult, Target},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};
pub use toolchain::discover_toolchain;

type Result<T> = std::result::Result<T, Vec<Diagnostic>>;

fn error(message: impl Into<String>) -> Vec<Diagnostic> {
    vec![Diagnostic::error("P500", message, Span::default())]
}

fn gate(result: &CheckResult, options: &BuildOptions) -> Result<()> {
    options.validate().map_err(error)?;
    if result.is_ok() {
        return Ok(());
    }
    let mut diagnostics = result.program.diagnostics.clone();
    diagnostics.extend(result.diagnostics.clone());
    for proof in result
        .proofs
        .iter()
        .filter(|proof| proof.blocks_execution())
    {
        diagnostics.extend(error(format!(
            "required proof {} is {:?}: {}",
            proof.name, proof.status, proof.reason
        )));
    }
    if !pear_core::diagnostic::has_errors(&diagnostics) {
        diagnostics.extend(error("a required model has no matching proved result"));
    }
    Err(diagnostics)
}

fn io<T>(value: std::io::Result<T>) -> Result<T> {
    value.map_err(|failure| error(failure.to_string()))
}

fn execute(command: &mut Command) -> Result<std::process::Output> {
    let output = command.output().map_err(|failure| {
        error(format!(
            "cannot execute {}: {failure}",
            command.get_program().to_string_lossy()
        ))
    })?;
    if !output.status.success() {
        return Err(error(format!(
            "{} failed ({}): {}",
            command.get_program().to_string_lossy(),
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(output)
}

const RUNTIME_FILES: &[&str] = &[
    "pear_runtime.h",
    "pear_scalar.h",
    "pear_runtime.c",
    "pear_task.h",
    "pear_task.c",
    "pear_scheduler.h",
    "pear_wait.c",
    "pear_cli.c",
    "pear_std.c",
    "pear_packed.c",
    "pear_document.c",
    "pear_batch.c",
    "pear_native.h",
    "pear_process.c",
    "pear_regex.c",
    "pear_captures.c",
    "pear_unicode.c",
    "pear_categories.inc",
];

const DESKTOP_RUNTIME_FILES: &[&str] = &[
    "desktop/window.h",
    "desktop/bindings.c",
    "desktop/gtk.c",
    "desktop/appkit.m",
];

fn runtime_dir() -> PathBuf {
    if let Ok(executable) = std::env::current_exe()
        && let Ok(executable) = executable.canonicalize()
        && let Some(bin) = executable.parent()
    {
        let installed = bin.join("../share/pear/runtime");
        if installed.is_dir() {
            return installed;
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime")
}

fn protect_sources(result: &CheckResult, output: &Path) -> Result<()> {
    if let Ok(path) = output.canonicalize() {
        for unit in std::iter::once(&result.program.entry).chain(result.program.modules.values()) {
            if Path::new(&unit.source.path)
                .canonicalize()
                .is_ok_and(|source| source == path)
            {
                return Err(error("output path would overwrite a Pear source file"));
            }
        }
    }
    Ok(())
}

struct WorkDir {
    path: PathBuf,
    retain: bool,
}

impl WorkDir {
    fn new(options: &BuildOptions) -> Result<Self> {
        io(fs::create_dir_all(&options.cache_dir))?;
        Self::in_dir(&options.cache_dir)
    }

    fn in_dir(directory: &Path) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = io(directory.canonicalize())?;
        loop {
            let path = root.join(format!(
                "backend-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        retain: false,
                    });
                }
                Err(failure) if failure.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(failure) => return Err(error(failure.to_string())),
            }
        }
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        if !self.retain {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// Compile the same checked program used by the JIT to a native or WASI command.
pub fn compile(result: &CheckResult, options: &BuildOptions) -> Result<BuildArtifact> {
    gate(result, options)?;
    if options.record_path.is_some() {
        return Err(error("recording is available with run, not compile"));
    }
    if options.target == Target::Jit {
        return Err(error("use run for the JIT target"));
    }
    let ui = result.program.modules.contains_key("std.ui");
    if ui && options.target == Target::Wasm {
        return Err(error(
            "std.ui requires a native target; WebAssembly is not supported",
        ));
    }
    let ui_host = ui.then(|| toolchain::ui_host(false)).transpose()?;
    let tools = discover_toolchain(options.target == Target::Wasm)?;
    let mut program = lower::lower(&result.program, false)?;
    let families = program.prune();
    let mut work = WorkDir::new(options)?;
    let ir_path = work.path.join("program.ll");
    let desktop =
        options.target == Target::Native && result.program.modules.contains_key("std.desktop");
    let scheduler = (program.uses_scheduler() && options.target == Target::Native)
        .then(|| toolchain::scheduler(false))
        .transpose()?;
    let cache = cache::Cache::new(&tools, options, desktop)?
        .with_ui_host(ui_host.as_deref())?
        .with_scheduler(scheduler.as_deref())?;
    let output = options.output.clone().unwrap_or_else(|| {
        let stem = Path::new(&result.program.entry.source.path)
            .file_stem()
            .unwrap_or_else(|| std::ffi::OsStr::new("program"));
        PathBuf::from(stem).with_extension(if options.target == Target::Wasm {
            "wasm"
        } else {
            ""
        })
    });
    protect_sources(result, &output)?;
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    io(fs::create_dir_all(parent))?;
    // Link on the destination volume. Atomic replacement also preserves macOS signatures.
    let staging = WorkDir::in_dir(parent)?;
    let executable = staging.path.join("program.out");
    let mut objects = cache.objects(&program, &work.path, &ir_path)?;
    let flags = runtime_flags(desktop, ui, program.uses_scheduler(), &families);
    objects.push(cache.runtime(&flags, &work.path)?.0);
    if options.target == Target::Wasm {
        toolchain::compile_wasm(&tools, &objects, &executable)?;
    } else {
        let mut command = toolchain::clang(&tools, options);
        command.args(&objects);
        // Both toolkit staticlibs contain the same Rust standard library.
        if cfg!(target_os = "linux") && scheduler.is_some() && ui_host.is_some() {
            command.arg("-Wl,--allow-multiple-definition");
        }
        if let Some(scheduler) = scheduler {
            toolchain::link_scheduler(&mut command, &scheduler);
        }
        if let Some(host) = ui_host {
            toolchain::link_ui(&mut command, &host);
        }
        toolchain::link_flags(&mut command);
        if desktop {
            toolchain::desktop(&mut command)?;
        }
        command.arg("-o").arg(&executable);
        execute(&mut command)?;
    }
    io(fs::rename(&executable, &output))?;
    work.retain = true;
    Ok(BuildArtifact {
        format_version: 2,
        path: output,
        target: options.target,
        llvm_ir: ir_path,
    })
}

fn runtime_flags(desktop: bool, ui: bool, tasks: bool, families: &str) -> Vec<String> {
    let mut flags = vec![format!("-DPEAR_FAMILIES=({families})")];
    for (enabled, name) in [
        (desktop, "PEAR_DESKTOP"),
        (ui, "PEAR_UI"),
        (tasks, "PEAR_ASYNC"),
    ] {
        if enabled {
            flags.push(format!("-D{name}=1"));
        }
    }
    flags
}

/// Execute native code with LLVM ORC. Arguments exclude the program name.
/// User functions are compiled on first call.
pub fn run(
    result: &CheckResult,
    arguments: &[String],
    options: &BuildOptions,
) -> Result<RunResult> {
    run_with_output(result, arguments, options, false)
}

/// Interactive CLI programs can send prompts directly to the terminal instead of capturing stdout.
pub fn run_with_output(
    result: &CheckResult,
    arguments: &[String],
    options: &BuildOptions,
    live_stdout: bool,
) -> Result<RunResult> {
    gate(result, options)?;
    if let Some(path) = &options.record_path {
        let mut path = path.as_os_str().to_owned();
        if !path.to_string_lossy().ends_with(".json") {
            path.push(".json");
        }
        protect_sources(result, Path::new(&path))?;
    }
    jit::run(result, arguments, options, live_stdout)
}
