//! Repeated, correctness-checked measurements. This is not a language evaluator.
use pear_core::contracts::{BuildOptions, CheckOptions, CheckResult, ProofStatus, Target};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let output = output_directory(&args);
    match benchmark(&args, &output) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            let _ = write_json(
                &output.join("benchmark-failure.json"),
                &json!({"error": error}),
            );
            let _ = write_json(
                &output.join("benchmark-result.json"),
                &json!({
                    "observations": [{
                        "status": "failed", "observed": error,
                        "evidence": ["benchmark-failure.json"]
                    }]
                }),
            );
            eprintln!("benchmark: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn output_directory(args: &[String]) -> PathBuf {
    option(args, "--output")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("GROUNDWORK_EVIDENCE_DIR").map(PathBuf::from))
        .unwrap_or_else(|| ".groundwork/tmp/benchmarks".into())
}

fn benchmark(args: &[String], output: &Path) -> Result<(), String> {
    for pair in args.chunks(2) {
        match pair {
            [flag, _] if flag == "--samples" || flag == "--output" => {}
            [flag] => return Err(format!("Missing value after {flag}.")),
            _ => return Err(format!("Unknown benchmark option: {}.", pair[0])),
        }
    }
    let samples = option(args, "--samples")
        .unwrap_or("5")
        .parse::<usize>()
        .map_err(|error| error.to_string())?;
    if samples < 3 {
        return Err("Use at least three samples.".into());
    }
    io(fs::create_dir_all(output))?;
    let pear = std::env::var_os("PEAR_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/debug/pear"));
    let workload = io(fs::read_to_string("benchmarks/workload.pr"))?;
    let model = io(fs::read_to_string("examples/model_guarded.pr"))?
        + "\nfn caller(s: Score) -> Bool { passed(s) }\n";
    let edited_model = model.replacen("s >= 80", "s >= 79", 1);
    let workload_path = output.join("workload.pr");
    io(fs::write(&workload_path, &workload))?;
    io(fs::write(output.join("model-before.pr"), &model))?;
    io(fs::write(output.join("model-after.pr"), &edited_model))?;
    let mut raw = json!({
        "samples": [],
        "workload": {"source": workload, "expected_stdout": "550000\n", "iterations": 10000},
        "edit": {"before": model, "after": edited_model, "replacement": ["s >= 80", "s >= 79"]},
        "environment": {
            "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
            "pear_binary": pear,
            "pear_version": env!("CARGO_PKG_VERSION"),
            "driver_debug_assertions": cfg!(debug_assertions), "optimization": 0
        },
        "method": {
            "process-startup": "Wall time for a fresh pear --version process through exit. No language execution.",
            "orc-startup": "Backend timer before generated entry. Includes setup and bootstrap compilation.",
            "generated-execution": "Backend timer around generated entry. Includes first-call lazy compilation.",
            "clean-check": "In-process full check with an empty cache.",
            "unchanged-check": "In-process check of identical source with persisted results.",
            "one-line-edit-check": "In-process check after one body expression changes from 80 to 79.",
            "native-compilation": "Fresh CLI process through native link at -O 0, including checking. Each workload/sample has an empty Pear cache for cold, then the same path/cache for unchanged and one body edit. OS filesystem caches are not flushed. Executable output is checked outside the timer."
        }
    });
    write_json(&output.join("measurements.json"), &raw)?;
    let checked = check(
        &workload_path,
        &CheckOptions {
            cache_dir: None,
            ..CheckOptions::default()
        },
    )?;
    if !checked.is_ok() {
        return Err(format!(
            "Workload did not check: {:?}",
            checked.program.diagnostics
        ));
    }
    let mut trials = vec![];
    let mut measurements: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for sample in 0..samples {
        let start = Instant::now();
        let startup = io(Command::new(&pear).arg("--version").output())?;
        let process_seconds = start.elapsed().as_secs_f64();
        if !startup.status.success() || !startup.stdout.starts_with(b"pear ") {
            return Err("The process startup workload failed.".into());
        }
        let options = BuildOptions {
            target: Target::Jit,
            cache_dir: output.join(format!("backend-{sample}")),
            ..BuildOptions::default()
        };
        let run = pear_backend::run(&checked, &[], &options).map_err(diagnostics)?;
        trials.push(json!({
            "sample": sample,
            "process_startup_seconds": process_seconds,
            "orc_startup_seconds": run.startup_seconds,
            "generated_execution_seconds": run.execution_seconds,
            "stdout": run.stdout, "stderr": run.stderr, "exit_code": run.exit_code,
            "compiled_functions": run.compiled_functions
        }));
        raw["samples"] = json!(trials);
        write_json(&output.join("measurements.json"), &raw)?;
        if run.exit_code != 0 || run.stdout != "550000\n" {
            return Err(format!("Generated-code workload failed: {run:?}"));
        }
        if run.startup_seconds <= 0.0 || run.execution_seconds <= 0.0 {
            return Err("Backend did not return separate measured timings.".into());
        }
        let directory = output.join(format!("check-{}-{sample}", std::process::id()));
        io(fs::create_dir(&directory))?;
        let source = directory.join("model.pr");
        io(fs::write(&source, &model))?;
        let options = CheckOptions {
            cache_dir: Some(directory.join("cache")),
            ..CheckOptions::default()
        };
        let (clean, clean_seconds) = timed_check(&source, &options)?;
        let (warm, warm_seconds) = timed_check(&source, &options)?;
        io(fs::write(&source, &edited_model))?;
        let (edit, edit_seconds) = timed_check(&source, &options)?;
        let trial = &mut trials[sample];
        trial["clean_check_seconds"] = json!(clean_seconds);
        trial["unchanged_check_seconds"] = json!(warm_seconds);
        trial["one_line_edit_check_seconds"] = json!(edit_seconds);
        trial["clean"] = check_observation(&clean);
        trial["unchanged"] = check_observation(&warm);
        trial["one_line_edit"] = check_observation(&edit);
        raw["samples"] = json!(trials);
        write_json(&output.join("measurements.json"), &raw)?;
        if !clean.is_ok()
            || !warm.is_ok()
            || edit.is_ok()
            || !edit
                .proofs
                .iter()
                .any(|proof| proof.status == ProofStatus::Violation)
            || !warm.reused.iter().any(|key| key.starts_with("proof:"))
            || !edit.repeated.iter().any(|key| key.starts_with("proof:"))
            || !edit
                .reused
                .iter()
                .any(|key| key.starts_with("type:") && key.ends_with(".caller"))
        {
            return Err(format!(
                "Incremental correctness failed: clean={}, warm={:?}, edit={}",
                clean.is_ok(),
                warm.reused,
                check_observation(&edit)
            ));
        }
        for (name, seconds) in [
            ("process-startup", process_seconds),
            ("orc-startup", run.startup_seconds),
            ("generated-execution", run.execution_seconds),
            ("clean-check", clean_seconds),
            ("unchanged-check", warm_seconds),
            ("one-line-edit-check", edit_seconds),
        ] {
            measurements
                .entry(name.into())
                .or_default()
                .push(seconds * 1000.0);
        }
        trials[sample]["native_compilation"] =
            native_compilation(&pear, output, sample, &mut measurements)?;
        raw["samples"] = json!(trials);
        write_json(&output.join("measurements.json"), &raw)?;
    }
    let medians: Vec<Value> = measurements
        .into_iter()
        .map(|(name, mut values)| {
            values.sort_by(f64::total_cmp);
            let middle = values.len() / 2;
            let median = if values.len() % 2 == 0 {
                (values[middle - 1] + values[middle]) / 2.0
            } else {
                values[middle]
            };
            json!({"name": name, "value": median, "unit": "ms"})
        })
        .collect();
    write_json(
        &output.join("benchmark-result.json"),
        &json!({
            "observations": [{
                "status": "passed",
                "observed": "Every generated-code sample returned 550000. The body edit reused a caller type check, repeated the proof, and found a violation. Cold, unchanged and edited native hello and 32-function builds produced the expected output.",
                "evidence": ["measurements.json", "workload.pr", "model-before.pr", "model-after.pr"]
            }],
            "measurements": medians,
            "context": {"samples": samples, "iterations": 10000, "backend": "LLVM ORC and native", "statistic": "median"}
        }),
    )?;
    println!("{}", output.join("benchmark-result.json").display());
    Ok(())
}

fn native_compilation(
    pear: &Path,
    output: &Path,
    sample: usize,
    measurements: &mut BTreeMap<String, Vec<f64>>,
) -> Result<Value, String> {
    let mut functions = String::new();
    for n in 0..32 {
        functions.push_str(&format!("fn value{n}() -> Nat {{ {n} }}\n"));
    }
    functions.push_str("fn total() -> Nat { ");
    functions.push_str(
        &(0..32)
            .map(|n| format!("value{n}()"))
            .collect::<Vec<_>>()
            .join(" + "),
    );
    functions.push_str(" }\nlog(total())\n");
    let edited_functions = functions.replacen("-> Nat { 31 }", "-> Nat { 32 }", 1);
    let mut results = vec![];
    for (name, before, after, expected, edited_expected) in [
        (
            "hello",
            "print(\"Hello\")\n",
            "print(\"Hallo\")\n",
            "Hello\n",
            "Hallo\n",
        ),
        (
            "functions",
            functions.as_str(),
            edited_functions.as_str(),
            "496\n",
            "497\n",
        ),
    ] {
        let directory = output.join(format!("compile-{name}-{}-{sample}", std::process::id()));
        io(fs::create_dir(&directory))?;
        let source = directory.join("main.pr");
        let cache = directory.join("cache");
        let executable = directory.join("program");
        let mut phases = vec![];
        for (phase, text, expected) in [
            ("cold", before, expected),
            ("unchanged", before, expected),
            ("edit", after, edited_expected),
        ] {
            if phase != "unchanged" {
                io(fs::write(&source, text))?;
            }
            let start = Instant::now();
            let compiled = io(Command::new(pear)
                .arg("compile")
                .arg(&source)
                .arg("--cache-dir")
                .arg(&cache)
                .args(["-O", "0", "-o"])
                .arg(&executable)
                .output())?;
            let seconds = start.elapsed().as_secs_f64();
            if !compiled.status.success() {
                return Err(format!(
                    "Native {name}/{phase} compilation failed ({}): {}{}",
                    compiled.status,
                    String::from_utf8_lossy(&compiled.stdout),
                    String::from_utf8_lossy(&compiled.stderr)
                ));
            }
            let run = io(Command::new(&executable).output())?;
            if !run.status.success() || run.stdout != expected.as_bytes() || !run.stderr.is_empty()
            {
                return Err(format!("Native {name}/{phase} output mismatch: {run:?}"));
            }
            let bytes = io(fs::metadata(&executable))?.len();
            phases.push(json!({
                "phase": phase, "seconds": seconds, "executable_bytes": bytes,
                "stdout": expected, "exit_code": run.status.code()
            }));
            measurements
                .entry(format!("native-{name}-{phase}"))
                .or_default()
                .push(seconds * 1000.0);
        }
        results.push(json!({
            "workload": name, "source": source, "cache": cache, "executable": executable,
            "before": before, "after": after, "phases": phases
        }));
    }
    Ok(json!(results))
}

fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == name)
        .map(|pair| pair[1].as_str())
}

fn diagnostics(errors: Vec<pear_core::Diagnostic>) -> String {
    errors
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

fn check(path: &Path, options: &CheckOptions) -> Result<CheckResult, String> {
    pear_cli::check_file(path, options).map_err(diagnostics)
}

fn timed_check(path: &Path, options: &CheckOptions) -> Result<(CheckResult, f64), String> {
    let start = Instant::now();
    let result = check(path, options)?;
    Ok((result, start.elapsed().as_secs_f64()))
}

fn check_observation(result: &CheckResult) -> Value {
    json!({"ok": result.is_ok(), "proofs": result.proofs, "reused": result.reused, "repeated": result.repeated})
}

fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    io(fs::write(path, format!("{value:#}")))
}

fn io<T>(result: std::io::Result<T>) -> Result<T, String> {
    result.map_err(|error| error.to_string())
}
