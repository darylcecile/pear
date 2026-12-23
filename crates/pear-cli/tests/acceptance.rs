mod support;

use serde_json::{Value, json};
use std::{fs, process::Command};
use support::{Fixture, cli, root};

#[test]
fn every_manifest_case_has_observed_cli_results() {
    let manifest: Value =
        serde_json::from_str(&fs::read_to_string(root().join("examples/expected.json")).unwrap())
            .unwrap();
    let mut observations = vec![];
    let mut failures = vec![];
    for case in manifest["valid"]
        .as_array()
        .unwrap()
        .iter()
        .chain(manifest["errors"].as_array().unwrap())
    {
        let id = case["id"].as_str().unwrap();
        let path = case["path"].as_str().unwrap();
        let phase = case["phase"].as_str().unwrap();
        let expected = &case["expected"];
        let mut problems = vec![];
        let command = if phase == "format" { "fmt" } else { phase };
        let mut args = vec![command, path, "--json", "--no-cache"];
        if phase == "format" {
            args.push("--stdout");
        }
        let output = cli(&args);
        let observed = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
            problems.push(format!("CLI did not produce JSON: {error}"));
            json!({
                "diagnostics": [], "proofs": [],
                "stdout": String::from_utf8_lossy(&output.stdout),
                "stderr": String::from_utf8_lossy(&output.stderr)
            })
        });
        let expected_code = &expected["exit_code"];
        if expected_code == "nonzero" {
            require(
                !output.status.success(),
                "expected nonzero exit",
                &mut problems,
            );
        } else {
            require(
                output.status.code().map(i64::from) == expected_code.as_i64(),
                &format!("exit {:?}, expected {expected_code}", output.status.code()),
                &mut problems,
            );
        }
        if let Some(text) = expected["stdout"].as_str() {
            require(observed["stdout"] == text, "stdout differs", &mut problems);
        }
        check_diagnostics(expected, &observed, &mut problems);
        check_proof(&expected["proof"], &observed, &mut problems);
        if phase == "format" {
            check_format(expected, &observed, &mut problems);
        }
        if id == "score-input" || id == "score-input-try" {
            let text_output = cli(&["check", path, "--no-cache"]);
            let text = String::from_utf8_lossy(&text_output.stderr);
            for diagnostic in observed["diagnostics"].as_array().unwrap() {
                let range = diagnostic["range"].as_array().unwrap();
                let marker = format!(
                    "{}:{}:{}",
                    diagnostic["file"].as_str().unwrap(),
                    range[0],
                    range[1]
                );
                require(
                    text.contains(&marker),
                    "text and JSON positions differ",
                    &mut problems,
                );
                require(
                    text.contains(diagnostic["code"].as_str().unwrap()),
                    "text code differs",
                    &mut problems,
                );
                if let Some(edit) = diagnostic["edit"].as_str() {
                    require(text.contains(edit), "text edit differs", &mut problems);
                }
            }
        }
        if !problems.is_empty() {
            failures.push(format!(
                "{id}: {}.\nObserved: {observed}",
                problems.join("; ")
            ));
        }
        observations.push(json!({
            "id": id, "command": args, "source": fs::read_to_string(root().join(path)).unwrap(),
            "exit_code": output.status.code(), "stdout": String::from_utf8_lossy(&output.stdout),
            "stderr": String::from_utf8_lossy(&output.stderr), "result": observed,
            "assertions": problems, "status": if problems.is_empty() { "passed" } else { "failed" }
        }));
    }
    if let Some(directory) = std::env::var_os("GROUNDWORK_EVIDENCE_DIR") {
        let directory = std::path::PathBuf::from(directory);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("acceptance.json"),
            serde_json::to_vec_pretty(&json!({
                "manifest": manifest, "cases": observations
            }))
            .unwrap(),
        )
        .unwrap();
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases failed:\n{}",
        failures.len(),
        observations.len(),
        failures.join("\n\n")
    );
}

fn require(condition: bool, message: &str, problems: &mut Vec<String>) {
    if !condition {
        problems.push(message.into());
    }
}

fn check_format(expected: &Value, observed: &Value, problems: &mut Vec<String>) {
    let source = observed["stdout"].as_str().unwrap_or("");
    require(
        expected["formatted_source"] == source,
        "formatted source differs",
        problems,
    );
    let fixture = Fixture::new();
    let path = fixture.write("format.pr", source);
    let path = path.to_str().unwrap();
    let check = cli(&["fmt", path, "--check", "--json"]);
    require(check.status.success(), "format is not idempotent", problems);
    let output = cli(&["run", path, "--json", "--no-cache"]);
    require(
        output.status.success(),
        "formatted source does not run",
        problems,
    );
    require(
        support::json(&output)["stdout"] == expected["run_stdout"],
        "formatted program output differs",
        problems,
    );
}

fn check_diagnostics(expected: &Value, observed: &Value, problems: &mut Vec<String>) {
    let diagnostics = observed["diagnostics"].as_array().unwrap();
    let expected_diagnostics = expected["diagnostics"].as_array().unwrap();
    if expected_diagnostics.is_empty() {
        require(diagnostics.is_empty(), "unexpected diagnostics", problems);
    }
    for expected in expected_diagnostics {
        let category = expected["category"].as_str().unwrap();
        if matches!(
            category,
            "unhandled_task_error" | "replay_infrastructure_failure"
        ) {
            require(
                observed["execution"]["exit_code"]
                    .as_i64()
                    .is_some_and(|code| code != 0),
                "program did not fail at runtime",
                problems,
            );
            let stderr = observed["stderr"].as_str().unwrap_or("");
            require(
                stderr.contains(expected["message"].as_str().unwrap()),
                "runtime error message differs",
                problems,
            );
            if let Some(error_type) = expected["error_type"].as_str() {
                require(
                    stderr.contains(error_type),
                    "runtime error type differs",
                    problems,
                );
            }
            continue;
        }
        let matching = diagnostics.iter().find(|actual| {
            if let Some(code) = expected["code"].as_str() {
                actual["code"] == code
            } else {
                diagnostic_category_matches(category, actual)
            }
        });
        let Some(actual) = matching else {
            problems.push(format!("missing diagnostic category {category}"));
            continue;
        };
        for key in ["code", "file", "range", "edit", "review", "severity"] {
            if let Some(value) = expected.get(key) {
                require(
                    actual.get(key) == Some(value),
                    &format!("diagnostic {key} differs"),
                    problems,
                );
            }
        }
        if expected["edit_kind"] == "match" {
            require(
                actual["edit"]
                    .as_str()
                    .is_some_and(|edit| edit.starts_with("match ")),
                "refinement edit must use match",
                problems,
            );
        }
        for key in [
            "name",
            "effect",
            "error_type",
            "missing_variant",
            "event",
            "stage",
        ] {
            if let Some(value) = expected[key].as_str() {
                let text = format!("{} {}", actual["message"], actual["notes"]);
                require(
                    text.contains(value),
                    &format!("diagnostic omits {key} {value}"),
                    problems,
                );
            }
        }
    }
}

fn diagnostic_category_matches(category: &str, diagnostic: &Value) -> bool {
    let code = diagnostic["code"].as_str().unwrap_or("");
    let expected_code = match category {
        "negative_nat" => "P101",
        "immutable_binding_assignment" => "P200",
        "name_out_of_scope" => "P100",
        "private_module_member" => "P111",
        "module_is_not_effect" => "P300",
        "immutable_prototype_field" => "P202",
        "use_after_take" => "P201",
        "overlapping_mutable_borrow" | "overlapping_task_write" => "P204",
        "undeclared_exported_effect" => "P301",
        "undeclared_exported_error" => "P302",
        "spawn_without_scope" => "P205",
        "non_exhaustive_result_match" => "P103",
        "invalid_known_state_event" => "P401",
        "unused_import" => {
            let text = diagnostic["message"].as_str().unwrap_or("").to_lowercase();
            return diagnostic["severity"] == "warning"
                && text.contains("unused")
                && text.contains("import");
        }
        _ => return false,
    };
    code == expected_code
}

fn check_proof(expected: &Value, observed: &Value, problems: &mut Vec<String>) {
    let proofs = observed["proofs"].as_array().unwrap();
    if expected["status"] == "not_applicable" {
        require(proofs.is_empty(), "unexpected model proof", problems);
        return;
    }
    let name = expected["model"].as_str().unwrap();
    let proof = proofs.iter().find(|proof| {
        proof["name"]
            .as_str()
            .is_some_and(|actual| actual.ends_with(name))
    });
    let Some(proof) = proof else {
        problems.push(format!("missing proof {name}"));
        return;
    };
    for key in ["status", "required", "states", "reachable"] {
        if let Some(value) = expected.get(key) {
            require(
                proof.get(key) == Some(value),
                &format!("proof {key} differs"),
                problems,
            );
        }
    }
    if let Some(stages) = expected["counterexample_stages"].as_array() {
        let trace = proof["trace"].as_array().unwrap();
        require(
            trace.len() >= stages.len(),
            "counterexample path too short",
            problems,
        );
        for (index, stage) in stages.iter().enumerate() {
            require(
                trace
                    .get(index)
                    .and_then(Value::as_str)
                    .is_some_and(|step| step.contains(stage.as_str().unwrap())),
                "counterexample stage differs",
                problems,
            );
        }
        let end = trace.last().and_then(Value::as_str).unwrap_or("");
        let score = end
            .split(['(', ')', ',', '=', ' '])
            .filter_map(|part| part.parse::<i64>().ok())
            .next();
        let expected_score = &expected["violating_score"];
        let valid = if let Some(expected_score) = expected_score.as_i64() {
            score == Some(expected_score)
        } else {
            score.is_some_and(|score| {
                score >= expected_score["minimum"].as_i64().unwrap()
                    && score <= expected_score["maximum"].as_i64().unwrap()
            })
        };
        require(valid, "counterexample score differs", problems);
    }
    if expected["reason_category"] == "unrefined_transition_parameter" {
        require(
            proof["reason"].as_str().is_some_and(|reason| {
                let reason = reason.to_lowercase();
                reason.contains("domain")
                    && (reason.contains("finite") || reason.contains("unbounded"))
            }),
            "incomplete proof does not identify the unbounded parameter domain",
            problems,
        );
    }
}

#[test]
fn all_execution_modes_print_55() {
    let fixture = Fixture::new();
    let mut failures = vec![];
    let run = cli(&["run", "examples/fibonacci.pr", "--json", "--no-cache"]);
    let orc: Value = serde_json::from_slice(&run.stdout).unwrap_or(Value::Null);
    if !run.status.success() || orc["stdout"] != "55\n" {
        failures.push(format!(
            "LLVM ORC failed: {orc}; stderr: {}",
            String::from_utf8_lossy(&run.stderr)
        ));
    }
    let mut observations = vec![json!({
        "mode": "llvm-orc", "result": orc, "exit_code": run.status.code(),
        "stdout": String::from_utf8_lossy(&run.stdout), "stderr": String::from_utf8_lossy(&run.stderr)
    })];
    for target in ["native", "wasm"] {
        let output_path = fixture.0.join(if target == "native" {
            "fib"
        } else {
            "fib.wasm"
        });
        let compile = cli(&[
            "compile",
            "examples/fibonacci.pr",
            "--target",
            target,
            "--output",
            output_path.to_str().unwrap(),
            "--json",
            "--no-cache",
        ]);
        let compiled: Value = serde_json::from_slice(&compile.stdout).unwrap_or(Value::Null);
        let mut observation = json!({
            "mode": target, "compile": compiled, "exit_code": compile.status.code(),
            "compiler_stdout": String::from_utf8_lossy(&compile.stdout),
            "compiler_stderr": String::from_utf8_lossy(&compile.stderr)
        });
        if !compile.status.success() {
            failures.push(format!("{target} compilation failed: {observation}"));
            observations.push(observation);
            continue;
        }
        let mut command = if target == "wasm" {
            let host = std::env::var_os("PEAR_WASM_HOST").unwrap_or_else(|| "wasmtime".into());
            let mut command = Command::new(host);
            command.arg(&output_path);
            command
        } else {
            Command::new(&output_path)
        };
        match command.current_dir(root()).output() {
            Ok(output) => {
                observation["stdout"] = json!(String::from_utf8_lossy(&output.stdout));
                observation["stderr"] = json!(String::from_utf8_lossy(&output.stderr));
                observation["run_exit_code"] = json!(output.status.code());
                if !output.status.success() || output.stdout != b"55\n" {
                    failures.push(format!("{target} execution failed: {observation}"));
                }
            }
            Err(error) => {
                observation["host_error"] = json!(error.to_string());
                failures.push(format!("{target} host unavailable: {error}"));
            }
        }
        observations.push(observation);
    }
    if let Some(directory) = std::env::var_os("GROUNDWORK_EVIDENCE_DIR") {
        fs::write(
            std::path::PathBuf::from(directory).join("backends.json"),
            serde_json::to_vec_pretty(&observations).unwrap(),
        )
        .unwrap();
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn proof_failures_block_every_backend_before_output_is_created() {
    let fixture = Fixture::new();
    for (source, status, limit) in [
        ("examples/error_model_unguarded.pr", "violation", "100000"),
        ("examples/error_model_threshold.pr", "violation", "100000"),
        ("examples/error_model_unbounded.pr", "incomplete", "100000"),
        ("examples/model_guarded.pr", "incomplete", "2"),
    ] {
        for (command, target) in [
            ("check", ""),
            ("run", ""),
            ("compile", "native"),
            ("compile", "wasm"),
        ] {
            let path = fixture.0.join(format!("{command}-{target}"));
            let mut args = vec![
                command,
                source,
                "--json",
                "--no-cache",
                "--proof-limit",
                limit,
            ];
            if command == "compile" {
                args.extend(["--target", target, "-o", path.to_str().unwrap()]);
            }
            let output = cli(&args);
            let result = support::json(&output);
            assert_eq!(output.status.code(), Some(1), "{args:?}: {result}");
            assert_eq!(result["proofs"][0]["status"], status, "{args:?}: {result}");
            assert!(result["artifact"].is_null() && result["execution"].is_null());
            assert!(!path.exists());
        }
    }
}

#[test]
fn one_line_body_edit_repeats_the_dependent_proof() {
    let fixture = Fixture::new();
    let source = fs::read_to_string(root().join("examples/model_guarded.pr")).unwrap()
        + "\nfn caller(s: Score) -> Bool { passed(s) }\n";
    let path = fixture.write("model.pr", &source);
    let cache = fixture.0.join("cache");
    let args = [
        "check",
        path.to_str().unwrap(),
        "--cache-dir",
        cache.to_str().unwrap(),
        "--json",
    ];
    let clean = support::json(&cli(&args));
    assert_eq!(clean["proofs"][0]["status"], "proved", "{clean}");
    let repeat = support::json(&cli(&args));
    assert!(
        repeat["reused"]
            .as_array()
            .unwrap()
            .iter()
            .any(|key| key.as_str().unwrap().starts_with("proof:")),
        "{repeat}"
    );
    fs::write(&path, source.replacen("s >= 80", "s >= 79", 1)).unwrap();
    let edit = support::json(&cli(&args));
    assert_eq!(edit["proofs"][0]["status"], "violation", "{edit}");
    assert!(
        edit["repeated"]
            .as_array()
            .unwrap()
            .iter()
            .any(|key| key.as_str().unwrap().starts_with("proof:")),
        "{edit}"
    );
    assert!(
        edit["reused"].as_array().unwrap().iter().any(|key| {
            let key = key.as_str().unwrap();
            key.starts_with("type:") && key.ends_with(".caller")
        }),
        "{edit}"
    );
}

#[test]
fn proof_preserving_body_edit_runs_rekeyed_cached_functions() {
    use pear_core::{
        ast::{ExprKind, StmtKind},
        contracts::{CheckOptions, CheckResult, ProofStatus},
        types::Type,
    };

    let fixture = Fixture::new();
    let source = fs::read_to_string(root().join("examples/model_guarded.pr")).unwrap()
        + "\nfn caller(s: Score) -> Bool { passed(s) }\nlog(caller(80))\n";
    let path = fixture.write("quiz.pr", &source);
    let cache = fixture.0.join("cache");
    let options = CheckOptions {
        cache_dir: Some(cache.clone()),
        ..CheckOptions::default()
    };
    let inspect_caller = |result: &CheckResult| {
        let caller = result
            .program
            .entry
            .program
            .statements
            .iter()
            .find_map(|statement| match &statement.kind {
                StmtKind::Function(function) if function.name == "caller" => Some(function),
                _ => None,
            })
            .unwrap();
        let StmtKind::Expression(call) = &caller.body.as_ref().unwrap().statements[0].kind else {
            panic!("caller must contain the passed call");
        };
        let ExprKind::Call {
            callee, arguments, ..
        } = &call.kind
        else {
            panic!("caller must call passed");
        };
        assert_eq!(
            result.program.symbols.get(&callee.id).map(String::as_str),
            Some("__main__.passed")
        );
        assert_eq!(result.program.types.get(&call.id), Some(&Type::Bool));
        assert_eq!(
            result.program.types.get(&arguments[0].value.id),
            Some(&Type::named("__main__.Score"))
        );
        assert_eq!(
            result.program.types.get(&callee.id),
            Some(&Type::Function(Box::new(
                result.program.functions["__main__.passed"].clone()
            )))
        );
        (call.id, callee.id, arguments[0].value.id)
    };
    let execute_modes = |phase: &str, expected: &str| {
        let run = cli(&[
            "run",
            path.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "--json",
        ]);
        let ran = support::json(&run);
        assert!(run.status.success(), "{ran}");
        assert_eq!(ran["stdout"], expected);
        assert_eq!(ran["proofs"][0]["status"], "proved");
        assert!(
            ran["reused"]
                .as_array()
                .unwrap()
                .iter()
                .any(|key| key == "type:__main__.caller"),
            "{ran}"
        );

        let executable = fixture.0.join(format!("quiz-{phase}"));
        let compile = cli(&[
            "compile",
            path.to_str().unwrap(),
            "--target",
            "native",
            "--output",
            executable.to_str().unwrap(),
            "--cache-dir",
            cache.to_str().unwrap(),
            "--json",
        ]);
        let compiled = support::json(&compile);
        assert!(compile.status.success(), "{compiled}");
        assert_eq!(compiled["proofs"][0]["status"], "proved");
        assert!(
            compiled["reused"]
                .as_array()
                .unwrap()
                .iter()
                .any(|key| key == "type:__main__.caller"),
            "{compiled}"
        );
        let native = Command::new(executable)
            .current_dir(root())
            .output()
            .unwrap();
        assert!(
            native.status.success(),
            "{}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(native.stdout, expected.as_bytes());
        json!({"run": ran, "compile": compiled,
            "native_stdout": String::from_utf8_lossy(&native.stdout),
            "native_stderr": String::from_utf8_lossy(&native.stderr)})
    };

    let before = pear_cli::check_file(&path, &options).unwrap();
    assert!(before.is_ok(), "{before:?}");
    assert_eq!(before.proofs[0].status, ProofStatus::Proved);
    let before_ids = inspect_caller(&before);
    let before_execution = execute_modes("before", "true\n");

    let edited = source.replacen("s >= 80", "s >= 81", 1);
    fs::write(&path, &edited).unwrap();
    let after = pear_cli::check_file(&path, &options).unwrap();
    assert!(after.is_ok(), "{after:?}");
    assert_eq!(after.proofs[0].status, ProofStatus::Proved);
    assert_eq!(after.proofs[0].reachable["Completed"], 20);
    assert!(
        after.reused.iter().any(|key| key == "type:__main__.caller"),
        "{after:?}"
    );
    assert!(
        after.reused.iter().any(|key| key == "body:__main__.caller"),
        "{after:?}"
    );
    assert!(
        after
            .repeated
            .iter()
            .any(|key| key == "proof:__main__.QuizCompletion"),
        "{after:?}"
    );
    assert!(
        after
            .repeated
            .iter()
            .any(|key| key == "body:__main__.passed"),
        "{after:?}"
    );
    let after_ids = inspect_caller(&after);
    assert_ne!(before_ids.0, after_ids.0);
    assert_ne!(before_ids.1, after_ids.1);
    assert_ne!(before_ids.2, after_ids.2);
    let after_execution = execute_modes("after", "false\n");

    if let Some(directory) = std::env::var_os("GROUNDWORK_EVIDENCE_DIR") {
        fs::write(
            std::path::PathBuf::from(directory).join("incremental-execution.json"),
            serde_json::to_vec_pretty(&json!({
                "before_source": source, "after_source": edited,
                "before_node_ids": before_ids, "after_node_ids": after_ids,
                "after_reused": after.reused, "after_repeated": after.repeated,
                "after_proofs": after.proofs,
                "before_execution": before_execution, "after_execution": after_execution
            }))
            .unwrap(),
        )
        .unwrap();
    }
}
