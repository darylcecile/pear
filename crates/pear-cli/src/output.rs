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

    pub fn write(self, json_output: bool, stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
        let output = if json_output {
            let result = json!({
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
