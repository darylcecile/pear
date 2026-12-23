use super::*;

const CASES: &str = r#"
let parse_date = datetime
let leap: DateTime = try parse_date("2024-02-29T23:59:59.987Z")
log(try leap.year())
log(try leap.month())
log(try leap.day())
log(try leap.hour())
log(try leap.minute())
log(try leap.second())
log(try leap.millisecond())
log(try (try leap.with_date(2025, 3, 1)).to_string())
log(try (try leap.with_time(1, 2, 3, 4)).to_string())
log(try (try leap.add_days(1)).to_string())
log(try (try leap.add_hours(-24)).to_string())
log(try (try leap.add_minutes(1)).to_string())
log(try (try leap.add_seconds(1)).to_string())
let next_day = try leap.add_milliseconds(13)
log(try next_day.to_string())
log(try leap.to_string())
log(try leap.is_before(next_day))
log(try next_day.is_after(leap))
log(try leap.same_day_as(next_day))
log(try leap.same_day_as(try leap.with_time(0, 0)))
log(try leap.milliseconds_until(next_day))
log(try next_day.milliseconds_until(leap))
log(try leap.milliseconds_until(leap))

let from_unix = datetime_from_unix_milliseconds
let pre_epoch = try from_unix(-1)
log(pre_epoch.to_unix_milliseconds())
log(try pre_epoch.to_string())
log(try (try pre_epoch.start_of_day()).to_string())
log((try pre_epoch.start_of_day()).to_unix_milliseconds())
log(try pre_epoch.same_day_as(try from_unix(-86400000)))
log(try (try pre_epoch.add_milliseconds(1)).to_string())
let year_end = try datetime("1999-12-31T23:59:59.999Z")
log(try (try year_end.add_milliseconds(1)).to_string())

let earliest = try datetime_utc(0, 1, 1)
let latest = try datetime("9999-12-31T23:59:59.999Z")
log(try earliest.to_string())
log(try (try datetime_utc(0, 2, 29)).to_string())
log(try (try latest.add_milliseconds(0)).to_string())
log(try earliest.milliseconds_until(latest))
match earliest.add_milliseconds(-1) { Ok(value) => log("unexpected"); Err(error) => log("below range") }
match latest.add_milliseconds(1) { Ok(value) => log("unexpected"); Err(error) => log("above range") }
match leap.add_days(9223372036854775807) { Ok(value) => log("unexpected"); Err(error) => log("positive amount overflow") }
match leap.add_hours(-9223372036854775808) { Ok(value) => log("unexpected"); Err(error) => log("negative amount overflow") }
match datetime("2023-02-29T00:00:00.000Z") { Ok(value) => log("unexpected"); Err(error) => log("invalid parsed date") }
match datetime_utc(2023, 2, 29) { Ok(value) => log("unexpected"); Err(error) => log("invalid UTC date") }
match leap.with_date(2023, 2, 29) { Ok(value) => log("unexpected"); Err(error) => log("invalid replacement date") }
match leap.with_time(24, 0) { Ok(value) => log("unexpected"); Err(error) => log("invalid replacement time") }
match datetime_from_unix_milliseconds(9223372036854775807) { Ok(value) => log("unexpected"); Err(error) => log("invalid raw factory") }

let raw_date = DateTime(-9223372036854775808)
log(raw_date.to_unix_milliseconds())
match raw_date.add_milliseconds(0) { Ok(value) => log("unexpected"); Err(error) => log("raw arithmetic validated") }
match raw_date.is_after(leap) { Ok(value) => log("unexpected"); Err(error) => log("raw receiver validated") }
match leap.is_before(raw_date) { Ok(value) => log("unexpected"); Err(error) => log("raw comparison argument validated") }
match leap.milliseconds_until(raw_date) { Ok(value) => log("unexpected"); Err(error) => log("raw difference validated") }

let current = try datetime_now()
let roundtrip = try datetime(try current.to_string())
log(current.to_unix_milliseconds() == roundtrip.to_unix_milliseconds())
"#;

pub(super) const OUTPUT: &str = concat!(
    "2024-02-29T09:30:00.000Z\n2024-02-29T09:15:00.000Z\n2024-02-28T00:00:00.000Z\n900000\n",
    "2024\n2\n29\n23\n59\n59\n987\n",
    "2025-03-01T23:59:59.987Z\n2024-02-29T01:02:03.004Z\n",
    "2024-03-01T23:59:59.987Z\n2024-02-28T23:59:59.987Z\n",
    "2024-03-01T00:00:59.987Z\n2024-03-01T00:00:00.987Z\n2024-03-01T00:00:00.000Z\n",
    "2024-02-29T23:59:59.987Z\ntrue\ntrue\nfalse\ntrue\n13\n-13\n0\n",
    "-1\n1969-12-31T23:59:59.999Z\n1969-12-31T00:00:00.000Z\n-86400000\ntrue\n",
    "1970-01-01T00:00:00.000Z\n2000-01-01T00:00:00.000Z\n",
    "0000-01-01T00:00:00.000Z\n0000-02-29T00:00:00.000Z\n9999-12-31T23:59:59.999Z\n",
    "315569519999999\nbelow range\nabove range\npositive amount overflow\nnegative amount overflow\n",
    "invalid parsed date\ninvalid UTC date\ninvalid replacement date\ninvalid replacement time\ninvalid raw factory\n",
    "-9223372036854775808\nraw arithmetic validated\nraw receiver validated\nraw comparison argument validated\nraw difference validated\ntrue\n"
);

pub(super) fn source() -> String {
    format!(
        "{}\n{CASES}",
        include_str!("../../../../examples/datetime_values.pr")
    )
}

#[test]
fn utc_datetime_values_execute_in_all_targets() {
    let source = source();
    let result = checked(&source);
    let directory = Directory::new();
    let jit = pear_backend::run(&result, &[], &directory.options(Target::Jit)).unwrap();
    assert_eq!(jit.exit_code, 0, "{}\n{}", jit.stderr, jit.stdout);
    assert_eq!(jit.stdout, OUTPUT);
    let mut entries = BTreeSet::new();
    let prelude = &result.program.modules["std.prelude"];
    for statement in &prelude.program.statements {
        match &statement.kind {
            StmtKind::Class(class) if class.name == "DateTime" => {
                entries.insert("std.prelude.DateTime".into());
            }
            StmtKind::Function(function)
                if function.exported && function.name.starts_with("datetime") =>
            {
                entries.insert(format!("std.prelude.{}", function.name));
            }
            StmtKind::TypePrototype { methods, .. }
                if result.program.symbols[&statement.id] == "std.prelude.DateTime" =>
            {
                entries.extend(
                    methods
                        .iter()
                        .map(|method| format!("std.prelude.DateTime.{}", method.name)),
                );
            }
            _ => {}
        }
    }
    let compiled_entries: BTreeSet<_> = jit.compiled_functions.iter().cloned().collect();
    let unexecuted: Vec<_> = entries.difference(&compiled_entries).collect();
    assert!(
        unexecuted.is_empty(),
        "unexecuted DateTime bodies: {unexecuted:?}"
    );
    for name in [
        "std.temporal.parts",
        "std.temporal.from_parts",
        "std.prelude.datetime_shift",
    ] {
        assert!(compiled_entries.contains(name), "{name}");
    }
    let native = compiled(&result, &directory, Target::Native);
    let wasi = compiled(&result, &directory, Target::Wasm);
    assert_eq!(native, OUTPUT);
    assert_eq!(wasi, OUTPUT);
    evidence(
        "datetime-values.json",
        serde_json::json!({
            "source": source, "prelude": prelude.source,
            "jit_stdout": jit.stdout, "native_stdout": native, "wasi_stdout": wasi,
            "compiled_functions": jit.compiled_functions,
            "entry_coverage": {
                "total": entries.len(), "executed": entries.intersection(&compiled_entries).count(),
                "entries": entries, "unexecuted": unexecuted,
                "limitation": "Function entry accounting is not Pear line or branch coverage."
            },
            "clock_check": "datetime_now is checked only by an exact roundtrip of its one sampled value."
        }),
    );
}
