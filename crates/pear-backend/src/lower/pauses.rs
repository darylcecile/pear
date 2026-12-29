//! Find the entries a task can reach, independently of synchronous call sites.
use super::{Function, ir::Arg};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub(super) enum Pause {
    Budget,
    Value(&'static str),
    Cleanup(&'static str),
}

/// The poll ABI matches the ordinary call. Value polls also take an output
/// pointer. Frame destruction is the only call that needs an extra context.
pub(super) fn pause(name: &str) -> Option<Pause> {
    use Pause::*;
    Some(match name {
        "pear_ready" | "pear_cancelled" => Budget,
        "pear_call" => Value("pear_poll_call"),
        "pear_invoke" => Value("pear_poll_invoke"),
        "pear_builtin" => Value("pear_poll_builtin"),
        "pear_effect_call" => Value("pear_poll_effect_call"),
        "pear_effect_call_typed" => Value("pear_poll_effect_call_typed"),
        "pear_effect_call_owned" => Value("pear_poll_effect_call_owned"),
        "pear_scope_leave" => Value("pear_poll_scope_leave"),
        "pear_await" => Value("pear_poll_await"),
        "pear_await_take" => Value("pear_poll_await_take"),
        "pear_drop" => Cleanup("pear_poll_drop"),
        "pear_frame_free" => Cleanup("pear_poll_frame_free"),
        "pear_assign" => Cleanup("pear_poll_assign"),
        "pear_assign_owned" => Cleanup("pear_poll_assign_owned"),
        "pear_set_field" => Cleanup("pear_poll_set_field"),
        "pear_set_field_owned" => Cleanup("pear_poll_set_field_owned"),
        "pear_set_index" => Cleanup("pear_poll_set_index"),
        "pear_set_index_owned" => Cleanup("pear_poll_set_index_owned"),
        "pear_ir_set_index_at" => Cleanup("pear_poll_set_index_at"),
        "pear_global_set" => Cleanup("pear_poll_global_set"),
        "pear_end_provide" => Cleanup("pear_poll_end_provide"),
        "pear_scope_fail" => Cleanup("pear_poll_scope_fail"),
        _ => return None,
    })
}

pub(super) fn resumable(functions: &BTreeMap<String, Function>) -> BTreeSet<String> {
    let mut pending = Vec::new();
    let mut callbacks = BTreeSet::new();
    let mut indirect = false;
    for function in functions.values() {
        for (name, args) in function.direct.calls() {
            match (name, args) {
                ("pear_async", [_, _, Arg::Str(name), ..]) => pending.push(name),
                ("pear_async_invoke", _) => indirect = true,
                ("pear_function" | "pear_function_borrowed", [_, Arg::Str(name), ..]) => {
                    callbacks.insert(name);
                }
                _ => {}
            }
        }
    }
    if indirect {
        pending.extend(callbacks.iter().copied());
    }

    // A registered call is itself a potential wait (including first use in
    // ORC). Follow the boxed entry, not the direct ABI, to a fixed point.
    let mut seen = BTreeSet::new();
    let mut selected = BTreeSet::new();
    while let Some(target) = pending.pop() {
        if !seen.insert(target) {
            continue;
        }
        let Some(function) = functions.get(target) else {
            continue;
        };
        let Some(body) = function.resume.as_ref() else {
            continue;
        };
        // Boxing adds an entry check and error cleanup even to a pure leaf.
        // Keep its ordinary entry unless it actually calls out or can pause.
        if function
            .direct
            .calls()
            .any(|(name, _)| pause(name).is_some())
            || body
                .calls()
                .any(|(name, _)| matches!(pause(name), Some(Pause::Value(_))))
        {
            selected.insert(target.clone());
        }
        for (name, args) in body.calls() {
            match (name, args) {
                ("pear_call", [_, Arg::Str(name), ..]) => pending.push(name),
                ("pear_invoke", _) if !indirect => {
                    indirect = true;
                    pending.extend(callbacks.iter().copied());
                }
                (
                    "pear_effect_call" | "pear_effect_call_typed" | "pear_effect_call_owned",
                    [_, _, Arg::Str(op), ..],
                ) => {
                    // The provider class is selected at run time.
                    let suffix = format!(".{op}");
                    pending.extend(functions.keys().filter(|name| name.ends_with(&suffix)));
                }
                (
                    "pear_call"
                    | "pear_effect_call"
                    | "pear_effect_call_typed"
                    | "pear_effect_call_owned",
                    _,
                ) => {
                    pending.extend(functions.keys());
                }
                _ => {}
            }
        }
    }
    selected
}
