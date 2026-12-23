//! Typed native runtime contracts. This crate does not evaluate Pear programs.
use pear_core::{
    ast::Ownership,
    types::{FunctionType, ParameterType, Type},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

/// Requirements imposed by native operations on inferred generic arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BuiltinBound {
    Copyable,
    Numeric,
    Ordered,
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
        ("std.data.iterator", &[("T", &[Copyable])]),
        ("std.data.next", &[("T", &[Copyable])]),
    ];
    entries
        .iter()
        .map(|(name, parameters)| {
            (
                (*name).into(),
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

/// The authoritative canonical builtin names and their ownership contracts.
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
        table.insert(name.into(), sig);
    };
    for name in ["print", "log"] {
        add(name, vec![("value", t.clone(), Ref)], Unit, None);
    }
    add("len", vec![("value", t.clone(), Ref)], Nat, None);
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
    for name in ["string_replace_first", "String.replace"] {
        add(
            name,
            vec![
                ("self", String, Ref),
                ("search", String, Ref),
                ("replacement", String, Ref),
            ],
            String,
            None,
        );
    }
    for prefix in ["std.files", "std.files.Files"] {
        for (name, args, ret) in [
            ("read", vec![("path", String, Ref)], String),
            (
                "write",
                vec![("path", String, Ref), ("content", String, Ref)],
                Unit,
            ),
            ("exists", vec![("path", String, Ref)], Bool),
            ("list", vec![("path", String, Ref)], list(String)),
            ("remove", vec![("path", String, Ref)], Unit),
            ("mkdir", vec![("path", String, Ref)], Unit),
        ] {
            add(
                &format!("{prefix}.{name}"),
                args,
                ret,
                Some("std.files.FileError"),
            );
        }
    }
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
    let lock = Named("std.concurrency.Lock".into(), vec![]);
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
    add("String.bytes", vec![("self", String, Ref)], Bytes, None);
    add("std.data.bytes", vec![("text", String, Ref)], Bytes, None);
    add(
        "std.data.text",
        vec![("bytes", Bytes, Ref)],
        String,
        Some("std.data.DataError"),
    );
    let bounds = builtin_bounds();
    for (name, sig) in &mut table {
        if name.starts_with("std.files.") {
            sig.uses.insert("std.files.Files".into());
        }
        if bounds.contains_key(name)
            || matches!(
                name.as_str(),
                "len" | "std.data.contains" | "std.concurrency.thread" | "std.concurrency.join"
            )
        {
            sig.call_contracts.insert(name.clone());
        }
    }
    table
}

/// Explicit effects, separate from ordinary modules.
pub fn effects() -> BTreeMap<String, BTreeMap<String, FunctionType>> {
    let operations = signatures()
        .into_iter()
        .filter_map(|(name, signature)| {
            name.strip_prefix("std.files.Files.")
                .map(|operation| (operation.into(), signature))
        })
        .collect();
    BTreeMap::from([("std.files.Files".into(), operations)])
}

/// C sources for the target compiler, never host Rust evaluation.
pub fn source_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime")
}
