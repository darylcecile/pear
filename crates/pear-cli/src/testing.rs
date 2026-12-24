use crate::{Options, Report, check_entry, read_source};
use pear_core::{
    Diagnostic,
    ast::{Annotation, Expr, ExprKind, Literal, Stmt, StmtKind},
    contracts::{BuildOptions, CheckOptions, CheckResult, ModuleUnit, RunResult, Target},
};
use serde_json::json;
use std::path::{Path, PathBuf};

fn discover(path: &Path, options: &CheckOptions) -> Result<Option<CheckResult>, Vec<Diagnostic>> {
    let source = read_source(path)?;
    if !source.text.contains('@') {
        return Ok(None);
    }
    let program = pear_parser::parse(&source)?;
    if !program
        .annotations
        .iter()
        .any(|a| a.name.rsplit('.').next() == Some("test"))
    {
        return Ok(None);
    }
    check_entry(path, ModuleUnit { source, program }, options).map(Some)
}

fn run_test(
    checked: &CheckResult,
    test: &Annotation,
    build: &BuildOptions,
) -> Result<RunResult, Vec<Diagnostic>> {
    let mut entry = checked.program.entry.clone();
    // Keep declarations and global initializers, not the script's commands.
    entry.program.statements.retain(|statement| {
        matches!(
            statement.kind,
            StmtKind::Import(_)
                | StmtKind::Function(_)
                | StmtKind::Type(_)
                | StmtKind::Class(_)
                | StmtKind::Effect(_)
                | StmtKind::State(_)
                | StmtKind::Model(_)
                | StmtKind::Binding { .. }
                | StmtKind::ValuePrototype { .. }
                | StmtKind::TypePrototype { .. }
        )
    });
    // `return test()` passes Unit or the entire Result to the normal script
    // exit handler. This also preserves failures inferred for private functions.
    let span = test.span.clone();
    let module = entry.program.module.as_deref().unwrap_or("__main__");
    let function = format!("{module}.{}", test.target);
    let call = Expr::new(
        ExprKind::Call {
            callee: Box::new(Expr::new(ExprKind::Name(function), span.clone())),
            arguments: vec![],
            type_arguments: vec![],
        },
        span.clone(),
    );
    entry
        .program
        .statements
        .push(Stmt::new(StmtKind::Return(Some(call)), span));
    // Check the new call, including its effect requirements. The proof inputs
    // are unchanged; do not write the synthetic script to the source cache.
    let program = pear_checker::check(entry, checked.program.modules.clone());
    if !program.is_ok() {
        return Err(program.diagnostics);
    }
    let harness = CheckResult {
        program,
        proofs: checked.proofs.clone(),
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    };
    pear_backend::run(&harness, &[], build)
}

pub(crate) fn run(paths: &[PathBuf], options: &Options, report: &mut Report) {
    let mut build = options.build.clone();
    build.target = Target::Jit;
    let mut results = vec![];
    let mut passed = 0;
    for path in paths {
        let checked = match discover(path, &options.check) {
            Ok(Some(checked)) => checked,
            Ok(None) => continue,
            Err(diagnostics) => {
                report.fail(diagnostics);
                continue;
            }
        };
        report.add_check(&checked);
        if !checked.is_ok() {
            report.exit_code = report.exit_code.max(1);
            continue;
        }
        for test in &checked.program.entry.program.annotations {
            if !pear_checker::is_test(test) {
                continue;
            }
            let description = test
                .arguments
                .first()
                .and_then(|arg| match &arg.value.kind {
                    ExprKind::Literal(Literal::String(text)) if !text.is_empty() => Some(text),
                    _ => None,
                });
            let output = match run_test(&checked, test, &build) {
                Ok(output) => output,
                Err(diagnostics) => {
                    report.fail(diagnostics);
                    continue;
                }
            };
            let ok = output.exit_code == 0;
            if ok {
                passed += 1;
            } else {
                report.exit_code = report.exit_code.max(4);
            }
            report.stdout.push_str(&output.stdout);
            report.stderr.push_str(&output.stderr);
            if !options.json {
                let status = if ok { "PASS" } else { "FAIL" };
                let name = description.unwrap_or(&test.target);
                report.stdout.push_str(&format!(
                    "{status} {}:{} {name}\n",
                    path.display(),
                    test.span.start.line
                ));
            }
            results.push(json!({
                "file": path, "line": test.span.start.line, "name": test.target,
                "description": description, "ok": ok, "exit_code": output.exit_code,
                "stdout": output.stdout, "stderr": output.stderr
            }));
        }
    }
    let total = results.len();
    let failed = total - passed;
    if total == 0 && report.exit_code == 0 {
        report.exit_code = 1;
        report.stderr.push_str(
            "No tests found. Import test from std.testing and mark a function with @test.\n",
        );
    }
    if !options.json {
        report
            .stdout
            .push_str(&format!("{passed} passed; {failed} failed\n"));
    }
    report.tests = Some(json!({
        "total": total, "passed": passed, "failed": failed, "results": results
    }));
}
