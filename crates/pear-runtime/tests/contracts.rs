use pear_core::{ast::Ownership, types::Type};
use pear_runtime::{BuiltinBound, builtin_bounds, effects, signatures, source_dir};

#[test]
fn canonical_names_have_complete_types_and_ownership() {
    let functions = signatures();
    assert!(functions.len() >= 60);
    for module in [
        "std.files",
        "std.maths",
        "std.net",
        "std.data",
        "std.temporal",
        "std.concurrency",
        "std.crypto",
    ] {
        assert!(functions.keys().any(|name| name.starts_with(module)));
    }
    assert_eq!(functions["std.files.Files.read"].returns, Type::String);
    assert_eq!(
        functions["std.files.Files.read"].fails,
        vec![Type::named("std.files.FileError")]
    );
    assert_eq!(functions["std.data.put"].parameters[0].mode, Ownership::Mut);
    assert_eq!(functions["String.replace"].parameters.len(), 3);
    assert_eq!(functions["std.data.get"].type_parameters, ["K", "V"]);
    assert_eq!(functions["std.concurrency.thread"].type_parameters, ["T"]);
    assert_eq!(
        functions["std.concurrency.join"].returns,
        Type::Variable("T".into())
    );
    assert_eq!(functions["Ok"].type_parameters, ["T"]);
    for (name, signature) in &functions {
        assert!(
            signature
                .parameters
                .iter()
                .all(|parameter| parameter.ty != Type::Unknown),
            "{name}"
        );
        assert_ne!(signature.returns, Type::Unknown, "{name}");
        assert_eq!(
            signature.uses.contains("std.files.Files"),
            name.starts_with("std.files.")
        );
    }
}

#[test]
fn explicit_effect_operations_match_dispatch_aliases() {
    let effects = effects();
    let functions = signatures();
    assert_eq!(effects.len(), 1);
    assert_eq!(effects["std.files.Files"].len(), 6);
    for (operation, signature) in &effects["std.files.Files"] {
        assert_eq!(signature, &functions[&format!("std.files.{operation}")]);
        assert_eq!(
            signature,
            &functions[&format!("std.files.Files.{operation}")]
        );
    }

    assert!(source_dir().join("pear_runtime.h").is_file());
    assert!(source_dir().join("pear_runtime.c").is_file());
}

#[test]
fn native_generic_bounds_refer_to_declared_type_parameters() {
    use BuiltinBound::{Copyable, Numeric, Ordered};
    let functions = signatures();
    let bounds = builtin_bounds();
    for (name, parameters) in &bounds {
        assert!(functions[name].call_contracts.contains(name));
        for (parameter, requirements) in parameters {
            assert!(
                functions[name].type_parameters.contains(parameter),
                "{name}.{parameter}"
            );
            assert!(!requirements.is_empty());
        }
    }
    assert!(bounds["std.maths.abs"]["T"].contains(&Numeric));
    assert!(bounds["std.maths.min"]["T"].contains(&Ordered));
    assert!(bounds["std.data.sort"]["T"].contains(&Copyable));
    assert!(bounds["std.data.sort"]["T"].contains(&Ordered));
    assert_eq!(
        bounds["std.data.get"]
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["V"]
    );
    assert_eq!(bounds["std.data.put"].len(), 2);
    assert!(!bounds.contains_key("std.data.map"));
    assert!(!bounds.contains_key("std.data.contains"));
    assert!(
        functions["std.concurrency.thread"]
            .call_contracts
            .contains("std.concurrency.thread")
    );
    assert!(functions["std.files.read"].call_contracts.is_empty());
}
