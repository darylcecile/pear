use pear_core::{
    SourceFile,
    contracts::{BuildOptions, CheckResult, ModuleUnit, Target},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/backend-replay-boundary")
            .join(format!(
                "{}-{}",
                std::process::id(),
                std::thread::current().name().unwrap()
            ));
        fs::create_dir_all(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }
    fn execute(&self, source: &str, calls: Vec<Value>, expected: Option<&str>) -> CheckResult {
        let recording = self.0.join("recording.json");
        fs::write(&recording, json!({"version":1,"calls":calls}).to_string()).unwrap();
        let text = source.replace(
            "RECORDING",
            &serde_json::to_string(&recording.to_string_lossy()).unwrap(),
        );
        let source = SourceFile::new("typed-replay.pr", text);
        let program = pear_parser::parse(&source).unwrap();
        let program = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
        assert!(program.is_ok(), "{:#?}", program.diagnostics);
        let result = CheckResult {
            program,
            proofs: vec![],
            diagnostics: vec![],
            reused: vec![],
            repeated: vec![],
        };
        let options = BuildOptions {
            target: Target::Jit,
            cache_dir: self.0.join("cache"),
            output: Some(self.0.join("program")),
            ..Default::default()
        };
        let jit = pear_backend::run(&result, &[], &options).unwrap();
        let artifact = pear_backend::compile(
            &result,
            &BuildOptions {
                target: Target::Native,
                ..options
            },
        )
        .unwrap();
        let native = Command::new(artifact.path).output().unwrap();
        assert_eq!(native.status.success(), jit.exit_code == 0);
        assert_eq!(String::from_utf8(native.stdout).unwrap(), jit.stdout);
        match expected {
            Some(stdout) => {
                assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
                assert_eq!(jit.stdout, stdout);
            }
            None => {
                assert_ne!(jit.exit_code, 0);
                assert!(
                    jit.stdout.is_empty(),
                    "unvalidated value escaped: {}",
                    jit.stdout
                );
                assert!(!jit.stderr.is_empty());
            }
        }
        result
    }
    fn wasm(&self, result: &CheckResult, expected: Option<&str>) {
        let options = BuildOptions {
            target: Target::Wasm,
            cache_dir: self.0.join("cache"),
            output: Some(self.0.join("program.wasm")),
            ..Default::default()
        };
        let artifact = pear_backend::compile(result, &options).unwrap();
        let output = Command::new(std::env::var_os("PEAR_WASM_HOST").unwrap())
            .arg("--dir")
            .arg(&self.0)
            .arg(artifact.path)
            .output()
            .unwrap();
        match expected {
            Some(expected) => {
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
            }
            None => {
                assert!(!output.status.success());
                assert!(output.stdout.is_empty());
            }
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn call(effect: &str, operation: &str, result: Value) -> Value {
    json!({"effect":effect,"operation":operation,"arguments":[],"result":result})
}

#[test]
fn files_replay_rejects_wrong_success_and_canonical_error_before_match() {
    let fixture = Fixture::new();
    let source = r#"
import std.files.{Files,FileError}
provide Files=Replay(RECORDING) {
  match Files.read("missing") { Ok(text)=>log(text); Err(error)=>log("wrong-arm") }
}
"#;
    for result in [
        json!({"Ok":42}),
        json!({"Err":{"type":"std.net.NetError","message":"wrong error"}}),
        json!({"Err":{"type":"std.files.FileError","message":42}}),
    ] {
        fixture.execute(source, vec![json!({"effect":"std.files.Files","operation":"read","arguments":["missing"],"result":result})], None);
    }
}

#[test]
fn custom_effect_replay_decodes_declared_scalar_container_and_generic_types() {
    let fixture = Fixture::new();
    let source = r#"
import std.data.{get}
class Box[T] { construct(value:T) {} }
class Envelope[T] {construct(items:List[T],pair:(T,T),answer:Result[T,Never]) {}}
effect Values {
  fn integer()->Int
  fn natural()->Nat
  fn decimal()->Float
  fn text()->String
  fn boolean()->Bool
  fn unit()->Unit
  fn bytes()->Bytes
  fn pair()->(Nat,String)
  fn list()->List[String]
  fn set()->Set[Nat]
  fn map()->Map[Int,String]
  fn boxed()->Box[String]
  fn envelope()->Envelope[String]
}
provide Values=Replay(RECORDING) {
  log(Values.integer())
  log(Values.natural())
  log(Values.decimal())
  log(Values.text())
  log(Values.boolean())
  log(Values.unit())
  log(len(Values.bytes()))
  let pair=Values.pair()
  log(pair[0])
  log(pair[1])
  log(Values.list()[0])
  log(len(Values.set()))
  log(try get(Values.map(),3))
  log(Values.boxed().value)
  let envelope=Values.envelope()
  log(envelope.items[0])
  log(envelope.pair[1])
  log(try envelope.answer)
}
"#;
    let entries = [
        ("integer", json!(-2)),
        ("natural", json!(18446744073709551615u64)),
        ("decimal", json!(4)),
        ("text", json!("text")),
        ("boolean", json!(true)),
        ("unit", Value::Null),
        ("bytes", json!({"$bytes":[0,102]})),
        ("pair", json!([7, "pair"])),
        ("list", json!(["list"])),
        ("set", json!([1, 2])),
        ("map", json!({"$map":[[3,"three"]]})),
        (
            "boxed",
            json!({"type":"__main__.Box","fields":{"value":"boxed"}}),
        ),
        (
            "envelope",
            json!({"type":"__main__.Envelope","fields":{
                "items":["nested"],"pair":["first","second"],"answer":{"Ok":"answer"}
            }}),
        ),
    ]
    .into_iter()
    .map(|(op, value)| call("__main__.Values", op, json!({"Ok":value})))
    .collect();
    fixture.execute(
        source,
        entries,
        Some("-2\n18446744073709551615\n4\ntext\ntrue\n()\n2\n7\npair\nlist\n2\nthree\nboxed\nnested\nsecond\nanswer\n"),
    );
}

#[test]
fn custom_errors_refinements_and_destructors_keep_declared_identity() {
    let fixture = Fixture::new();
    let source = r#"
type Score=Int{0<=self<=100}
class Missing { construct(message:String) {} }
class Refused {
  construct(message:String) {}
  destruct() {log("error-dropped")}
}
effect Source {
  fn score()->Score
  fn fail()->String fails Missing,Refused
}
provide Source=Replay(RECORDING) {
  log(Source.score())
  match Source.fail() {Ok(value)=>log("wrong");Err(reason)=>log("refused")}
}
"#;
    fixture.execute(
        source,
        vec![
            call("__main__.Source", "score", json!({"Ok":86})),
            call(
                "__main__.Source",
                "fail",
                json!({"Err":{"type":"__main__.Refused","message":"refused"}}),
            ),
        ],
        Some("86\nrefused\nerror-dropped\n"),
    );
    let invalid = r#"
type Score=Int{0<=self<=100}
effect Source { fn score()->Score }
provide Source=Replay(RECORDING) {log(Source.score())}
"#;
    fixture.execute(
        invalid,
        vec![call("__main__.Source", "score", json!({"Ok":101}))],
        None,
    );
}

#[test]
fn custom_replay_rejects_nested_type_and_nominal_field_mismatches() {
    let fixture = Fixture::new();
    for payload in [
        json!({"type":"other.Box","fields":{"value":"text"}}),
        json!({"type":"__main__.Box","fields":{"value":42}}),
        json!({"type":"__main__.Box","fields":{}}),
    ] {
        fixture.execute(
            r#"
class Box {construct(value:String) {}}
effect Source {fn read()->Box}
provide Source=Replay(RECORDING) {log(Source.read().value)}
"#,
            vec![call("__main__.Source", "read", json!({"Ok":payload}))],
            None,
        );
    }
    fixture.execute(
        r#"
effect Source {fn read()->List[String]}
provide Source=Replay(RECORDING) {log(Source.read())}
"#,
        vec![call("__main__.Source", "read", json!({"Ok":[42]}))],
        None,
    );
}

#[test]
fn replay_rejects_opaque_task_fields_instead_of_fabricating_handles() {
    let fixture = Fixture::new();
    fixture.execute(
        r#"
    class Work[T] {construct(task:Task[T]) {}}
    effect Source {fn read()->Work[Int]}
    scope {
      provide Source=Replay(RECORDING) {
        let work=Source.read()
        log("escaped")
      }
    }
    "#,
        vec![call(
            "__main__.Source",
            "read",
            json!({"Ok":{"type":"__main__.Work","fields":{"task":{}}}}),
        )],
        None,
    );
}

#[test]
fn known_typestate_effects_validate_stage_and_payload_in_all_targets() {
    let fixture = Fixture::new();
    let source = r#"
    state Machine {
      start Ready
      Ready on Fill(value:Int) -> Full(value)
      Full(value) on Check(expected:Int) if value==expected -> Ready
    }
    effect Storage {fn read()->Machine.Full}
    class Live {
      fn read()->Machine.Full {
        let machine=Machine()
        Fill(take machine,9)
      }
    }
    provide Storage=PROVIDER {
      let full=Storage.read()
      match Check(take full,9) {Ok(done)=>log("valid");Err(refused)=>log("wrong")}
    }
    "#;
    let live = fixture.execute(
        &source.replace("PROVIDER", "Live()"),
        vec![],
        Some("valid\n"),
    );
    fixture.wasm(&live, Some("valid\n"));
    let source = source.replace("PROVIDER", "Replay(RECORDING)");
    for (stage, payload, expected) in [
        ("Full", json!([9]), Some("valid\n")),
        ("Ready", json!([9]), None),
        ("Full", json!(["nine"]), None),
    ] {
        let calls = vec![call(
            "__main__.Storage",
            "read",
            json!({"Ok":{
                "type":"__main__.Machine","fields":{"__stage":stage,"__payload":payload}
            }}),
        )];
        let result = fixture.execute(&source, calls, expected);
        fixture.wasm(&result, expected);
    }
}

#[test]
fn effect_function_values_keep_provider_dispatch_and_typed_replay_boundaries() {
    let fixture = Fixture::new();
    let files = r#"
import std.files.{Files,FileError}
let read=Files.read
provide Files=Replay(RECORDING) {log(try read("missing"))}
"#;
    fixture.execute(files,vec![json!({
        "effect":"std.files.Files","operation":"read","arguments":["missing"],"result":{"Ok":"saved"}
    })],Some("saved\n"));
    let custom = r#"
effect Source {fn read()->String}
let reader=Source.read
provide Source=Replay(RECORDING) {log(reader())}
"#;
    fixture.execute(
        custom,
        vec![call("__main__.Source", "read", json!({"Ok":"typed"}))],
        Some("typed\n"),
    );
    fixture.execute(
        custom,
        vec![call("__main__.Source", "read", json!({"Ok":42}))],
        None,
    );
}
