use crate::*;
use pear_core::SourceFile;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn load_modules(
    entry: &ModuleUnit,
    search_paths: &[PathBuf],
) -> Result<BTreeMap<String, ModuleUnit>, Vec<Diagnostic>> {
    let mut roots = vec![];
    if let Some(parent) = Path::new(&entry.source.path).parent() {
        roots.push(parent.to_owned());
    }
    roots.extend_from_slice(search_paths);
    let mut modules = BTreeMap::new();
    let mut pending = imports(&entry.program);
    let mut seen = BTreeSet::from([module_name(entry)]);
    let mut diagnostics = vec![];
    let builtins = pear_runtime::signatures();
    let effects = pear_runtime::effects();
    while let Some((name, span)) = pending.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        if name
            .split('.')
            .any(|part| part.is_empty() || !part.chars().all(|c| c.is_alphanumeric() || c == '_'))
        {
            diagnostics.push(Diagnostic::error("P110", "Invalid module path.", span));
            continue;
        }
        if name.starts_with("std.")
            && (builtins
                .keys()
                .any(|key| key.starts_with(&format!("{name}.")))
                || effects
                    .keys()
                    .any(|key| key.starts_with(&format!("{name}."))))
        {
            continue;
        }
        let relative = format!("{}.pr", name.replace('.', "/"));
        let file = roots
            .iter()
            .map(|root| root.join(&relative))
            .find(|file| file.is_file());
        let Some(file) = file else {
            diagnostics.push(Diagnostic::error(
                "P110",
                format!("Cannot find module `{name}` in the module search paths."),
                span,
            ));
            continue;
        };
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) => {
                diagnostics.push(Diagnostic::error(
                    "P110",
                    format!("Cannot read module `{name}`: {error}"),
                    span,
                ));
                continue;
            }
        };
        let source = SourceFile::new(file.to_string_lossy(), text);
        match pear_parser::parse(&source) {
            Ok(program) => {
                if program.module.as_deref() != Some(&name) {
                    diagnostics.push(Diagnostic::error(
                        "P110",
                        format!("Module `{name}` must declare `module {name}`."),
                        program.span.clone(),
                    ));
                }
                pending.extend(imports(&program));
                modules.insert(name, ModuleUnit { source, program });
            }
            Err(errors) => diagnostics.extend(errors),
        }
    }
    if diagnostics.is_empty() {
        Ok(modules)
    } else {
        Err(diagnostics)
    }
}

fn imports(program: &Program) -> Vec<(String, Span)> {
    program
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StmtKind::Import(import) => Some((import.module.clone(), statement.span.clone())),
            _ => None,
        })
        .collect()
}
