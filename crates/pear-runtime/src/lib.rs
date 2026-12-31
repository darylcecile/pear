//! Typed native runtime contracts. This crate does not evaluate Pear programs.
mod ui;
use pear_core::{
    ast::Ownership,
    types::{FunctionType, ParameterType, Type},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
pub use ui::ui_primitive;

/// Requirements imposed by native operations on inferred generic arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BuiltinBound {
    Copyable,
    Numeric,
    Ordered,
}

/// Public modules are compiled from these sources, including in an installed CLI.
pub fn standard_sources() -> &'static [(&'static str, &'static str)] {
    &[
        ("std.prelude", include_str!("../../../stdlib/prelude.pr")),
        ("std.cli", include_str!("../../../stdlib/std/cli.pr")),
        ("std.ui", include_str!("../../../stdlib/std/ui.pr")),
        ("std.native", include_str!("../../../stdlib/std/native.pr")),
        (
            "std.terminal",
            include_str!("../../../stdlib/std/terminal.pr"),
        ),
        (
            "std.desktop",
            include_str!("../../../stdlib/std/desktop.pr"),
        ),
        (
            "std.process",
            include_str!("../../../stdlib/std/process.pr"),
        ),
        ("std.files", include_str!("../../../stdlib/std/files.pr")),
        (
            "std.testing",
            include_str!("../../../stdlib/std/testing.pr"),
        ),
        ("std.maths", include_str!("../../../stdlib/std/maths.pr")),
        ("std.net", include_str!("../../../stdlib/std/net.pr")),
        ("std.data", include_str!("../../../stdlib/std/data.pr")),
        ("std.regex", include_str!("../../../stdlib/std/regex.pr")),
        (
            "std.temporal",
            include_str!("../../../stdlib/std/temporal.pr"),
        ),
        (
            "std.concurrency",
            include_str!("../../../stdlib/std/concurrency.pr"),
        ),
        ("std.crypto", include_str!("../../../stdlib/std/crypto.pr")),
        ("std.secret", include_str!("../../../stdlib/std/secret.pr")),
        ("std.env", include_str!("../../../stdlib/std/env.pr")),
        (
            "std.builder",
            include_str!("../../../stdlib/std/builder.pr"),
        ),
        ("std.json", include_str!("../../../stdlib/std/json.pr")),
        ("std.stream", include_str!("../../../stdlib/std/stream.pr")),
    ]
}

/// Only this reserved namespace reaches native dispatch. Public names are source.
pub fn primitive_target(name: &str) -> Option<&'static str> {
    let name = name.strip_prefix("pear.runtime.")?;
    if let Some((target, _)) = ui_primitive(name) {
        return Some(target);
    }
    macro_rules! targets {
        ($($target:literal),* $(,)?) => {
            match name {
                $($target => Some(concat!("std.", $target)),)*
                "cli.args" => Some("pear.runtime.cli.args"),
                "string.replace_first" => Some("string_replace_first"),
                "string.bytes" => Some("String.bytes"),
                "string.starts_with" => Some("pear.runtime.string.starts_with"),
                "string.ends_with" => Some("pear.runtime.string.ends_with"),
                "string.trim" => Some("pear.runtime.string.trim"),
                "string.split" => Some("pear.runtime.string.split"),
                "string.repeated" => Some("pear.runtime.string.repeated"),
                "string.ascii_lowercase" => Some("pear.runtime.string.ascii_lowercase"),
                "string.ascii_uppercase" => Some("pear.runtime.string.ascii_uppercase"),
                "convert.int_to_string" => Some("pear.runtime.convert.int_to_string"),
                "convert.nat_to_string" => Some("pear.runtime.convert.nat_to_string"),
                "convert.int_to_nat" => Some("pear.runtime.convert.int_to_nat"),
                "convert.nat_to_int" => Some("pear.runtime.convert.nat_to_int"),
                "convert.parse_int" => Some("pear.runtime.convert.parse_int"),
                "convert.parse_nat" => Some("pear.runtime.convert.parse_nat"),
                _ => None,
            }
        };
    }
    targets!(
        "cli.read_stdin",
        "cli.read_line",
        "cli.set_exit_code",
        "cli.write_stdout",
        "cli.write_stderr",
        "native.call",
        "terminal.write",
        "terminal.size",
        "terminal.read_key",
        "desktop.open",
        "desktop.close",
        "desktop.next_event",
        "desktop.set_text",
        "desktop.set_value",
        "desktop.add",
        "process.run",
        "maths.abs",
        "maths.min",
        "maths.max",
        "maths.sqrt",
        "maths.sin",
        "maths.cos",
        "maths.floor",
        "maths.ceil",
        "maths.round",
        "maths.pow",
        "net.get",
        "net.request",
        "net.tcp_connect",
        "net.tcp_listen",
        "net.tcp_accept",
        "net.tcp_local_port",
        "net.tcp_send",
        "net.tcp_receive",
        "net.close",
        "data.sort",
        "data.range",
        "data.packed_ints",
        "data.packed_ints_size",
        "data.packed_ints_push",
        "data.packed_ints_get",
        "data.packed_ints_set",
        "data.packed_ints_slice",
        "data.packed_nats",
        "data.packed_nats_size",
        "data.packed_nats_push",
        "data.packed_nats_get",
        "data.packed_nats_set",
        "data.packed_nats_slice",
        "data.list",
        "data.map",
        "data.set",
        "data.contains",
        "data.get",
        "data.put",
        "data.keys",
        "data.values",
        "data.iterator",
        "data.next",
        "data.append",
        "data.remove",
        "data.text",
        "data.slice_bytes",
        "regex.compile",
        "regex.is_match",
        "regex.captures",
        "temporal.now",
        "temporal.monotonic",
        "temporal.sleep",
        "temporal.format",
        "temporal.parse",
        "temporal.parts",
        "temporal.from_parts",
        "concurrency.thread",
        "concurrency.join",
        "concurrency.pool",
        "concurrency.batch",
        "concurrency.batch_bytes",
        "concurrency.lock",
        "concurrency.acquire",
        "concurrency.release",
        "crypto.sha256",
        "crypto.hmac_sha256",
        "crypto.random_bytes",
        "crypto.constant_time_equal",
        "secret.create",
        "secret.use",
        "env.get",
        "env.names",
        "builder.create",
        "builder.append",
        "builder.append_bytes",
        "builder.to_text",
        "builder.to_bytes",
        "builder.drain_bytes",
        "json.parse",
        "json.stringify",
        "json.kind",
        "json.field",
        "json.item",
        "json.null",
        "json.from_bool",
        "json.from_int",
        "json.from_float",
        "json.from_string",
        "json.from_list",
        "json.from_map",
        "json.as_bool",
        "json.as_int",
        "json.as_float",
        "json.as_string",
        "json.as_list",
        "json.as_map",
        "json.doc_parse",
        "json.doc_options",
        "json.doc_select",
        "json.doc_paths",
        "json.doc_minify",
        "json.doc_write",
        "json.doc_write_string",
        "json.doc_next",
        "json.doc_root",
        "json.doc_field",
        "json.doc_item",
        "json.doc_kind",
        "json.doc_emit",
        "json.doc_number",
        "json.doc_bool",
        "json.doc_int",
        "json.doc_float",
        "json.doc_string",
        "json.doc_replace",
        "json.parser_new",
        "json.parser_options",
        "json.parser_feed",
        "json.parser_status",
        "json.parser_finish",
        "stream.reader",
        "stream.writer",
        "stream.appender",
        "stream.read",
        "stream.read_line",
        "stream.write",
        "stream.close",
        "stream.stdout_writer",
        "stream.write_all",
        "stream.flush",
        "stream.finish",
    )
}

fn primitive_name(target: &str) -> String {
    let operation = match target {
        "string_replace_first" => "string.replace_first",
        "String.bytes" => "string.bytes",
        _ => target.strip_prefix("std.").unwrap_or(target),
    };
    format!("pear.runtime.{operation}")
}

/// Native representation aliases. The one generic parameter is always T.
pub fn primitive_type(name: &str) -> Option<(usize, Type)> {
    Some(match name {
        "pear.runtime.desktop.Window" => (0, Type::named("std.desktop.Window")),
        "pear.runtime.ui.Ui" => (0, Type::named("std.ui.Ui")),
        "pear.runtime.net.Socket" => (0, Type::named("std.net.Socket")),
        "pear.runtime.regex.Regex" => (0, Type::named("std.regex.Regex")),
        "pear.runtime.secret.Secret" => (0, Type::named("std.secret.Secret")),
        "pear.runtime.builder.Builder" => (0, Type::named("std.builder.Builder")),
        "pear.runtime.json.Value" => (0, Type::named("std.json.Value")),
        "pear.runtime.json.Document" => (0, Type::named("std.json.Document")),
        "pear.runtime.json.Cursor" => (0, Type::named("std.json.Cursor")),
        "pear.runtime.json.Parser" => (0, Type::named("std.json.Parser")),
        "pear.runtime.stream.Reader" => (0, Type::named("std.stream.Reader")),
        "pear.runtime.stream.Writer" => (0, Type::named("std.stream.Writer")),
        "pear.runtime.stream.StdoutWriter" => (0, Type::named("std.stream.StdoutWriter")),
        "pear.runtime.concurrency.Lock" => (0, Type::named("std.concurrency.Lock")),
        "pear.runtime.concurrency.Pool" => (0, Type::named("std.concurrency.Pool")),
        "pear.runtime.data.PackedInts" => (0, Type::named("std.data.PackedInts")),
        "pear.runtime.data.PackedNats" => (0, Type::named("std.data.PackedNats")),
        "pear.runtime.data.Iterator" => (
            1,
            Type::Named("std.data.Iterator".into(), vec![Type::Variable("T".into())]),
        ),
        "pear.runtime.concurrency.Callback" => (
            1,
            Type::Function(Box::new(signature(&[], Type::Variable("T".into()), None))),
        ),
        _ => return None,
    })
}

pub fn builtin_bounds() -> BTreeMap<String, BTreeMap<String, BTreeSet<BuiltinBound>>> {
    use BuiltinBound::{Copyable, Numeric, Ordered};
    let entries: &[(&str, &[(&str, &[BuiltinBound])])] = &[
        ("std.maths.abs", &[("T", &[Numeric])]),
        ("std.maths.min", &[("T", &[Ordered])]),
        ("std.maths.max", &[("T", &[Ordered])]),
        ("std.data.sort", &[("T", &[Ordered, Copyable])]),
        ("std.data.get", &[("V", &[Copyable])]),
        ("std.data.put", &[("K", &[Copyable]), ("V", &[Copyable])]),
        ("std.data.keys", &[("K", &[Copyable])]),
        ("std.data.values", &[("V", &[Copyable])]),
        ("std.data.append", &[("T", &[Copyable])]),
        ("std.data.iterator", &[("T", &[Copyable])]),
        ("std.data.next", &[("T", &[Copyable])]),
        ("std.ui.signal", &[("T", &[Copyable])]),
        ("std.ui.reuse", &[("T", &[Copyable])]),
    ];
    entries
        .iter()
        .map(|(name, parameters)| {
            (
                primitive_name(name),
                parameters
                    .iter()
                    .map(|(parameter, bounds)| {
                        ((*parameter).into(), bounds.iter().copied().collect())
                    })
                    .collect(),
            )
        })
        .collect()
}

fn signature(
    parameters: &[(&str, Type, Ownership)],
    returns: Type,
    error: Option<&str>,
) -> FunctionType {
    FunctionType {
        parameters: parameters
            .iter()
            .map(|(name, ty, mode)| ParameterType {
                name: (*name).into(),
                ty: ty.clone(),
                mode: *mode,
            })
            .collect(),
        returns,
        uses: Default::default(),
        fails: error.into_iter().map(Type::named).collect(),
        type_parameters: Vec::new(),
        call_contracts: BTreeSet::new(),
    }
}

/// Core builtins and internal primitives, never public module signatures.
pub fn signatures() -> BTreeMap<String, FunctionType> {
    use Ownership::{Mut, Ref};
    use Type::*;
    let mut table: BTreeMap<std::string::String, FunctionType> = BTreeMap::new();
    let t = Variable("T".into());
    let k = Variable("K".into());
    let v = Variable("V".into());
    let list = |item| Named("List".into(), vec![item]);
    let map = |key, value| Named("Map".into(), vec![key, value]);
    let set = |item| Named("Set".into(), vec![item]);
    let mut add = |name: &str, args: Vec<(&str, Type, Ownership)>, result: Type, error| {
        let mut sig = signature(&args, result, error);
        fn variables(ty: &Type, names: &mut Vec<std::string::String>) {
            match ty {
                Type::Variable(name) if !names.contains(name) => names.push(name.clone()),
                Type::Named(_, args) | Type::Tuple(args) => {
                    for arg in args {
                        variables(arg, names);
                    }
                }
                Type::Task(value) => variables(value, names),
                Type::Result(ok, error) => {
                    variables(ok, names);
                    variables(error, names);
                }
                Type::Function(function) => {
                    for arg in &function.parameters {
                        variables(&arg.ty, names);
                    }
                    variables(&function.returns, names);
                }
                _ => {}
            }
        }
        for arg in &sig.parameters {
            variables(&arg.ty, &mut sig.type_parameters);
        }
        variables(&sig.returns, &mut sig.type_parameters);
        let name = if name.starts_with("std.")
            || matches!(name, "String.bytes" | "string_replace_first")
        {
            primitive_name(name)
        } else {
            name.into()
        };
        table.insert(name, sig);
    };
    for name in ["print", "log"] {
        add(name, vec![("value", t.clone(), Ref)], Unit, None);
    }
    add("len", vec![("value", t.clone(), Ref)], Nat, None);
    add("pear.runtime.cli.args", vec![], list(String), None);
    let cli_error = Some("std.cli.CliError");
    add(
        "std.cli.read_stdin",
        vec![("limit", Nat, Ref)],
        Bytes,
        cli_error,
    );
    add("std.cli.read_line", vec![], String, cli_error);
    add(
        "std.cli.set_exit_code",
        vec![("code", Nat, Ref)],
        Unit,
        cli_error,
    );
    for name in ["write_stdout", "write_stderr"] {
        add(
            &format!("std.cli.{name}"),
            vec![("data", Bytes, Ref)],
            Unit,
            cli_error,
        );
    }
    let secret = Type::named("std.secret.Secret");
    add(
        "std.secret.create",
        vec![("value", String, Ref)],
        secret.clone(),
        None,
    );
    add(
        "std.secret.use",
        vec![("secret", secret.clone(), Ref)],
        String,
        None,
    );
    add(
        "std.env.get",
        vec![("name", String, Ref)],
        secret,
        Some("std.env.EnvError"),
    );
    add("std.env.names", vec![], list(String), None);
    let builder = Type::named("std.builder.Builder");
    add("std.builder.create", vec![], builder.clone(), None);
    for (name, ty) in [("append", String), ("append_bytes", Bytes)] {
        add(
            &format!("std.builder.{name}"),
            vec![("builder", builder.clone(), Mut), ("value", ty, Ref)],
            Unit,
            None,
        );
    }
    add(
        "std.builder.to_text",
        vec![("builder", builder.clone(), Ref)],
        String,
        Some("std.data.DataError"),
    );
    add(
        "std.builder.to_bytes",
        vec![("builder", builder, Ref)],
        Bytes,
        None,
    );
    add(
        "std.builder.drain_bytes",
        vec![("builder", Type::named("std.builder.Builder"), Mut)],
        Bytes,
        None,
    );
    let json = Type::named("std.json.Value");
    let json_error = Some("std.json.JsonError");
    let json_list = list(json.clone());
    let json_map = map(String, json.clone());
    add(
        "std.json.parse",
        vec![("text", String, Ref)],
        json.clone(),
        json_error,
    );
    add("std.json.null", vec![], json.clone(), None);
    add(
        "std.json.from_float",
        vec![("value", Float, Ref)],
        json.clone(),
        json_error,
    );
    for (name, ty) in [
        ("from_bool", Bool),
        ("from_int", Int),
        ("from_string", String),
        ("from_list", json_list.clone()),
        ("from_map", json_map.clone()),
    ] {
        add(
            &format!("std.json.{name}"),
            vec![("value", ty, Ref)],
            json.clone(),
            None,
        );
    }
    add(
        "std.json.kind",
        vec![("value", json.clone(), Ref)],
        String,
        None,
    );
    for (name, ty) in [
        ("stringify", String),
        ("as_bool", Bool),
        ("as_int", Int),
        ("as_float", Float),
        ("as_string", String),
        ("as_list", json_list),
        ("as_map", json_map),
    ] {
        add(
            &format!("std.json.{name}"),
            vec![("value", json.clone(), Ref)],
            ty,
            json_error,
        );
    }
    for (name, ty) in [("field", String), ("item", Nat)] {
        add(
            &format!("std.json.{name}"),
            vec![("value", json.clone(), Ref), ("key", ty, Ref)],
            json.clone(),
            json_error,
        );
    }
    let document = Type::named("std.json.Document");
    let cursor = Type::named("std.json.Cursor");
    let parser = Type::named("std.json.Parser");
    add(
        "std.json.doc_parse",
        vec![("text", String, Ref)],
        document.clone(),
        json_error,
    );
    add(
        "std.json.doc_options",
        vec![
            ("text", String, Ref),
            ("depth", Nat, Ref),
            ("duplicates", String, Ref),
        ],
        document.clone(),
        json_error,
    );
    add(
        "std.json.doc_select",
        vec![
            ("text", String, Ref),
            ("name", String, Ref),
            ("depth", Nat, Ref),
            ("duplicates", String, Ref),
        ],
        String,
        json_error,
    );
    add(
        "std.json.doc_paths",
        vec![
            ("text", String, Ref),
            ("paths", list(list(String)), Ref),
            ("depth", Nat, Ref),
            ("duplicates", String, Ref),
        ],
        list(String),
        json_error,
    );
    add(
        "std.json.doc_minify",
        vec![
            ("text", String, Ref),
            ("depth", Nat, Ref),
            ("duplicates", String, Ref),
        ],
        String,
        json_error,
    );
    for name in ["doc_write", "doc_write_string"] {
        add(
            &format!("std.json.{name}"),
            vec![
                ("output", Type::named("std.builder.Builder"), Mut),
                ("document", document.clone(), Ref),
                ("cursor", cursor.clone(), Ref),
            ],
            Unit,
            json_error,
        );
    }
    add(
        "std.json.parser_options",
        vec![("depth", Nat, Ref), ("duplicates", String, Ref)],
        parser.clone(),
        json_error,
    );
    add(
        "std.json.doc_root",
        vec![("document", document.clone(), Ref)],
        cursor.clone(),
        None,
    );
    for (name, key) in [("doc_field", String), ("doc_item", Nat)] {
        add(
            &format!("std.json.{name}"),
            vec![
                ("document", document.clone(), Ref),
                ("cursor", cursor.clone(), Ref),
                ("key", key, Ref),
            ],
            cursor.clone(),
            json_error,
        );
    }
    for (name, result) in [
        ("doc_kind", String),
        ("doc_emit", String),
        ("doc_number", String),
        ("doc_next", cursor.clone()),
        ("doc_bool", Bool),
        ("doc_int", Int),
        ("doc_float", Float),
        ("doc_string", String),
    ] {
        add(
            &format!("std.json.{name}"),
            vec![
                ("document", document.clone(), Ref),
                ("cursor", cursor.clone(), Ref),
            ],
            result,
            json_error,
        );
    }
    add(
        "std.json.doc_replace",
        vec![
            ("document", document.clone(), Mut),
            ("cursor", cursor, Ref),
            ("text", String, Ref),
        ],
        Unit,
        json_error,
    );
    add("std.json.parser_new", vec![], parser.clone(), None);
    add(
        "std.json.parser_feed",
        vec![
            ("parser", parser.clone(), Mut),
            ("bytes", Bytes, Ref),
            ("eof", Bool, Ref),
        ],
        Nat,
        json_error,
    );
    add(
        "std.json.parser_status",
        vec![("parser", parser.clone(), Ref)],
        String,
        None,
    );
    add(
        "std.json.parser_finish",
        vec![("parser", parser, Mut)],
        document,
        json_error,
    );
    let reader = Type::named("std.stream.Reader");
    let writer = Type::named("std.stream.Writer");
    for (name, args, result) in [
        ("reader", vec![("path", String, Ref)], reader.clone()),
        ("writer", vec![("path", String, Ref)], writer.clone()),
        ("appender", vec![("path", String, Ref)], writer.clone()),
        (
            "read",
            vec![("reader", reader.clone(), Mut), ("limit", Nat, Ref)],
            Bytes,
        ),
        ("read_line", vec![("reader", reader, Mut)], String),
        (
            "write",
            vec![("writer", writer.clone(), Mut), ("data", Bytes, Ref)],
            Unit,
        ),
        ("close", vec![("writer", writer, Mut)], Unit),
    ] {
        add(
            &format!("std.stream.{name}"),
            args,
            result,
            Some("std.files.FileError"),
        );
    }
    let stdout_writer = Type::named("std.stream.StdoutWriter");
    add(
        "std.stream.stdout_writer",
        vec![("limit", Nat, Ref)],
        stdout_writer.clone(),
        Some("std.cli.CliError"),
    );
    add(
        "std.stream.write_all",
        vec![("writer", stdout_writer.clone(), Mut), ("data", Bytes, Ref)],
        Unit,
        Some("std.cli.CliError"),
    );
    for name in ["flush", "finish"] {
        add(
            &format!("std.stream.{name}"),
            vec![("writer", stdout_writer.clone(), Mut)],
            Unit,
            Some("std.cli.CliError"),
        );
    }
    add(
        "String.from_codepoint",
        vec![("codepoint", Nat, Ref)],
        String,
        Some("std.data.DataError"),
    );
    add(
        "String.from_codepoints",
        vec![("codepoints", list(Nat), Ref)],
        String,
        Some("std.data.DataError"),
    );
    add(
        "String.codepoint_at",
        vec![("self", String, Ref), ("index", Nat, Ref)],
        Nat,
        Some("std.data.DataError"),
    );
    add(
        "String.codepoints",
        vec![("self", String, Ref)],
        list(Nat),
        None,
    );
    add(
        "Bytes.from_list",
        vec![("values", list(Nat), Ref)],
        Bytes,
        Some("std.data.DataError"),
    );
    add(
        "std.data.append",
        vec![("items", list(t.clone()), Mut), ("value", t.clone(), Ref)],
        Unit,
        None,
    );
    add(
        "std.native.call",
        vec![
            ("library", String, Ref),
            ("operation", String, Ref),
            ("input", Bytes, Ref),
        ],
        Bytes,
        Some("std.native.NativeError"),
    );
    let terminal_error = Some("std.terminal.TerminalError");
    add(
        "std.terminal.write",
        vec![("text", String, Ref)],
        Unit,
        terminal_error,
    );
    add(
        "std.terminal.size",
        vec![],
        Type::named("std.terminal.Size"),
        terminal_error,
    );
    add("std.terminal.read_key", vec![], String, terminal_error);
    let window = Type::named("std.desktop.Window");
    ui::register(|name, args, ret, err| add(name, args, ret, err));
    add(
        "std.data.remove",
        vec![("items", list(t.clone()), Mut), ("index", Nat, Ref)],
        Unit,
        None,
    );
    let desktop_error = Some("std.desktop.DesktopError");
    add(
        "std.desktop.open",
        vec![
            ("title", String, Ref),
            ("width", Nat, Ref),
            ("height", Nat, Ref),
        ],
        window.clone(),
        desktop_error,
    );
    for (name, args, result) in [
        ("close", vec![], Unit),
        ("next_event", vec![], Type::named("std.desktop.Event")),
        (
            "set_text",
            vec![("control", Nat, Ref), ("text", String, Ref)],
            Unit,
        ),
        (
            "set_value",
            vec![("control", Nat, Ref), ("value", Nat, Ref)],
            Unit,
        ),
        (
            "add",
            vec![
                ("parent", Nat, Ref),
                ("kind", String, Ref),
                ("text", String, Ref),
                ("first", Nat, Ref),
                ("second", Nat, Ref),
                ("value", Nat, Ref),
                ("items", list(String), Ref),
            ],
            Nat,
        ),
    ] {
        let mut parameters = vec![("window", window.clone(), Mut)];
        parameters.extend(args);
        add(
            &format!("std.desktop.{name}"),
            parameters,
            result,
            desktop_error,
        );
    }
    add(
        "std.process.run",
        vec![
            ("program", String, Ref),
            ("args", list(String), Ref),
            ("timeout_ms", Nat, Ref),
        ],
        Type::named("std.process.Output"),
        Some("std.process.ProcessError"),
    );
    add(
        "Ok",
        vec![("value", t.clone(), Ref)],
        Result(Box::new(t.clone()), Box::new(Unknown)),
        None,
    );
    add(
        "Err",
        vec![("value", t.clone(), Ref)],
        Result(Box::new(Unknown), Box::new(t.clone())),
        None,
    );
    add(
        "Replay",
        vec![("path", String, Ref)],
        Named("Replay".into(), vec![]),
        None,
    );
    add(
        "string_replace_first",
        vec![
            ("text", String, Ref),
            ("search", String, Ref),
            ("replacement", String, Ref),
        ],
        String,
        None,
    );
    for (name, ty) in [("int_to_string", Int), ("nat_to_string", Nat)] {
        add(
            &format!("pear.runtime.convert.{name}"),
            vec![("value", ty, Ref)],
            String,
            None,
        );
    }
    for (name, input, output) in [
        ("int_to_nat", Int, Nat),
        ("nat_to_int", Nat, Int),
        ("parse_int", String, Int),
        ("parse_nat", String, Nat),
    ] {
        add(
            &format!("pear.runtime.convert.{name}"),
            vec![("value", input, Ref)],
            output,
            Some("std.data.DataError"),
        );
    }
    for name in ["starts_with", "ends_with"] {
        add(
            &format!("pear.runtime.string.{name}"),
            vec![("text", String, Ref), ("part", String, Ref)],
            Bool,
            None,
        );
    }
    for name in ["trim", "ascii_lowercase", "ascii_uppercase"] {
        add(
            &format!("pear.runtime.string.{name}"),
            vec![("text", String, Ref)],
            String,
            None,
        );
    }
    add(
        "pear.runtime.string.split",
        vec![("text", String, Ref), ("separator", String, Ref)],
        list(String),
        Some("std.data.DataError"),
    );
    add(
        "pear.runtime.string.repeated",
        vec![("text", String, Ref), ("count", Nat, Ref)],
        String,
        Some("std.data.DataError"),
    );
    for name in ["abs", "min", "max"] {
        let args = if name == "abs" {
            vec![("value", t.clone(), Ref)]
        } else {
            vec![("left", t.clone(), Ref), ("right", t.clone(), Ref)]
        };
        add(&format!("std.maths.{name}"), args, t.clone(), None);
    }
    for name in ["sqrt", "sin", "cos", "floor", "ceil", "round"] {
        add(
            &format!("std.maths.{name}"),
            vec![("value", Float, Ref)],
            Float,
            Some("std.maths.MathError"),
        );
    }
    add(
        "std.maths.pow",
        vec![("base", Float, Ref), ("exponent", Float, Ref)],
        Float,
        Some("std.maths.MathError"),
    );
    let regex = Type::named("std.regex.Regex");
    add(
        "std.regex.compile",
        vec![("pattern", String, Ref)],
        regex.clone(),
        Some("std.regex.RegexError"),
    );
    add(
        "std.regex.is_match",
        vec![("regex", regex.clone(), Ref), ("text", String, Ref)],
        Bool,
        None,
    );
    add(
        "std.regex.captures",
        vec![("regex", regex, Ref), ("text", String, Ref)],
        list(Type::named("std.regex.Capture")),
        Some("std.regex.RegexError"),
    );
    let socket = Named("std.net.Socket".into(), vec![]);
    for (name, args, ret) in [
        ("get", vec![("url", String, Ref)], String),
        (
            "request",
            vec![
                ("method", String, Ref),
                ("url", String, Ref),
                ("body", String, Ref),
            ],
            String,
        ),
        (
            "tcp_connect",
            vec![("host", String, Ref), ("port", Nat, Ref)],
            socket.clone(),
        ),
        (
            "tcp_listen",
            vec![("host", String, Ref), ("port", Nat, Ref)],
            socket.clone(),
        ),
        (
            "tcp_accept",
            vec![("listener", socket.clone(), Mut)],
            socket.clone(),
        ),
        ("tcp_local_port", vec![("socket", socket.clone(), Ref)], Nat),
        (
            "tcp_send",
            vec![("socket", socket.clone(), Mut), ("data", Bytes, Ref)],
            Nat,
        ),
        (
            "tcp_receive",
            vec![("socket", socket.clone(), Mut), ("limit", Nat, Ref)],
            Bytes,
        ),
        ("close", vec![("socket", socket, Mut)], Unit),
    ] {
        add(
            &format!("std.net.{name}"),
            args,
            ret,
            Some("std.net.NetError"),
        );
    }
    add(
        "std.data.sort",
        vec![("items", list(t.clone()), Ref)],
        list(t.clone()),
        None,
    );
    for (name, ty, scalar) in [
        ("packed_ints", "std.data.PackedInts", Int),
        ("packed_nats", "std.data.PackedNats", Nat),
    ] {
        let packed = Type::named(ty);
        let error = Some("std.data.DataError");
        add(&format!("std.data.{name}"), vec![], packed.clone(), None);
        add(
            &format!("std.data.{name}_size"),
            vec![("items", packed.clone(), Ref)],
            Nat,
            None,
        );
        add(
            &format!("std.data.{name}_push"),
            vec![
                ("items", packed.clone(), Mut),
                ("value", scalar.clone(), Ref),
            ],
            Unit,
            None,
        );
        add(
            &format!("std.data.{name}_get"),
            vec![("items", packed.clone(), Ref), ("index", Nat, Ref)],
            scalar.clone(),
            error,
        );
        add(
            &format!("std.data.{name}_set"),
            vec![
                ("items", packed.clone(), Mut),
                ("index", Nat, Ref),
                ("value", scalar, Ref),
            ],
            Unit,
            error,
        );
        add(
            &format!("std.data.{name}_slice"),
            vec![
                ("items", packed.clone(), Ref),
                ("begin", Nat, Ref),
                ("length", Nat, Ref),
            ],
            packed,
            error,
        );
    }
    add(
        "std.data.range",
        vec![("start", Int, Ref), ("end", Int, Ref)],
        list(Int),
        None,
    );
    add("std.data.list", vec![], list(t.clone()), None);
    add("std.data.map", vec![], map(k.clone(), v.clone()), None);
    add("std.data.set", vec![], set(t.clone()), None);
    add(
        "std.data.contains",
        vec![("items", t.clone(), Ref), ("key", k.clone(), Ref)],
        Bool,
        None,
    );
    add(
        "std.data.get",
        vec![
            ("items", map(k.clone(), v.clone()), Ref),
            ("key", k.clone(), Ref),
        ],
        v.clone(),
        Some("std.data.DataError"),
    );
    add(
        "std.data.put",
        vec![
            ("items", map(k.clone(), v.clone()), Mut),
            ("key", k.clone(), Ref),
            ("value", v.clone(), Ref),
        ],
        Unit,
        None,
    );
    add(
        "std.data.keys",
        vec![("items", map(k.clone(), v.clone()), Ref)],
        list(k.clone()),
        None,
    );
    add(
        "std.data.values",
        vec![("items", map(k, v.clone()), Ref)],
        list(v),
        None,
    );
    add(
        "std.data.iterator",
        vec![("items", list(t.clone()), Ref)],
        Named("std.data.Iterator".into(), vec![t.clone()]),
        None,
    );
    add(
        "std.data.next",
        vec![(
            "iterator",
            Named("std.data.Iterator".into(), vec![t.clone()]),
            Mut,
        )],
        t.clone(),
        Some("std.data.EndOfIteration"),
    );
    for name in ["now", "monotonic"] {
        add(
            &format!("std.temporal.{name}"),
            vec![],
            Int,
            Some("std.temporal.TimeError"),
        );
    }
    add(
        "std.temporal.sleep",
        vec![("milliseconds", Nat, Ref)],
        Unit,
        Some("std.temporal.TimeError"),
    );
    add(
        "std.temporal.format",
        vec![("unix_milliseconds", Int, Ref)],
        String,
        Some("std.temporal.TimeError"),
    );
    add(
        "std.temporal.parse",
        vec![("timestamp", String, Ref)],
        Int,
        Some("std.temporal.TimeError"),
    );
    add(
        "std.temporal.parts",
        vec![("unix_milliseconds", Int, Ref)],
        list(Int),
        Some("std.temporal.TimeError"),
    );
    add(
        "std.temporal.from_parts",
        [
            "year",
            "month",
            "day",
            "hour",
            "minute",
            "second",
            "millisecond",
        ]
        .into_iter()
        .map(|name| (name, Int, Ref))
        .collect(),
        Int,
        Some("std.temporal.TimeError"),
    );
    let lock = Named("std.concurrency.Lock".into(), vec![]);
    let pool = Named("std.concurrency.Pool".into(), vec![]);
    add(
        "std.concurrency.pool",
        vec![("workers", Nat, Ref)],
        pool.clone(),
        Some("std.concurrency.ConcurrencyError"),
    );
    add(
        "std.concurrency.batch",
        vec![
            ("pool", pool, Mut),
            ("input", list(Bytes), Ref),
            (
                "callback",
                Function(Box::new(signature(
                    &[("input", Bytes, Ref), ("index", Nat, Ref)],
                    Nat,
                    None,
                ))),
                Ref,
            ),
        ],
        list(Nat),
        Some("std.concurrency.ConcurrencyError"),
    );
    add(
        "std.concurrency.batch_bytes",
        vec![
            ("pool", Named("std.concurrency.Pool".into(), vec![]), Mut),
            ("input", list(Bytes), Ref),
            (
                "callback",
                Function(Box::new(signature(
                    &[("input", Bytes, Ref), ("index", Nat, Ref)],
                    Bytes,
                    None,
                ))),
                Ref,
            ),
        ],
        list(Bytes),
        Some("std.concurrency.ConcurrencyError"),
    );
    let function = Function(Box::new(signature(&[], t.clone(), None)));
    add(
        "std.concurrency.thread",
        vec![("function", function, Ref)],
        Task(Box::new(t.clone())),
        Some("std.concurrency.ConcurrencyError"),
    );
    add(
        "std.concurrency.join",
        vec![("task", Task(Box::new(t.clone())), Ref)],
        t,
        Some("std.concurrency.ConcurrencyError"),
    );
    add(
        "std.concurrency.lock",
        vec![],
        lock.clone(),
        Some("std.concurrency.ConcurrencyError"),
    );
    for name in ["acquire", "release"] {
        add(
            &format!("std.concurrency.{name}"),
            vec![("lock", lock.clone(), Ref)],
            Unit,
            Some("std.concurrency.ConcurrencyError"),
        );
    }
    add(
        "std.crypto.sha256",
        vec![("data", Bytes, Ref)],
        Bytes,
        Some("std.crypto.CryptoError"),
    );
    add(
        "std.crypto.hmac_sha256",
        vec![("key", Bytes, Ref), ("data", Bytes, Ref)],
        Bytes,
        Some("std.crypto.CryptoError"),
    );
    add(
        "std.crypto.random_bytes",
        vec![("count", Nat, Ref)],
        Bytes,
        Some("std.crypto.CryptoError"),
    );
    add(
        "std.crypto.constant_time_equal",
        vec![("left", Bytes, Ref), ("right", Bytes, Ref)],
        Bool,
        None,
    );
    // Byte conversion is explicit. Arbitrary bytes are not implicitly UTF-8.
    add("String.bytes", vec![("text", String, Ref)], Bytes, None);
    add(
        "std.data.slice_bytes",
        vec![
            ("bytes", Bytes, Ref),
            ("begin", Nat, Ref),
            ("length", Nat, Ref),
        ],
        Bytes,
        Some("std.data.DataError"),
    );
    add(
        "std.data.text",
        vec![("bytes", Bytes, Ref)],
        String,
        Some("std.data.DataError"),
    );
    let bounds = builtin_bounds();
    for (name, sig) in &mut table {
        if bounds.contains_key(name)
            || matches!(
                name.as_str(),
                "len"
                    | "pear.runtime.data.contains"
                    | "pear.runtime.concurrency.thread"
                    | "pear.runtime.concurrency.join"
            )
        {
            sig.call_contracts.insert(name.clone());
        }
    }
    table
}

/// C sources for the target compiler, never host Rust evaluation.
pub fn source_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime")
}
