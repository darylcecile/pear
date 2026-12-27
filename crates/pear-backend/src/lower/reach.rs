//! Dead-code elimination for compiled programs.
//!
//! Generated code names a function by its C symbol or by a string literal. The runtime builds
//! one more kind of name, `Type.operation`, from the class name of an effect provider. Keeping
//! everything a reachable literal could name is therefore conservative: ordinary text can only
//! keep too much.
use super::{Lowered, quoted};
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

/// String literals without their quotes, still escaped, and identifiers.
fn tokens(source: &str) -> (Vec<&str>, Vec<&str>) {
    let bytes = source.as_bytes();
    let (mut literals, mut identifiers) = (vec![], vec![]);
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        match bytes[at] {
            quote @ (b'"' | b'\'') => {
                at += 1;
                while at < bytes.len() && bytes[at] != quote {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                if quote == b'"' {
                    literals.push(&source[start + 1..at.min(bytes.len())]);
                }
                at += 1;
            }
            byte if byte.is_ascii_alphanumeric() || byte == b'_' => {
                while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                    at += 1;
                }
                identifiers.push(&source[start..at]);
            }
            _ => at += 1,
        }
    }
    (literals, identifiers)
}

fn escaped(name: &str) -> String {
    let literal = quoted(name);
    literal[1..literal.len() - 1].to_owned()
}

impl Lowered {
    /// Drop functions that the program cannot call, then return the runtime families it can.
    pub fn prune(&mut self) -> String {
        let mut reachable = BTreeSet::from([ENTRY.to_owned()]);
        let mut families = BTreeSet::new();
        {
            let names: BTreeMap<_, _> = self
                .functions
                .iter()
                .map(|(key, function)| (escaped(&function.name), key))
                .collect();
            let symbols: BTreeMap<_, _> = self
                .functions
                .iter()
                .map(|(key, function)| (function.symbol.as_str(), key))
                .collect();
            let mut pending = vec![ENTRY.to_owned()];
            while let Some(name) = pending.pop() {
                let (literals, identifiers) = tokens(&self.functions[&name].source);
                for (entry, family) in [
                    ("pear_json_lookup", "JSON"),
                    ("pear_builder_op", "BUILDER"),
                    ("pear_data_op", "DATA"),
                    ("PEAR_DATA_REMOVE", "DATA_REMOVE"),
                ] {
                    if identifiers.contains(&entry) {
                        families.insert(family);
                    }
                }
                let mut found: Vec<&String> = identifiers
                    .iter()
                    .filter_map(|identifier| symbols.get(identifier).copied())
                    .collect();
                for literal in literals {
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
