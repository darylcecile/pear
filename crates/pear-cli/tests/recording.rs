mod support;

use serde_json::{Value, json};
use std::{fs, path::Path};
use support::{Fixture, cli};

fn literal(path: &Path) -> String {
    serde_json::to_string(path.to_str().unwrap()).unwrap()
}

fn run(path: &Path, recording: Option<&Path>) -> std::process::Output {
    let mut args = vec!["run", path.to_str().unwrap(), "--json", "--no-cache"];
    if let Some(recording) = recording {
        args.extend(["--record", recording.to_str().unwrap()]);
    }
    cli(&args)
}

fn replay(fixture: &Fixture, recording: &Path, body: &str) -> std::path::PathBuf {
    fixture.write(
        "replay.pr",
        &format!(
            "import std.files.{{Files, FileError}}\nprovide Files = Replay({}) {{\n{body}\n}}\n",
            literal(recording)
        ),
    )
}

fn retain(name: &str, value: &Value) {
    if let Some(directory) = std::env::var_os("GROUNDWORK_EVIDENCE_DIR") {
        fs::write(
            Path::new(&directory).join(name),
            serde_json::to_vec_pretty(value).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn live_values_and_real_file_errors_survive_changes_and_deletion() {
    let fixture = Fixture::new();
    let input = fixture.write("input.txt", "captured live value");
    let missing = fixture.0.join("missing.txt");
    let requested_recording = fixture.0.join("capture");
    let recording = fixture.0.join("capture.json");
    let body = format!(
        "log(try Files.read({}))\nmatch Files.read({}) {{\n  Ok(value) => log(value)\n  Err(error) => log(error.message)\n}}",
        literal(&input),
        literal(&missing)
    );
    let source = fixture.write(
        "capture.pr",
        &format!("import std.files.{{Files, FileError}}\n{body}\n"),
    );
    let capture = run(&source, Some(&requested_recording));
    let captured = support::json(&capture);
    assert!(capture.status.success(), "{captured}");
    let saved: Value = serde_json::from_slice(&fs::read(&recording).unwrap()).unwrap();
    assert_eq!(saved["version"], 1);
    let calls = saved["calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2);
    for (call, argument) in calls.iter().zip([&input, &missing]) {
        assert_eq!(call["effect"], "std.files.Files");
        assert_eq!(call["operation"], "read");
        assert_eq!(call["arguments"], json!([argument]));
    }
    assert_eq!(calls[0]["result"], json!({"Ok": "captured live value"}));
    assert_eq!(calls[1]["result"]["Err"]["type"], "std.files.FileError");
    let message = calls[1]["result"]["Err"]["fields"]["message"]
        .as_str()
        .unwrap();
    assert!(!message.is_empty());
    assert_eq!(
        captured["stdout"],
        format!("captured live value\n{message}\n")
    );
    assert_eq!(captured["execution"]["recording"], json!(recording));

    fs::write(&input, "changed live value").unwrap();
    fs::write(&missing, "this now exists").unwrap();
    let replay_source = replay(&fixture, &requested_recording, &body);
    let changed = run(&replay_source, None);
    assert!(changed.status.success(), "{}", support::json(&changed));
    assert_eq!(support::json(&changed)["stdout"], captured["stdout"]);
    fs::remove_file(&input).unwrap();
    let deleted = run(&replay_source, None);
    assert!(deleted.status.success(), "{}", support::json(&deleted));
    assert_eq!(support::json(&deleted)["stdout"], captured["stdout"]);
    retain(
        "recording-read.json",
        &json!({
            "source": fs::read_to_string(&source).unwrap(),
            "replay_source": fs::read_to_string(&replay_source).unwrap(),
            "capture_command": ["pear", "run", source.to_str().unwrap(), "--json", "--no-cache", "--record", requested_recording.to_str().unwrap()],
            "recording": saved,
            "capture": captured, "after_change": support::json(&changed), "after_delete": support::json(&deleted)
        }),
    );
}

#[test]
fn every_files_operation_replays_without_repeating_side_effects() {
    let fixture = Fixture::new();
    let directory = fixture.0.join("data");
    let file = directory.join("entry.txt");
    let recording = fixture.0.join("all-files.json");
    let body = format!(
        "try Files.mkdir({directory})\ntry Files.write({file}, \"real text\")\n\
         log(try Files.exists({file}))\nlog(try Files.read({file}))\n\
         let entries = try Files.list({directory})\nlog(len(entries))\n\
         try Files.remove({file})\nlog(try Files.exists({file}))",
        directory = literal(&directory),
        file = literal(&file)
    );
    let source = fixture.write(
        "files.pr",
        &format!("import std.files.{{Files, FileError}}\n{body}\n"),
    );
    let capture = run(&source, Some(&recording));
    let captured = support::json(&capture);
    assert!(capture.status.success(), "{captured}");
    assert_eq!(captured["stdout"], "true\nreal text\n1\nfalse\n");
    let saved: Value = serde_json::from_slice(&fs::read(&recording).unwrap()).unwrap();
    let calls = saved["calls"].as_array().unwrap();
    assert_eq!(
        calls
            .iter()
            .map(|call| call["operation"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "mkdir", "write", "exists", "read", "list", "remove", "exists"
        ]
    );
    for call in calls {
        assert_eq!(call["effect"], "std.files.Files");
    }
    assert_eq!(calls[0]["result"], json!({"Ok": null}));
    assert_eq!(calls[1]["arguments"], json!([file, "real text"]));
    assert_eq!(calls[1]["result"], json!({"Ok": null}));
    assert_eq!(calls[2]["result"], json!({"Ok": true}));
    assert_eq!(calls[3]["result"], json!({"Ok": "real text"}));
    assert_eq!(calls[4]["result"]["Ok"].as_array().unwrap().len(), 1);
    assert_eq!(calls[5]["result"], json!({"Ok": null}));
    assert_eq!(calls[6]["result"], json!({"Ok": false}));
    assert!(!file.exists());
    fs::remove_dir(&directory).unwrap();
    let replay_source = replay(&fixture, &recording, &body);
    let replayed = run(&replay_source, None);
    assert!(replayed.status.success(), "{}", support::json(&replayed));
    assert_eq!(support::json(&replayed)["stdout"], captured["stdout"]);
    assert!(!directory.exists());
    retain(
        "recording-files.json",
        &json!({"source": fs::read_to_string(&source).unwrap(),
            "replay_source": fs::read_to_string(&replay_source).unwrap(),
        "recording": saved, "capture": captured, "replay": support::json(&replayed)}),
    );
}

#[test]
fn concurrent_effect_calls_have_complete_records() {
    let fixture = Fixture::new();
    let a = fixture.write("a.txt", "first");
    let b = fixture.write("b.txt", "second");
    let recording = fixture.0.join("tasks.json");
    let body = format!(
        "scope {{\nlet a = spawn read({})\nlet b = spawn read({})\nlog(try await a)\nlog(try await b)\n}}",
        literal(&a),
        literal(&b)
    );
    let functions =
        "fn read(path: String) -> String uses Files fails FileError { try Files.read(path) }\n";
    let source = fixture.write(
        "tasks.pr",
        &format!("import std.files.{{Files, FileError}}\n{functions}{body}\n"),
    );
    let captured = run(&source, Some(&recording));
    assert!(captured.status.success(), "{}", support::json(&captured));
    assert_eq!(support::json(&captured)["stdout"], "first\nsecond\n");
    let saved: Value = serde_json::from_slice(&fs::read(&recording).unwrap()).unwrap();
    let calls = saved["calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2);
    for (file, value) in [(&a, "first"), (&b, "second")] {
        assert_eq!(
            calls
                .iter()
                .filter(|call| call["arguments"] == json!([file])
                    && call["effect"] == "std.files.Files"
                    && call["operation"] == "read"
                    && call["result"] == json!({"Ok": value}))
                .count(),
            1
        );
    }
    fs::remove_file(a).unwrap();
    fs::remove_file(b).unwrap();
    let replay_source = fixture.write("replay.pr", &format!(
        "import std.files.{{Files, FileError}}\n{functions}provide Files = Replay({}) {{\n{body}\n}}\n",
        literal(&recording)
    ));
    let replayed = run(&replay_source, None);
    assert!(replayed.status.success(), "{}", support::json(&replayed));
    assert_eq!(support::json(&replayed)["stdout"], "first\nsecond\n");
    retain(
        "recording-tasks.json",
        &json!({"source": fs::read_to_string(&source).unwrap(),
            "replay_source": fs::read_to_string(&replay_source).unwrap(), "recording": saved,
        "capture": support::json(&captured), "replay": support::json(&replayed)}),
    );
}

#[test]
fn recording_open_and_save_failures_return_nonzero() {
    let fixture = Fixture::new();
    let source = fixture.write("main.pr", "log(\"must not run\")\n");
    let unavailable = fixture.0.join("missing-parent/capture.json");
    let result = run(&source, Some(&unavailable));
    let result = support::json(&result);
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(result["stdout"], "", "{result}");
    assert!(
        format!("{} {}", result["stderr"], result["diagnostics"])
            .to_lowercase()
            .contains("record"),
        "{result}"
    );
    assert!(
        result["stderr"]
            .as_str()
            .is_some_and(|text| !text.is_empty())
            || !result["diagnostics"].as_array().unwrap().is_empty()
    );

    #[cfg(target_os = "linux")]
    {
        std::os::unix::fs::symlink("/dev/full", fixture.0.join("full.json")).unwrap();
        let result = run(&source, Some(&fixture.0.join("full.json")));
        assert!(!result.status.success(), "{}", support::json(&result));
        let result = support::json(&result);
        assert!(
            format!("{} {}", result["stderr"], result["diagnostics"])
                .to_lowercase()
                .contains("record"),
            "{result}"
        );
        assert!(
            result["stderr"]
                .as_str()
                .is_some_and(|text| !text.is_empty())
                || !result["diagnostics"].as_array().unwrap().is_empty()
        );
    }
    let rejected_recording = fixture.0.join("rejected.json");
    let result = cli(&[
        "run",
        "examples/error_model_unguarded.pr",
        "--json",
        "--no-cache",
        "--record",
        rejected_recording.to_str().unwrap(),
    ]);
    assert_eq!(result.status.code(), Some(1), "{}", support::json(&result));
    assert!(!rejected_recording.exists());
    let protected = fixture.write("protected.json", "log(\"keep source\")\n");
    let result = run(&protected, Some(&protected));
    assert!(!result.status.success(), "{}", support::json(&result));
    assert_eq!(
        fs::read_to_string(protected).unwrap(),
        "log(\"keep source\")\n"
    );
}

#[test]
fn effects_in_global_destructors_are_saved_before_finalization() {
    let fixture = Fixture::new();
    let input = fixture.write("destructor.txt", "destructor value");
    let recording = fixture.0.join("destructor.json");
    let source = fixture.write(
        "destructor.pr",
        &format!(
            "import std.files.{{Files, FileError}}\n\
         class Reader {{\n\
           construct(path: String) {{}}\n\
           destruct() {{\n\
             match Files.read(path) {{\n\
               Ok(value) => log(value)\n\
               Err(error) => log(error.message)\n\
             }}\n\
           }}\n\
         }}\n\
         let reader = Reader({})\n\
         log(\"body\")\n",
            literal(&input)
        ),
    );
    let output = run(&source, Some(&recording));
    let result = support::json(&output);
    assert!(output.status.success(), "{result}");
    assert_eq!(result["stdout"], "body\ndestructor value\n");
    let saved: Value = serde_json::from_slice(&fs::read(recording).unwrap()).unwrap();
    assert_eq!(
        saved["calls"],
        json!([{
            "effect": "std.files.Files", "operation": "read",
            "arguments": [input], "result": {"Ok": "destructor value"}
        }])
    );
    retain(
        "recording-destructor.json",
        &json!({"source": fs::read_to_string(source).unwrap(),
        "recording": saved, "run": result}),
    );
}

#[test]
fn replay_configuration_faults_are_fatal_without_live_fallback() {
    let fixture = Fixture::new();
    let live = fixture.write("live.txt", "unchanged live data");
    let empty = fixture.write("empty.json", r#"{"version":1,"calls":[]}"#);
    let mut observations = vec![];
    for (name, body) in [
        (
            "match-miss",
            format!(
                "match Files.write({}, \"must not write\") {{\nOk(value) => log(\"ok arm\")\nErr(error) => log(\"error arm\")\n}}",
                literal(&live)
            ),
        ),
        (
            "try-miss",
            format!(
                "try Files.write({}, \"must not write\")\nlog(\"after try\")",
                literal(&live)
            ),
        ),
    ] {
        let source = fixture.write(&format!("{name}.pr"), &format!(
            "import std.files.{{Files, FileError}}\nprovide Files = Replay({}) {{\n{body}\n}}\n",
            literal(&empty)
        ));
        let output = run(&source, None);
        let result = support::json(&output);
        assert_eq!(output.status.code(), Some(4), "{result}");
        assert_eq!(result["stdout"], "");
        assert!(
            result["stderr"]
                .as_str()
                .unwrap()
                .contains("Replay has no matching unused call"),
            "{result}"
        );
        assert_eq!(fs::read_to_string(&live).unwrap(), "unchanged live data");
        observations.push(
            json!({"case": name, "source": fs::read_to_string(source).unwrap(),
            "recording": {"version": 1, "calls": []}, "result": result,
            "live_contents_after": fs::read_to_string(&live).unwrap()}),
        );
    }

    let missing_provider = fixture.write(
        "missing-provider.pr",
        "import std.files.{FileError}\neffect Source { fn read() -> String fails FileError }\n\
         match Source.read() { Ok(value) => log(\"ok arm\"); Err(error) => log(\"error arm\") }\n",
    );
    let output = run(&missing_provider, None);
    let result = support::json(&output);
    assert_eq!(output.status.code(), Some(1), "{result}");
    assert_eq!(result["stdout"], "");
    assert_eq!(result["execution"], Value::Null);
    assert_eq!(result["diagnostics"][0]["code"], "P301");
    assert!(
        result["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("requires a provider for effect"),
        "{result}"
    );
    observations.push(json!({"case": "missing-provider", "result": result,
        "source": fs::read_to_string(missing_provider).unwrap()}));

    let legacy = json!({"version": 1, "calls": [{
        "effect": "std.files.Files", "operation": "read", "arguments": [live],
        "result": {"Err": {"type": "FileError", "fields": {"message": "short label is invalid"}}}
    }]});
    let legacy_path = fixture.write("short-error.json", &legacy.to_string());
    let body = format!(
        "match Files.read({}) {{ Ok(value) => log(value); Err(error) => log(\"error arm\") }}",
        literal(&live)
    );
    let source = replay(&fixture, &legacy_path, &body);
    let output = run(&source, None);
    let result = support::json(&output);
    assert_eq!(output.status.code(), Some(4), "{result}");
    assert_eq!(result["stdout"], "");
    assert!(
        result["stderr"]
            .as_str()
            .unwrap()
            .contains("effect result does not match its declared type"),
        "{result}"
    );
    observations.push(
        json!({"case": "short-error", "recording": legacy, "result": result,
        "source": fs::read_to_string(source).unwrap()}),
    );

    retain("replay-boundaries.json", &json!({"cases": observations}));
}

#[test]
fn spawned_replay_faults_preserve_the_task_error_boundary() {
    let files = r#"
import std.files.{Files,FileError}
fn work() uses Files fails FileError { try Files.write(LIVE, "must not write") }
fn attempt() uses Files fails FileError {
  scope { let task=spawn work(); return try await task }
}
provide Files=Replay(RECORDING) {
  match attempt() { Ok(value)=>log("ok arm"); Err(error)=>log(error.message) }
}
"#;
    let custom = r#"
class ReadError { construct(code:Int) {} destruct() {} }
effect Source { fn read()->String fails ReadError }
fn read()->String uses Source fails ReadError { try Source.read() }
fn attempt()->String uses Source fails ReadError {
  scope { let task=spawn read(); return try await task }
}
provide Source=Replay(RECORDING) {
  match attempt() { Ok(value)=>log("ok arm"); Err(error)=>log(error.code) }
}
"#;
    let implicit = r#"
class ReadError { construct(code:Int) {} }
effect Source { fn read()->String fails ReadError }
fn read()->String uses Source fails ReadError { try Source.read() }
provide Source=Replay(RECORDING) { scope { let task=spawn read() } }
log("after join")
"#;
    let missing = "Replay has no matching unused call\n";
    let mut observations = vec![];
    let mut failures = vec![];
    for (name, text, calls, stdout, stderr) in [
        ("files-miss", files, json!([]), "", missing),
        ("custom-miss", custom, json!([]), "", missing),
        ("implicit-join-miss", implicit, json!([]), "", missing),
        (
            "custom-domain-error",
            custom,
            json!([{"effect":"__main__.Source","operation":"read","arguments":[],
                "result":{"Err":{"type":"__main__.ReadError","fields":{"code":42}}}}]),
            "42\n",
            "",
        ),
    ] {
        let fixture = Fixture::new();
        let live = fixture.write("live.txt", "unchanged live data");
        let recording = json!({"version": 1, "calls": calls});
        let recording_path = fixture.write("recording.json", &recording.to_string());
        let text = text
            .replace("RECORDING", &literal(&recording_path))
            .replace("LIVE", &literal(&live));
        let source = fixture.write("task.pr", &text);
        let output = run(&source, None);
        let result = support::json(&output);
        let failed = !stderr.is_empty();
        if output.status.code() != Some(if failed { 4 } else { 0 })
            || result["stdout"] != stdout
            || result["stderr"] != stderr
        {
            failures.push(format!("{name} ORC: {result}"));
        }
        let executable = fixture.0.join("task");
        let compilation = cli(&[
            "compile",
            source.to_str().unwrap(),
            "--target",
            "native",
            "--output",
            executable.to_str().unwrap(),
            "--json",
            "--no-cache",
        ]);
        let compiled = support::json(&compilation);
        let native = if compilation.status.success() {
            let output = std::process::Command::new(&executable).output().unwrap();
            if output.status.success() == failed
                || output.stdout != stdout.as_bytes()
                || output.stderr != stderr.as_bytes()
            {
                failures.push(format!(
                    "{name} native: {:?}; stdout={:?}; stderr={:?}",
                    output.status.code(),
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
            json!({"exit_code": output.status.code(),
                "stdout": String::from_utf8_lossy(&output.stdout),
                "stderr": String::from_utf8_lossy(&output.stderr)})
        } else {
            failures.push(format!("{name} native compile: {compiled}"));
            Value::Null
        };
        let live_after = fs::read_to_string(&live).unwrap();
        if live_after != "unchanged live data" {
            failures.push(format!("{name}: Replay changed the live file"));
        }
        observations.push(json!({"case": name, "source": text, "recording": recording,
            "expected": {"stdout": stdout, "stderr": stderr, "failed": failed},
            "orc": result, "compile": compiled, "native": native, "live_contents_after": live_after}));
    }
    retain(
        "task-replay-boundaries.json",
        &json!({"cases": observations, "failures": failures}),
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn recorded_json_numbers_keep_their_kind() {
    let fixture = Fixture::new();
    let recording = fixture.0.join("json.json");
    let program = |provider: &str| {
        format!(
            r#"
import std.json.{{Value, JsonError, parse}}
effect Config {{ fn load() -> Value fails JsonError }}
class Live {{ fn load() -> Value fails JsonError {{ try parse("[2.0, 2, 1e-310, 18446744073709551615]") }} }}
provide Config = {provider} {{
  let value = try Config.load()
  for item in try value.as_list() {{ log(item.kind()) }}
  log(value)
}}
"#
        )
    };
    let live = fixture.write("live.pr", &program("Live()"));
    let recorded = run(&live, Some(&recording));
    assert!(recorded.status.success(), "{}", support::json(&recorded));
    let again = fixture.write(
        "again.pr",
        &program(&format!("Replay({})", literal(&recording))),
    );
    let replayed = run(&again, None);
    assert!(replayed.status.success(), "{}", support::json(&replayed));
    let stdout = support::json(&replayed)["stdout"].clone();
    assert_eq!(stdout, support::json(&recorded)["stdout"]);
    assert!(
        stdout
            .as_str()
            .unwrap()
            .starts_with("float\nint\nfloat\nint\n"),
        "{stdout}"
    );
}
