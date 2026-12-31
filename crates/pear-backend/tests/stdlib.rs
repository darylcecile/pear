use pear_core::{
    SourceFile,
    ast::{ExprKind, FunctionDecl, Literal, StmtKind},
    contracts::{BuildOptions, CheckResult, ModuleUnit, Target},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[path = "support/datetime.rs"]
mod datetime;
#[path = "support/web.rs"]
mod web;

const BATCH_SOURCE: &str = r#"
fn work(input: Bytes, index: Nat) -> Nat { len(input) + index }
fn identity(input: Bytes, index: Nat) -> Nat { index }
fn batch_label(input: Bytes, index: Nat) -> Bytes {
  match data.text(input) {
    Ok(value) => (value + "!").bytes()
    Err(error) => "invalid".bytes()
  }
}
var pool = try tasks.pool(2)
let input = ["a".bytes(), "ab".bytes(), "abc".bytes()]
log(try tasks.batch(mut pool, input, work))
log(try tasks.batch(mut pool, input, work))
log(try tasks.batch(mut pool, input, identity))
let output = try tasks.batch_bytes(mut pool, input, batch_label)
log(try data.text(output[0]))
log(try data.text(output[1]))
log(try data.text(output[2]))
"#;
const BATCH_OUTPUT: &str = "[1, 3, 5]\n[1, 3, 5]\n[0, 1, 2]\na!\nab!\nabc!\n";

#[test]
fn batch_pool_reports_wasm_capability_error() {
    let program = checked(
        r#"
import std.concurrency as tasks
match tasks.pool(2) {
  Ok(pool) => log("unexpected pool")
  Err(error) => log(error.message)
}
"#,
    );
    assert_eq!(
        compiled(&program, &Directory::new(), Target::Wasm),
        "capability unavailable: WebAssembly concurrency\n"
    );
}

#[test]
fn batch_bytes_rejects_returning_the_input_borrow() {
    let source = SourceFile::new(
        "batch-borrow.pr",
        "fn borrowed(input: Bytes, index: Nat) -> Bytes { input }",
    );
    let program = pear_parser::parse(&source).unwrap();
    let checked = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(
        checked
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "P203")
    );
}

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/stdlib-tests")
            .join(format!(
                "{}-{}",
                std::process::id(),
                std::thread::current().name().unwrap()
            ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn options(&self, target: Target) -> BuildOptions {
        BuildOptions {
            target,
            cache_dir: self.0.join("cache"),
            output: Some(self.0.join(if target == Target::Wasm {
                "program.wasm"
            } else {
                "program"
            })),
            ..Default::default()
        }
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn checked(text: &str) -> CheckResult {
    let source = SourceFile::new("stdlib-test.pr", text);
    let program = pear_parser::parse(&source).unwrap();
    let program = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(program.is_ok(), "{:#?}", program.diagnostics);
    CheckResult {
        program,
        proofs: vec![],
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    }
}

#[test]
fn wasi_reports_unavailable_ui_capabilities_but_keeps_console_output() {
    let program = checked(
        r#"
import std.terminal as term
import std.desktop as desktop
try term.write("UI: ")
match term.read_key() {
  Ok(key) => log(key)
  Err(error) => log(error.message)
}
match desktop.open("Test") {
  Ok(window) => log("unexpected display")
  Err(error) => log(error.message)
}
"#,
    );
    let output = compiled(&program, &Directory::new(), Target::Wasm);
    assert!(
        output.starts_with("UI: capability unavailable:"),
        "{output}"
    );
    assert!(
        output
            .lines()
            .nth(1)
            .is_some_and(|line| line.starts_with("capability unavailable:")),
        "{output}"
    );
}

fn compiled(result: &CheckResult, directory: &Directory, target: Target) -> String {
    let artifact = pear_backend::compile(result, &directory.options(target)).unwrap();
    let output = if target == Target::Wasm {
        Command::new(std::env::var_os("PEAR_WASM_HOST").unwrap_or_else(|| "wasmtime".into()))
            .arg(artifact.path)
            .output()
            .unwrap()
    } else {
        Command::new(artifact.path).output().unwrap()
    };
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn evidence(name: &str, value: serde_json::Value) {
    if let Some(path) = std::env::var_os("PEAR_BACKEND_EVIDENCE")
        .or_else(|| std::env::var_os("GROUNDWORK_EVIDENCE_DIR"))
    {
        fs::create_dir_all(&path).unwrap();
        fs::write(
            Path::new(&path).join(name),
            serde_json::to_vec_pretty(&value).unwrap(),
        )
        .unwrap();
    }
}

const PACKED_SOURCE: &str = r#"
var source = data.packed_ints()
for i in data.range(0, 520) { data.push_int(mut source, i) }
var middle = try source.slice(255, 258)
try data.set_int(mut source, 255, -4)
try data.set_int(mut middle, 1, -9)
data.push_int(mut middle, 41)
log(try source.get(255))
log(try source.get(256))
log(try source.get(513))
log(try middle.get(0))
log(try middle.get(1))
log(try middle.get(258))
log(middle.size())
var offsets = data.packed_nats()
let max: Nat = 18446744073709551615
data.push_nat(mut offsets, max)
let snapshot = try offsets.slice(0, offsets.size())
try data.set_nat(mut offsets, 0, 2)
log(try snapshot.get(0))
log(try offsets.get(0))
match offsets.slice(1, max) { Ok(items) => log(items.size()); Err(error) => log(error.message) }
match source.get(520) { Ok(n) => log(n); Err(error) => log(error.message) }
let bytes = "ab🍐cd".bytes()
let window = try data.slice_bytes(bytes, 1, 6)
let fruit = try data.slice_bytes(window, 1, 4)
log(try data.text(fruit))
log(len(try data.slice_bytes(bytes, 8, 0)))
match data.text(try data.slice_bytes(bytes, 2, 2)) { Ok(text) => log(text); Err(error) => log(error.message) }
"#;
const PACKED_OUTPUT: &str = "-4\n256\n513\n255\n-9\n41\n259\n18446744073709551615\n2\npacked slice out of bounds\npacked index out of bounds\n🍐\n0\nbytes are not valid UTF-8\n";

#[test]
fn packed_snapshots_are_independent_across_pages_on_wasm() {
    let result = checked(&format!("import std.data as data\n{PACKED_SOURCE}"));
    let directory = Directory::new();
    assert_eq!(compiled(&result, &directory, Target::Wasm), PACKED_OUTPUT);
}

const BEGINNER_OUTPUT: &str =
    "green pear\n  Green PEAR  \n100\ntrue\npear pear pear pear \nfalse\nplum\n12\n";

const PROTOTYPE_CASES: &str = r#"
let negative: Int = -3
let signed_zero: Int = 0
log(signed_zero.is_zero())
log(negative.is_negative())
log(negative.is_positive())
log(negative.is_even())
log(negative.is_odd())
log(negative.min(2))
log(negative.max(2))
log(try negative.clamp(-2, 2))
log(Int.to_string(negative))
log(try signed_zero.to_nat())
match negative.to_nat() { Ok(value) => log(value); Err(error) => log("negative conversion") }
match negative.clamp(2, 1) { Ok(value) => log(value); Err(error) => log("reversed Int bounds") }

let natural_zero: Nat = 0
let natural_odd: Nat = 3
log(natural_zero.is_zero())
log(natural_odd.is_positive())
log(natural_odd.is_odd())
log(natural_odd.min(2))
log(natural_odd.max(4))
log(try natural_odd.clamp(1, 2))
log(natural_odd.to_string())
let as_int = Nat.to_int
log(try as_int(natural_odd))
match natural_odd.clamp(2, 1) { Ok(value) => log(value); Err(error) => log("reversed Nat bounds") }

let smallest: Int = -9223372036854775808
let signed_limit: Int = 9223372036854775807
let natural_signed_limit: Nat = 9223372036854775807
let largest: Nat = 18446744073709551615
log(smallest.to_string())
log(largest.to_string())
log(smallest.is_even())
log(largest.is_odd())
log(try smallest.clamp(-9223372036854775808, 9223372036854775807))
log(try largest.clamp(0, 18446744073709551615))
log(try signed_limit.to_nat())
log(try natural_signed_limit.to_int())
match largest.to_int() { Ok(value) => log(value); Err(error) => log("Nat conversion overflow") }

let invert = Bool.negated
log(invert(false))
log(true.to_int())
log(false.to_int())
log(false.to_nat())
log(true.to_nat())
log(false.to_string())
log(true.to_string())

log("é🫐".length())
log("".is_empty())
log("pear".contains("ea"))
log("pear".contains(""))
log("pear".starts_with("pe"))
log("pear".ends_with("ar"))
log(" \tpear\r\n".trim())
log(" pear ".trim() == " pear ")
log("ÉCOLE 🫐".to_ascii_lowercase())
log("école 🫐".to_ascii_uppercase())
let pieces = try "pear,,plum,".split(",")
log(len(pieces))
log(pieces[1].is_empty())
log(pieces[3].is_empty())
log(len(try "".split(",")))
match "pear".split("") { Ok(value) => log(value); Err(error) => log("empty separator") }
log((try "pear".repeated(0)).is_empty())
log((try "".repeated(largest)).is_empty())
log(try "é".repeated(2))
match "é".repeated(largest) { Ok(value) => log(value); Err(error) => log("repeat overflow") }

log(try "-9223372036854775808".to_int())
log(try "+9223372036854775807".to_int())
log(try "18446744073709551615".to_nat())
log(try "true".to_bool())
log(try "false".to_bool())
match "9223372036854775808".to_int() { Ok(value) => log(value); Err(error) => log("Int parse overflow") }
match "18446744073709551616".to_nat() { Ok(value) => log(value); Err(error) => log("Nat parse overflow") }
match "+1".to_nat() { Ok(value) => log(value); Err(error) => log("Nat sign") }
match " 1".to_int() { Ok(value) => log(value); Err(error) => log("numeric whitespace") }
match "True".to_bool() { Ok(value) => log(value); Err(error) => log("Bool spelling") }
log("green pear".replace("green", "ripe"))
log(len("é".bytes()))
log(string_replace_first("green pear", "green", "ripe"))
"#;

const PROTOTYPE_OUTPUT: &str = concat!(
    "true\ntrue\nfalse\nfalse\ntrue\n-3\n2\n-2\n-3\n0\nnegative conversion\nreversed Int bounds\n",
    "true\ntrue\ntrue\n2\n4\n2\n3\n3\nreversed Nat bounds\n",
    "-9223372036854775808\n18446744073709551615\ntrue\ntrue\n-9223372036854775808\n18446744073709551615\n9223372036854775807\n9223372036854775807\nNat conversion overflow\n",
    "true\n1\n0\n0\n1\nfalse\ntrue\n",
    "2\ntrue\ntrue\ntrue\ntrue\ntrue\npear\ntrue\nÉcole 🫐\néCOLE 🫐\n",
    "4\ntrue\ntrue\n1\nempty separator\ntrue\ntrue\néé\nrepeat overflow\n",
    "-9223372036854775808\n9223372036854775807\n18446744073709551615\ntrue\nfalse\n",
    "Int parse overflow\nNat parse overflow\nNat sign\nnumeric whitespace\nBool spelling\nripe pear\n2\nripe pear\n"
);

fn prototype_source() -> String {
    format!(
        "{}\n{PROTOTYPE_CASES}",
        include_str!("../../../examples/beginner_values.pr")
    )
}

const REGEX_SOURCE: &str = r#"
import std.regex as regex
let rule: regex.Regex = try regex.compile("item-[0-9]+$")
let search = regex.is_match
log(search(rule, "order item-42"))
log(regex.is_match(rule, "item-42x"))
log(regex.is_match(try regex.compile("^(🍐|é).\\w+$"), "🍐中_test"))
match regex.compile("(a)\\1") {
  Ok(unexpected) => log("unexpected")
  Err(error) => log(error.message.is_empty())
}
log(regex.RegexError("bad pattern").message)
let product_code = try regex.compile("(?i)\\bitem-(\\p{L}{2,4})([0-9]+)?\\b")
let parts = try regex.captures(product_code, "🍐 ITEM-東京42!")
log(parts[0].text)
log(parts[1].begin)
log(parts[1].end)
log(parts[2].text)
let missing = try regex.captures(product_code, "item-Ab")
log(missing[2].matched)
log(regex.Capture(true, "", 0, 0).matched)
log(len(try regex.captures(product_code, "other")))
"#;
const REGEX_OUTPUT: &str =
    "true\nfalse\ntrue\nfalse\nbad pattern\nITEM-東京42\n7\n9\n42\nfalse\ntrue\n0\n";

#[test]
fn regex_compiles_once_and_searches_through_pear_on_all_targets() {
    let directory = Directory::new();
    let result = checked(REGEX_SOURCE);
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, REGEX_OUTPUT);
    for name in [
        "std.regex.compile",
        "std.regex.is_match",
        "std.regex.captures",
    ] {
        assert!(jit.compiled_functions.iter().any(|entry| entry == name));
    }
    for target in [Target::Native, Target::Wasm] {
        assert_eq!(compiled(&result, &directory, target), REGEX_OUTPUT);
    }
}

#[test]
fn beginner_prototypes_preserve_values_and_check_conversions_in_all_targets() {
    let source = prototype_source();
    let result = checked(&source);
    let directory = Directory::new();
    let expected = format!("{BEGINNER_OUTPUT}{PROTOTYPE_OUTPUT}");
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, expected);
    let prelude = &result.program.modules["std.prelude"];
    let mut entries = BTreeSet::new();
    for statement in &prelude.program.statements {
        match &statement.kind {
            StmtKind::Function(function) if function.name == "string_replace_first" => {
                entries.insert(format!("std.prelude.{}", function.name));
            }
            StmtKind::TypePrototype {
                methods,
                exported: true,
                ..
            } if ["Int", "Nat", "Bool", "String"]
                .contains(&result.program.symbols[&statement.id].as_str()) =>
            {
                let target = &result.program.symbols[&statement.id];
                entries.extend(
                    methods
                        .iter()
                        .map(|method| format!("{target}.{}", method.name)),
                );
            }
            _ => {}
        }
    }
    let executed: BTreeSet<_> = jit.compiled_functions.iter().cloned().collect();
    let unexecuted: Vec<_> = entries.difference(&executed).collect();
    assert!(
        unexecuted.is_empty(),
        "unexecuted prelude methods: {unexecuted:?}"
    );
    let native = compiled(&result, &directory, Target::Native);
    let wasi = compiled(&result, &directory, Target::Wasm);
    assert_eq!(native, expected);
    assert_eq!(wasi, expected);
    evidence(
        "beginner-prototypes.json",
        serde_json::json!({
            "source": source, "prelude": prelude.source,
            "jit_stdout": jit.stdout, "native_stdout": native, "wasi_stdout": wasi,
            "compiled_functions": jit.compiled_functions,
            "entry_coverage": {
                "total": entries.len(), "executed": entries.intersection(&executed).count(),
                "entries": entries, "unexecuted": unexecuted,
                "limitation": "Function entry accounting is not Pear line or branch coverage."
            }
        }),
    );
}

#[test]
fn all_seven_source_libraries_execute_with_native_resources_and_function_values() {
    let directory = Directory::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        for connection in listener.incoming().take(6) {
            let mut connection = connection.unwrap();
            connection
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut request = [0; 4];
            connection.read_exact(&mut request).unwrap();
            if &request == b"pear" {
                connection.write_all(b"ripe").unwrap();
            } else {
                let mut header = request.to_vec();
                while !header.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    connection.read_exact(&mut byte).unwrap();
                    header.push(byte[0]);
                    assert!(header.len() < 4096);
                }
                let body = if header.starts_with(b"GET /fruit ") {
                    "local get"
                } else {
                    assert!(header.starts_with(b"POST /fruit "));
                    let mut body = [0; 4];
                    connection.read_exact(&mut body).unwrap();
                    assert_eq!(&body, b"pear");
                    "local post"
                };
                connection
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .unwrap();
            }
        }
    });
    let source = format!(
        r#"
import std.files as files
import std.maths as maths
import std.net as net
import std.data as data
import std.temporal as time
import std.concurrency as tasks
import std.crypto as crypto
import std.prelude as text
import std.process as process
let fixture = "{}"
let path = fixture + "/fruit.txt"
try files.write(path, "pear")
let read = files.read
log(try read(path))
log(try files.exists(path))
log(data.contains(try files.list(fixture), "fruit.txt"))
try files.remove(path)
log(try files.exists(path))
let folder = fixture + "/folder"
try files.mkdir(folder)
log(try files.exists(folder))
try files.remove(folder)
class Provider {{
  fn read(path: String) -> String fails files.FileError {{ "provided" }}
  fn write(path: String, content: String) fails files.FileError {{}}
  fn exists(path: String) -> Bool fails files.FileError {{ true }}
  fn list(path: String) -> List[String] fails files.FileError {{ ["virtual"] }}
  fn remove(path: String) fails files.FileError {{}}
  fn mkdir(path: String) fails files.FileError {{}}
}}
provide files.Files = Provider() {{ log(try read("virtual")) }}
let square_root = maths.sqrt
log(try square_root(9.0))
log(maths.abs(-7))
log(maths.min(4, 2))
log(maths.max(4, 2))
log(try maths.sin(0.0))
log(try maths.cos(0.0))
log(try maths.floor(1.75))
log(try maths.ceil(1.25))
log(try maths.round(1.5))
log(try maths.pow(2.0, 3.0))
match maths.sqrt(-1.0) {{ Ok(value) => log(value); Err(error) => log("math error") }}
log(data.sort([3, 1, 2]))
log(data.range(1, 3))
var grown = data.list[Int]()
data.append(mut grown, 4)
data.append(mut grown, 5)
data.append(mut grown, 6)
data.remove(mut grown, 1)
log(grown)
log(len(data.set[Int]()))
var mapping = data.map[String, Int]()
data.put(mut mapping, "pear", 4)
log(try data.get(mapping, "pear"))
log(data.keys(mapping))
log(data.values(mapping))
log(data.contains(mapping, "pear"))
match data.get(mapping, "missing") {{ Ok(value) => log(value); Err(error) => log("data error") }}
var iterator = data.iterator([4, 5])
log(try data.next(mut iterator))
log(try data.next(mut iterator))
match data.next(mut iterator) {{ Ok(value) => log(value); Err(error) => log("end") }}
log("green pear green".replace("green", "ripe"))
log(text.string_replace_first(self: "green pear", search: "green", replacement: "ripe"))
let replace = std.prelude.string_replace_first
log(replace(self: "green pear", search: "green", replacement: "ripe"))
log(String.replace("green pear", "green", "ripe"))
log(try data.text("pear".bytes()))
log(try data.text(data.bytes("pear")))
log(try time.format(try time.parse("2000-01-01T00:00:00.000Z")))
log(try time.now() > 0)
log(try time.monotonic() >= 0)
try time.sleep(0)
match time.parse("invalid") {{ Ok(value) => log(value); Err(error) => log("time error") }}
var socket = try net.tcp_connect("127.0.0.1", {port})
log(try net.tcp_send(mut socket, "pear".bytes()))
log(try data.text(try net.tcp_receive(mut socket, 4)))
try net.close(mut socket)
log(try net.get("http://127.0.0.1:{port}/fruit"))
log(try net.request("POST", "http://127.0.0.1:{port}/fruit", "pear"))
var listener = try net.tcp_listen("127.0.0.1", 0)
let bound = try net.tcp_local_port(listener)
var client = try net.tcp_connect("127.0.0.1", bound)
var peer = try net.tcp_accept(mut listener)
log(try net.tcp_local_port(peer) == bound)
try net.close(mut listener)
match net.tcp_accept(mut listener) {{ Ok(value) => log("unexpected accept"); Err(error) => log(error.message) }}
try net.tcp_send(mut peer, "x".bytes())
try net.close(mut peer)
log(try data.text(try net.tcp_receive(mut client, 1)))
log(len(try net.tcp_receive(mut client, 1)))
try net.close(mut client)
scope {{
  let launch = tasks.thread
  let finish = tasks.join
  let task = try launch(fn() -> Int {{ 42 }})
  log(try finish(task))
  let lock = try tasks.lock()
  try tasks.acquire(lock)
  try tasks.release(lock)
  match tasks.release(lock) {{ Ok(value) => log(value); Err(error) => log("lock error") }}
}}
log(try crypto.sha256("abc".bytes()))
log(try crypto.hmac_sha256("key".bytes(), "The quick brown fox jumps over the lazy dog".bytes()))
log(len(try crypto.random_bytes(8)))
log(crypto.constant_time_equal("pear".bytes(), "pear".bytes()))
log(crypto.constant_time_equal("pear".bytes(), "plum".bytes()))
log(files.FileError("FileError").message)
log(maths.MathError("MathError").message)
log(net.NetError("NetError").message)
log(data.DataError("DataError").message)
log(data.EndOfIteration("EndOfIteration").message)
log(data.RefinementError("RefinementError").message)
log(time.TimeError("TimeError").message)
log(tasks.ConcurrencyError("ConcurrencyError").message)
log(crypto.CryptoError("CryptoError").message)
scope {{
  let child = spawn process.run("printf", ["%s", "ripe $HOME;*"])
  let pipeline = try process.shell("yes pear | head -n 1; printf warning >&2; exit 7")
  let direct = try await child
  log(direct.stdout)
  log(pipeline.stdout.trim())
  log(pipeline.stderr)
  log(pipeline.exit_code)
}}
match process.run("/no/such/pear-program") {{
  Ok(output) => log("unexpected child")
  Err(error) => log(process.ProcessError(error.message).message.is_empty())
}}
let expected = process.Output(0, "", "")
let actual = try process.run("true", timeout_ms: 5000)
log(actual.exit_code == expected.exit_code)
"#,
        directory.0.display(),
    );
    let source = format!("{source}\n{}", prototype_source());
    let source = format!("{source}\n{}", datetime::source());
    let source = format!("{source}\n{REGEX_SOURCE}\n{PACKED_SOURCE}\n{BATCH_SOURCE}");
    let result = checked(&source);
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    let expected = concat!(
        "pear\ntrue\ntrue\nfalse\ntrue\nprovided\n3\n7\n2\n4\n0\n1\n1\n2\n2\n8\nmath error\n",
        "[1, 2, 3]\n[1, 2]\n[4, 6]\n0\n4\n[pear]\n[4]\ntrue\ndata error\n4\n5\nend\n",
        "ripe pear green\nripe pear\nripe pear\nripe pear\npear\npear\n",
        "2000-01-01T00:00:00.000Z\ntrue\ntrue\ntime error\n4\nripe\nlocal get\nlocal post\n",
        "true\nsocket is closed\nx\n0\n42\nlock error\n",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n",
        "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8\n8\ntrue\nfalse\n",
        "FileError\nMathError\nNetError\nDataError\nEndOfIteration\nRefinementError\nTimeError\nConcurrencyError\nCryptoError\n",
        "ripe $HOME;*\npear\nwarning\n7\nfalse\ntrue\n"
    );
    let expected = format!("{expected}{BEGINNER_OUTPUT}{PROTOTYPE_OUTPUT}");
    let expected = format!("{expected}{}", datetime::OUTPUT);
    let expected = format!("{expected}{REGEX_OUTPUT}{PACKED_OUTPUT}{BATCH_OUTPUT}");
    assert_eq!(jit.stdout, expected);
    let mut exported_bodies = BTreeSet::new();
    let mut bodyless_exports = BTreeSet::new();
    for (module, unit) in &result.program.modules {
        for statement in &unit.program.statements {
            match &statement.kind {
                StmtKind::Function(function) if function.exported => {
                    exported_bodies.insert(format!("{module}.{}", function.name));
                }
                StmtKind::Class(class) if class.exported => {
                    exported_bodies.insert(format!("{module}.{}", class.name));
                }
                StmtKind::TypePrototype {
                    methods,
                    exported: true,
                    ..
                } => {
                    let target = &result.program.symbols[&statement.id];
                    exported_bodies.extend(
                        methods
                            .iter()
                            .map(|method| format!("{target}.{}", method.name)),
                    );
                }
                StmtKind::Type(ty) if ty.exported => {
                    bodyless_exports.insert(format!("{module}.{}", ty.name));
                }
                StmtKind::Effect(effect) if effect.exported => {
                    bodyless_exports.insert(format!("{module}.{}", effect.name));
                }
                _ => {}
            }
        }
    }
    let materialized: BTreeSet<_> = jit.compiled_functions.iter().cloned().collect();
    let exercised: Vec<_> = exported_bodies.intersection(&materialized).collect();
    let unexecuted: Vec<_> = exported_bodies.difference(&materialized).collect();
    assert!(
        unexecuted.is_empty(),
        "unexecuted public source bodies: {unexecuted:?}"
    );
    let native = compiled(&result, &directory, Target::Native);
    assert_eq!(native, expected);
    server.join().unwrap();
    evidence(
        "stdlib-native.json",
        serde_json::json!({
            "source": source, "jit_stdout": jit.stdout, "native_stdout": native,
            "compiled_functions": jit.compiled_functions,
            "entry_coverage": {
                "kind": "public function, prototype method, and constructor entries",
                "total": exported_bodies.len(), "executed": exercised.len(),
                "exported_bodies": exported_bodies, "exercised": exercised, "unexecuted": unexecuted,
                "bodyless_declarations": bodyless_exports,
                "limitation": "Function entry accounting is not Pear line or branch coverage."
            },
            "modules": result.program.modules
        }),
    );
}

#[test]
fn wasi_executes_source_wrappers_and_reports_capability_errors() {
    let result = checked(
        r#"
import std.files as files
import std.maths as maths
import std.net as net
import std.data as data
import std.temporal as time
import std.concurrency as tasks
import std.crypto as crypto
import std.process as process
log(try maths.sqrt(9.0))
log(data.sort([3, 1, 2]))
log("green pear".replace("green", "ripe"))
log(try time.format(0))
match files.read("unused") { Ok(value) => log(value); Err(error) => log("files capability") }
match net.get("http://127.0.0.1:1") { Ok(value) => log(value); Err(error) => log("net capability") }
match net.tcp_listen("127.0.0.1", 0) { Ok(value) => log("unexpected listener"); Err(error) => log(error.message) }
scope {
  match tasks.thread(fn() -> Int { 42 }) {
    Ok(task) => log(try tasks.join(task))
    Err(error) => log("thread capability")
  }
}
match crypto.sha256("abc".bytes()) { Ok(value) => log(value); Err(error) => log("crypto capability") }
match process.shell("echo unexpected") { Ok(output) => log(output.stdout); Err(error) => log(error.message) }
"#,
    );
    let output = compiled(&result, &Directory::new(), Target::Wasm);
    assert_eq!(
        output,
        "3\n[1, 2, 3]\nripe pear\n1970-01-01T00:00:00.000Z\nfiles capability\nnet capability\ncapability unavailable: WebAssembly network\nthread capability\ncrypto capability\ncapability unavailable: process execution\n"
    );
    evidence("stdlib-wasi.json", serde_json::json!({"stdout": output}));
}

fn set_return(function: &mut FunctionDecl, literal: Literal) {
    let statement = function
        .body
        .as_mut()
        .unwrap()
        .statements
        .last_mut()
        .unwrap();
    let expression = match &mut statement.kind {
        StmtKind::Expression(expression) | StmtKind::Return(Some(expression)) => expression,
        _ => panic!("wrapper must end with its return expression"),
    };
    expression.kind = ExprKind::Literal(literal);
}

#[test]
fn checked_standard_body_edits_change_cached_execution_and_caller_fingerprints() {
    let original = checked(
        r#"
import std.maths as maths
fn number() -> Float fails maths.MathError { try maths.sqrt(9.0) }
fn fruit() -> String { "green pear".replace("green", "ripe") }
log(try number())
log(fruit())
"#,
    );
    let mut changed = original.clone();
    // Change checked bodies, not installed files, to test the backend's source contract.
    for unit in changed.program.modules.values_mut() {
        for statement in &mut unit.program.statements {
            match &mut statement.kind {
                StmtKind::Function(function) if function.name == "sqrt" => {
                    set_return(function, Literal::Float(17.0));
                }

                StmtKind::TypePrototype { methods, .. } => {
                    for function in methods
                        .iter_mut()
                        .filter(|function| function.name == "replace")
                    {
                        set_return(function, Literal::String("source wrapper".into()));
                    }
                }
                _ => {}
            }
        }
    }
    let before = pear_verifier::IncrementalCache::fingerprints(&original.program);
    let after = pear_verifier::IncrementalCache::fingerprints(&changed.program);
    for name in [
        "std.maths.sqrt",
        "String.replace",
        "__main__.number",
        "__main__.fruit",
    ] {
        assert_eq!(
            before[&format!("type:{name}")],
            after[&format!("type:{name}")]
        );
        for target in ["jit", "native", "wasm"] {
            let key = format!("code:{name}:{target}");
            assert_ne!(before[&key], after[&key], "{key}");
        }
    }
    let directory = Directory::new();
    let mut observations = vec![];
    for (result, expected) in [
        (&original, "3\nripe pear\n"),
        (&changed, "17\nsource wrapper\n"),
    ] {
        let jit = pear_backend::run(result, &[], &directory.options(Target::Jit)).unwrap();
        assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
        assert_eq!(jit.stdout, expected);
        let native = compiled(result, &directory, Target::Native);
        let wasi = compiled(result, &directory, Target::Wasm);
        assert_eq!(native, expected);
        assert_eq!(wasi, expected);
        observations.push(serde_json::json!({
            "jit": jit.stdout, "native": native, "wasi": wasi,
            "compiled_functions": jit.compiled_functions
        }));
    }
    evidence(
        "stdlib-body-cache.json",
        serde_json::json!({
            "before": before, "after": after, "executions": observations
        }),
    );
}

#[test]
fn primitive_callable_identity_stays_distinct_from_its_public_wrapper() {
    let mut result = checked(
        r#"
import std.maths as maths
let operation = maths.sqrt
log(try operation(9.0))
scope {
  let task = spawn operation(9.0)
  log(try await task)
}
log(try maths.sqrt(9.0))
"#,
    );
    let StmtKind::Binding { value, .. } = &result.program.entry.program.statements[1].kind else {
        unreachable!()
    };
    // Exercise the trusted backend input for a library-local primitive alias.
    result
        .program
        .symbols
        .insert(value.id, "pear.runtime.maths.sqrt".into());
    for statement in &mut result
        .program
        .modules
        .get_mut("std.maths")
        .unwrap()
        .program
        .statements
    {
        if let StmtKind::Function(function) = &mut statement.kind
            && function.name == "sqrt"
        {
            set_return(function, Literal::Float(17.0));
        }
    }
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "3\n3\n17\n");
    for name in ["pear.runtime.maths.sqrt", "std.maths.sqrt"] {
        assert!(
            jit.compiled_functions
                .iter()
                .any(|function| function == name)
        );
    }
    assert_eq!(compiled(&result, &directory, Target::Native), jit.stdout);
}

#[test]
fn text_secret_and_json_values_agree_on_every_target() {
    let result = checked(
        r#"
import std.builder as builder
import std.data as data
import std.env as env
import std.json as json
import std.secret as secret

class Login { construct(user: String, password: secret.Secret) {} }

let fruit = try String.from_codepoint(0x1F350)
log(fruit)
log(try fruit.codepoint_at(0))
log(try String.from_codepoints([72, 105, 127824]))
log("Hi🍐".codepoints())
log(try data.text(try Bytes.from_list([240, 159, 141, 144])))
match String.from_codepoint(0xD800) { Ok(text) => log(text); Err(error) => log(error.message) }
match String.from_codepoints([0x110000]) { Ok(text) => log(text); Err(error) => log(error.message) }
match fruit.codepoint_at(1) { Ok(code) => log(code); Err(error) => log(error.message) }
match Bytes.from_list([256]) { Ok(bytes) => log(bytes); Err(error) => log(error.message) }

let password = secret.create("hunter2")
log(password)
log(Login("ada", password))
log(password.use())
var line = "key: " + password
line += password
log(line)
match env.get("PEAR_TEST_MISSING") { Ok(value) => log(value); Err(error) => log(error.message) }

var text = builder.create()
builder.append(mut text, "gre")
builder.append_bytes(mut text, "en".bytes())
log(try builder.to_text(text))
var numbers = [1]
data.append(mut numbers, 2)
log(numbers)

let value = try json.parse("{\"items\": [1, 2.0, null], \"name\": \"\\u00e9\"}")
log(try json.stringify(value))
log(try (try (try value.field("items")).item(0)).as_int())
match json.parse("[1,]") { Ok(item) => log(item.kind()); Err(error) => log(error.message) }
"#,
    );
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(
        jit.stdout,
        concat!(
            "🍐\n127824\nHi🍐\n[72, 105, 127824]\n🍐\n",
            "expected a Unicode scalar value\nexpected Unicode scalar values\n",
            "codepoint index is out of bounds\nexpected bytes from 0 through 255\n",
            "[redacted]\n__main__.Login{user: ada, password: [redacted]}\nhunter2\nkey: [redacted][redacted]\n",
            "PEAR_TEST_MISSING is not set\ngreen\n[1, 2]\n",
            "{\"items\":[1,2.0,null],\"name\":\"é\"}\n1\ninvalid JSON near byte 4\n",
        )
    );
    assert_eq!(compiled(&result, &directory, Target::Native), jit.stdout);
    assert_eq!(compiled(&result, &directory, Target::Wasm), jit.stdout);
}

#[test]
fn builder_drain_and_buffered_stdout_work_on_every_target() {
    let result = checked(
        r#"
import std.builder as builder
import std.stream as stream

var page = builder.create()
builder.append(mut page, "pea")
let first = builder.drain_bytes(mut page)
builder.append(mut page, "r")
let second = builder.drain_bytes(mut page)

var output = try stream.stdout_writer(2)
try stream.write_all(mut output, first)
try stream.write_all(mut output, second)
try stream.finish(mut output)

builder.append(mut page, "!")
log(try builder.to_text(page))
"#,
    );
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(jit.stdout, "pear!\n");
    assert_eq!(compiled(&result, &directory, Target::Native), jit.stdout);
    assert_eq!(compiled(&result, &directory, Target::Wasm), jit.stdout);
}

#[test]
fn data_wrappers_preserve_nested_results_and_independent_owners() {
    let result = checked(
        r#"
import std.data as data
import std.builder as builder
import std.json as json

var answers = data.map[String, Result[Nat, String]]()
let stored: Result[Nat, String] = Err("stored")
data.put(mut answers, "key", stored)
log(data.get(answers, "key"))
match data.get(answers, "absent") { Ok(_) => log("unexpected"); Err(e) => log(e.message) }

var lists = data.map[String, List[Nat]]()
data.put(mut lists, "key", [1, 2])
var copy = try data.get(lists, "key")
data.append(mut copy, 3)
log(copy)
log(try data.get(lists, "key"))

var doc = try json.document("[\"p\\u0065ar\",-42,1.50]")
let root = json.root(doc)
let name = try json.item_at(doc, root, 0)
let number = try json.next_at(doc, name)
let fraction = try json.next_at(doc, number)
let decoded = try json.string_at(doc, name)
let raw = try json.emit_at(doc, name)
log(try json.int_at(doc, number))
match json.int_at(doc, fraction) { Ok(_) => log("unexpected"); Err(e) => log(e.message) }
match json.string_at(doc, number) { Ok(_) => log("unexpected"); Err(e) => log(e.message) }
try json.replace_at(mut doc, name, "null")
match json.int_at(doc, number) { Ok(_) => log("unexpected"); Err(e) => log(e.message) }
var out = builder.create()
builder.append(mut out, decoded)
builder.append_bytes(mut out, raw.bytes())
let snapshot = try builder.to_text(out)
builder.append(mut out, "!")
log(snapshot)
log(try data.text(builder.drain_bytes(mut out)))
"#,
    );
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(
        jit.stdout,
        concat!(
            "Ok(Err(stored))\nkey not found\n[1, 2, 3]\n[1, 2]\n-42\n",
            "JSON number is not an Int\nJSON cursor is not a string\ninvalid or stale JSON cursor\n",
            "pear\"p\\u0065ar\"\npear\"p\\u0065ar\"!\n"
        )
    );
    assert_eq!(compiled(&result, &directory, Target::Native), jit.stdout);
    assert_eq!(compiled(&result, &directory, Target::Wasm), jit.stdout);
}

#[test]
fn json_documents_keep_owned_cursors_and_number_text() {
    let result = checked(
        r#"
import std.json as json
import std.builder as builder
effect Position {
  fn locate(doc: json.Document) -> json.Cursor
}
class Start {
  fn locate(doc: json.Document) -> json.Cursor { json.root(doc) }
}
var doc = try json.document("{\"a\":[123456789012345678901234567890]}")
let root = json.root(doc)
provide Position = Start() {
  log(try json.kind_at(doc, Position.locate(doc)))
}
let list = try json.field_at(doc, root, "a")
let item = try json.item_at(doc, list, 0)
log(try json.number_text_at(doc, item))
let lookup = json.field_at
match lookup(doc, root, "missing") { Ok(_) => log("unexpected"); Err(error) => log(error.message) }
match json.item_at(doc, list, 1) { Ok(_) => log("unexpected"); Err(error) => log(error.message) }
match json.field_at(doc, list, "a") { Ok(_) => log("unexpected"); Err(error) => log(error.message) }
try json.replace_at(mut doc, item, "2.50")
match json.item_at(doc, list, 0) { Ok(_) => log("unexpected"); Err(error) => log(error.message) }
match json.emit_at(doc, item) { Ok(text) => log(text); Err(error) => log("stale") }
log(try json.emit_at(doc, json.root(doc)))
var parser = json.parser()
log(try json.feed(mut parser, "[1".bytes(), false))
log(json.parser_status(parser))
log(try json.feed(mut parser, ",2]tail".bytes(), false))
let decoded = try json.finish(mut parser)
match json.field_at(decoded, json.root(doc), "a") { Ok(_) => log("unexpected"); Err(error) => log(error.message) }
log(try json.emit_at(decoded, json.root(decoded)))
log(try json.number_text_at(decoded, try json.next_at(decoded, try json.item_at(decoded, json.root(decoded), 0))))
let duplicate = "{\"x\":-0,\"\\u0078\":2.50}"
let first = try json.document_with(duplicate, 2, "first")
log(try json.number_text_at(first, try json.field_at(first, json.root(first), "x")))
log(try json.select_field(duplicate, "x", 2, "last"))
let source = "{\"a\":{\"b\":-0},\"\\u0061\":{\"b\":1.00e+9,\"s\":\"p\\u0065 ar\"}}"
let parts = try json.select_paths(source, [["a","s"],["a","b"]], 3, "last")
log(parts[0])
log(parts[1])
log(try json.minify(" [ -0, \" a b \", 1.00e+9 ] "))
let selected = try json.document(parts[0])
var output = builder.create()
try json.write_at(mut output, selected, json.root(selected))
try json.write_string_at(mut output, selected, json.root(selected))
log(try builder.to_text(output))
var limited = try json.parser_with(1)
match json.feed(mut limited, "[0]".bytes(), true) { Ok(n) => log(n); Err(error) => log("too deep") }
"#,
    );
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}", jit.stderr);
    assert_eq!(
        jit.stdout,
        "map\n123456789012345678901234567890\n\
         JSON member not found\nJSON member not found\nJSON cursor has wrong kind\n\
         invalid or stale JSON cursor\nstale\n{\"a\":[2.50]}\n2\nneed_more\n3\n\
         invalid or stale JSON cursor\n[1,2]\n2\n-0\n2.50\n\
         \"p\\u0065 ar\"\n1.00e+9\n[-0,\" a b \",1.00e+9]\n\"p\\u0065 ar\"pe ar\ntoo deep\n"
    );
    assert_eq!(compiled(&result, &directory, Target::Native), jit.stdout);
    assert_eq!(compiled(&result, &directory, Target::Wasm), jit.stdout);
}

#[test]
fn effects_carry_secret_and_json_values_and_only_json_replays() {
    let directory = Directory::new();
    let recording = directory.0.join("recording.json");
    fs::write(
        &recording,
        r#"{"version":1,"calls":[{"effect":"__main__.Vault","operation":"config","arguments":[],"result":{"Ok":[3,2.5,null,{"n":true}]}}]}"#,
    )
    .unwrap();
    let result = checked(&format!(
        r#"
import std.json.{{Value, from_int}}
import std.secret.{{Secret, create}}
effect Vault {{
  fn key() -> Secret
  fn config() -> List[Value]
}}
class Memory {{
  fn key() -> Secret {{ create("hunter2") }}
  fn config() -> List[Value] {{ [from_int(3)] }}
}}
provide Vault = Memory() {{
  log(Vault.key())
  log(Vault.key().use())
  log(Vault.config())
}}
provide Vault = Replay({:?}) {{ log(Vault.config()) }}
"#,
        recording.display()
    ));
    assert_eq!(
        compiled(&result, &directory, Target::Native),
        "[redacted]\nhunter2\n[3]\n[3, 2.5, (), {n: true}]\n"
    );
}

#[test]
fn streams_copy_files_natively_and_report_missing_wasm_support() {
    let directory = Directory::new();
    let path = directory.0.join("lines.txt");
    let result = checked(&format!(
        r#"
import std.files.{{Files, FileError}}
import std.stream as stream

fn copy(path: String) uses Files fails FileError {{
  var writer = try stream.writer(path)
  try stream.write(mut writer, "one\ntwo".bytes())
  try stream.close(mut writer)
  var reader = try stream.reader(path)
  log((try stream.read_line(mut reader)).trim())
  let rest = try stream.read(mut reader)
  log(rest == "two".bytes())
  let end = try stream.read(mut reader)
  log(end == "".bytes())
}}
match copy({:?}) {{ Ok(done) => log("done"); Err(error) => log(error.message) }}
"#,
        path.to_str().unwrap()
    ));
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.stdout, "one\ntrue\ntrue\ndone\n", "{}", jit.stderr);
    assert_eq!(compiled(&result, &directory, Target::Native), jit.stdout);
    let wasm = compiled(&result, &directory, Target::Wasm);
    assert!(wasm.contains("unavailable"), "{wasm}");
}
