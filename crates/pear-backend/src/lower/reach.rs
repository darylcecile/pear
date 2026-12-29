//! Dead-code elimination for compiled programs.
//!
//! Lowered calls name a function by its direct symbol or by a string literal. The runtime builds
//! one more kind of name, `Type.operation`, from the class name of an effect provider. Keeping
//! everything a reachable literal could name is therefore conservative: ordinary text can only
//! keep too much.
use super::{Arg, Lowered};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Bound,
};

const ENTRY: &str = "__pear_entry";

/// Each `FAMILY_` flag in pear_runtime.c, with the names that its dispatch accepts.
const FAMILIES: &[(&str, &[&str])] = &[
    ("CLI", &["std.cli."]),
    ("NATIVE", &["std.native."]),
    ("PROCESS", &["std.process."]),
    ("TERMINAL", &["std.terminal."]),
    ("FILES", &["std.files."]),
    (
        "UNICODE",
        &["String.from_codepoint", "String.codepoint", "Bytes."],
    ),
    ("SECRET", &["std.secret."]),
    ("ENV", &["std.env."]),
    ("BUILDER", &["std.builder."]),
    ("JSON", &["std.json."]),
    ("STREAM", &["std.stream."]),
    ("STRING", &["pear.runtime.string."]),
    ("CONVERT", &["pear.runtime.convert."]),
    ("MATHS", &["std.maths."]),
    ("DATA", &["std.data.", "String.bytes"]),
    ("REGEX", &["std.regex."]),
    ("TEMPORAL", &["std.temporal."]),
    ("NET", &["std.net."]),
    ("CRYPTO", &["std.crypto."]),
    ("CONCURRENCY", &["std.concurrency."]),
];

impl Lowered {
    /// Drop functions that the program cannot call, then return the runtime families it can.
    pub fn prune(&mut self) -> String {
        let mut reachable = BTreeSet::from([ENTRY.to_owned()]);
        let mut families = BTreeSet::new();
        {
            let names: BTreeMap<_, _> = self
                .functions
                .iter()
                .map(|(key, function)| (function.name.clone(), key))
                .collect();
            let symbols: BTreeMap<_, _> = self
                .functions
                .iter()
                .map(|(key, function)| (function.symbol.as_str(), key))
                .collect();
            let mut pending = vec![ENTRY.to_owned()];
            while let Some(name) = pending.pop() {
                let f = &self.functions[&name];
                let mut found = vec![];
                let mut literals = vec![];
                for (entry, args) in std::iter::once(&f.direct)
                    .chain(f.resume.iter())
                    .chain(f.descriptors.helpers.values())
                    .flat_map(|code| code.calls())
                {
                    if let Some(key) = entry.strip_suffix("_d").and_then(|s| symbols.get(s)) {
                        found.push(*key);
                    }
                    match entry {
                        "pear_json_lookup" => {
                            families.insert("JSON");
                        }
                        "pear_builder_op" => {
                            families.insert("BUILDER");
                        }
                        "pear_data_op" => {
                            families.insert("DATA");
                            if matches!(args.get(1), Some(Arg::Int(8))) {
                                families.insert("DATA_REMOVE");
                            }
                        }
                        _ => {}
                    }
                    for arg in args {
                        if let Arg::Str(value) = arg {
                            literals.push(value.as_str());
                        }
                    }
                }
                for literal in literals {
                    if literal == "std.data.remove" {
                        families.insert("DATA_REMOVE");
                    }
                    found.extend(names.get(literal));
                    let members = format!("{literal}.");
                    found.extend(
                        names
                            .range::<str, _>((Bound::Included(members.as_str()), Bound::Unbounded))
                            .take_while(|(name, _)| name.starts_with(&members))
                            .map(|(_, key)| *key),
                    );
                    for (family, prefixes) in FAMILIES {
                        if prefixes.iter().any(|prefix| literal.starts_with(prefix)) {
                            families.insert(*family);
                        }
                    }
                }
                for key in found {
                    if reachable.insert(key.clone()) {
                        pending.push(key.clone());
                    }
                }
            }
        }
        self.functions.retain(|key, _| reachable.contains(key));
        if !self.uses_scheduler() {
            for function in self.functions.values_mut() {
                function.resume = None;
            }
        }
        let used: Vec<_> = families
            .iter()
            .map(|family| format!("FAMILY_{family}"))
            .collect();
        if used.is_empty() {
            "0".into()
        } else {
            used.join("|")
        }
    }
}
