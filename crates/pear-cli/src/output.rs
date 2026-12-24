use pear_core::{
    Diagnostic, SourceFile,
    contracts::{CheckResult, ProofResult, ProofStatus},
};
use serde_json::{Value, json};
use std::{fs, io::Write};

#[derive(Default)]
pub(crate) struct Report {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub files: Vec<Value>,
    pub artifact: Option<Value>,
    pub execution: Option<Value>,
    pub tests: Option<Value>,
    expansions: Option<Vec<Value>>,
    diagnostics: Vec<Diagnostic>,
    proofs: Vec<ProofResult>,
    reused: Vec<String>,
    repeated: Vec<String>,
}

impl Report {
    pub fn fail(&mut self, diagnostics: Vec<Diagnostic>) {
        let code = if diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.starts_with("P5"))
        {
            3
        } else {
            1
        };
        self.exit_code = self.exit_code.max(code);
        self.diagnostics.extend(diagnostics);
    }

    pub fn add_check(&mut self, result: &CheckResult) {
        self.diagnostics
            .extend(result.program.diagnostics.iter().cloned());
        self.diagnostics.extend(result.diagnostics.iter().cloned());
        self.proofs.extend(result.proofs.iter().cloned());
        self.reused.extend(result.reused.iter().cloned());
        self.repeated.extend(result.repeated.iter().cloned());
        self.files
            .push(json!({"file": result.program.entry.source.path, "ok": result.is_ok()}));
    }

    pub fn add_expansions(&mut self, result: &CheckResult) {
        let expansions = self.expansions.get_or_insert_default();
        for unit in std::iter::once(&result.program.entry).chain(result.program.modules.values()) {
            for site in &unit.program.annotations {
                let Some(expansion) = &site.expansion else {
                    continue;
                };
                let target = match &site.owner {
                    Some(owner) => format!("{owner}.{}", site.target),
                    None => site.target.clone(),
                };
                let source = if expansion.source.is_empty() {
                    String::new()
                } else {
                    let generated = SourceFile::new(&site.span.file, &expansion.source);
                    match pear_parser::format(&generated) {
                        Ok(source) => source,
                        Err(errors) => return self.fail(errors),
                    }
                };
                self.stdout.push_str(&format!(
                    "// {}:{} @{} on {target}\n",
                    site.span.file, site.span.start.line, site.name
                ));
                if !source.is_empty() {
                    self.stdout.push_str(source.trim_end());
                    self.stdout.push('\n');
                }
                let arguments: Vec<_> = site
                    .arguments
                    .iter()
                    .map(|arg| {
                        let span = &arg.value.span;
                        &unit.source.text[span.start.offset..span.end.offset]
                    })
                    .collect();
                expansions.push(json!({
                    "annotation": site.name, "target": target, "kind": site.kind,
                    "arguments": arguments, "file": site.span.file, "range": site.span.range(),
                    "definition": { "name": expansion.qualified_name, "file": expansion.definition.file, "range": expansion.definition.range() },
                    "names": expansion.names, "source": source,
                }));
            }
        }
    }

    pub fn write(self, json_output: bool, stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
        let output = if json_output {
            let mut result = json!({
                "ok": self.exit_code == 0,
                "exit_code": self.exit_code,
                "diagnostics": self.diagnostics.iter().map(Diagnostic::to_json).collect::<Vec<_>>(),
                "proofs": self.proofs,
                "reused": self.reused,
                "repeated": self.repeated,
                "files": self.files,
                "stdout": self.stdout,
                "stderr": self.stderr,
                "artifact": self.artifact,
                "execution": self.execution
            });
            if let Some(tests) = self.tests {
                result["tests"] = tests;
            }
            if let Some(expansions) = self.expansions {
                result["expansions"] = expansions.into();
            }
            writeln!(stdout, "{result}")
        } else {
            let mut messages = self.stderr;
            for diagnostic in &self.diagnostics {
                let source = fs::read_to_string(&diagnostic.span.file)
                    .ok()
                    .map(|text| SourceFile::new(&diagnostic.span.file, text));
                messages.push_str(&diagnostic.render(source.as_ref()));
                messages.push('\n');
            }
            for proof in &self.proofs {
                let status = match proof.status {
                    ProofStatus::Proved => "proved",
                    ProofStatus::Violation => "violation",
                    ProofStatus::Incomplete => "incomplete",
                };
                messages.push_str(&format!(
                    "{}: {status}, {} states\n",
                    proof.name, proof.states
                ));
                for (stage, count) in &proof.reachable {
                    if *count == 0 {
                        messages.push_str(&format!("0 {stage} (unreachable)\n"));
                    }
                }
                if !proof.trace.is_empty() {
                    messages.push_str(&format!("{}\n", proof.trace.join(" → ")));
                }
                if !proof.reason.is_empty() {
                    messages.push_str(&format!("{}\n", proof.reason));
                }
            }
            stdout
                .write_all(self.stdout.as_bytes())
                .and_then(|()| stderr.write_all(messages.as_bytes()))
        };
        if output.is_ok() { self.exit_code } else { 3 }
    }
}

pub(crate) fn usage_error(
    message: &str,
    json_output: bool,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    let output = if json_output {
        writeln!(
            stdout,
            "{}",
            json!({
                "ok": false, "exit_code": 2, "error": message,
                "diagnostics": [], "proofs": [], "reused": [], "repeated": []
            })
        )
    } else {
        writeln!(stderr, "pear: {message}")
    };
    if output.is_ok() { 2 } else { 3 }
}
