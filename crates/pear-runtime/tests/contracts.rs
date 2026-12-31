use pear_core::{ast::Ownership, types::Type};
use pear_runtime::{
    BuiltinBound, builtin_bounds, primitive_target, primitive_type, signatures, source_dir,
    standard_sources,
};

#[test]
fn primitive_contracts_match_native_dispatch() {
    let functions = signatures();
    for (name, signature) in &functions {
        assert!(
            signature
                .parameters
                .iter()
                .all(|parameter| parameter.ty != Type::Unknown)
        );
        assert_ne!(signature.returns, Type::Unknown, "{name}");
        assert!(signature.uses.is_empty());
        if name.starts_with("pear.runtime.") {
            assert!(primitive_target(name).is_some(), "{name}");
        }
    }
    assert_eq!(
        functions["pear.runtime.data.put"].parameters[0].mode,
        Ownership::Mut
    );
    assert_eq!(
        functions["pear.runtime.string.replace_first"]
            .parameters
            .len(),
        3
    );
    assert_eq!(
        functions["pear.runtime.data.get"].type_parameters,
        ["K", "V"]
    );
    assert_eq!(
        functions["pear.runtime.concurrency.thread"].type_parameters,
        ["T"]
    );
    assert_eq!(
        functions["pear.runtime.concurrency.join"].returns,
        Type::Variable("T".into())
    );
    assert_eq!(functions["Ok"].type_parameters, ["T"]);
    assert_eq!(
        primitive_target("pear.runtime.crypto.sha256"),
        Some("std.crypto.sha256")
    );
    assert_eq!(
        primitive_target("pear.runtime.string.bytes"),
        Some("String.bytes")
    );
    assert_eq!(
        primitive_target("pear.runtime.string.replace_first"),
        Some("string_replace_first")
    );
    assert_eq!(primitive_target("std.maths.abs"), None);
    assert_eq!(primitive_target("pear.runtime.unknown"), None);
    assert!(source_dir().join("pear_runtime.h").is_file());
    assert!(source_dir().join("pear_runtime.c").is_file());
}

#[test]
fn bundled_modules_and_opaque_types_have_stable_identities() {
    for (name, text) in standard_sources() {
        assert!(text.starts_with(&format!("module {name}\n")));
        assert!(text.contains("export "));
    }
    assert_eq!(standard_sources().len(), 22);
    assert_eq!(
        primitive_type("pear.runtime.ui.Ui"),
        Some((0, Type::named("std.ui.Ui")))
    );
    assert_eq!(
        primitive_type("pear.runtime.regex.Regex"),
        Some((0, Type::named("std.regex.Regex")))
    );
    assert_eq!(
        primitive_type("pear.runtime.net.Socket"),
        Some((0, Type::named("std.net.Socket")))
    );
    assert_eq!(
        primitive_type("pear.runtime.concurrency.Lock"),
        Some((0, Type::named("std.concurrency.Lock")))
    );
    assert_eq!(
        primitive_type("pear.runtime.data.Iterator"),
        Some((
            1,
            Type::Named("std.data.Iterator".into(), vec![Type::Variable("T".into())])
        ))
    );
    let (arity, Type::Function(callback)) =
        primitive_type("pear.runtime.concurrency.Callback").unwrap()
    else {
        panic!("callback type")
    };
    assert_eq!(arity, 1);
    assert!(callback.parameters.is_empty());
    assert!(callback.uses.is_empty());
    assert!(callback.fails.is_empty());
    assert_eq!(callback.returns, Type::Variable("T".into()));
    assert!(primitive_type("Socket").is_none());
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
    assert!(bounds["pear.runtime.maths.abs"]["T"].contains(&Numeric));
    assert!(bounds["pear.runtime.maths.min"]["T"].contains(&Ordered));
    assert!(bounds["pear.runtime.data.sort"]["T"].contains(&Copyable));
    assert!(bounds["pear.runtime.data.sort"]["T"].contains(&Ordered));
    assert_eq!(
        bounds["pear.runtime.data.get"]
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["V"]
    );
    assert_eq!(bounds["pear.runtime.data.put"].len(), 2);
    assert!(
        functions["pear.runtime.concurrency.thread"]
            .call_contracts
            .contains("pear.runtime.concurrency.thread")
    );
}
