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
    let mut pending = imports(entry);
    pending.push(("std.prelude".into(), entry.program.span.clone(), false));
    let mut seen = BTreeSet::from([module_name(entry)]);
    let mut diagnostics = vec![];
    while let Some((name, span, internal)) = pending.pop() {
        if name
            .split('.')
            .any(|part| part.is_empty() || !part.chars().all(|c| c.is_alphanumeric() || c == '_'))
        {
            diagnostics.push(Diagnostic::error("P110", "Invalid module path.", span));
            continue;
        }
        if name == "pear.runtime" || name.starts_with("pear.runtime.") {
            if !internal {
                diagnostics.push(Diagnostic::error(
                    "P111",
                    "Runtime primitives are private to the bundled standard library.",
                    span,
                ));
            }
            continue;
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(unit) = standard_module(&name) {
            pending.extend(imports(&unit));
            modules.insert(name, unit);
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
                let unit = ModuleUnit { source, program };
                pending.extend(imports(&unit));
                modules.insert(name, unit);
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

fn imports(unit: &ModuleUnit) -> Vec<(String, Span, bool)> {
    unit.program
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StmtKind::Import(import) => Some((
                import.module.clone(),
                statement.span.clone(),
                import.runtime_binding && trusted_standard(unit),
            )),
            _ => None,
        })
        .collect()
}

fn standard_path(name: &str) -> String {
    if name == "std.prelude" {
        "stdlib/prelude.pr".into()
    } else {
        format!("stdlib/{}.pr", name.replace('.', "/"))
    }
}

/// Names of the bundled standard modules, for editor import completion.
pub fn standard_module_names() -> Vec<&'static str> {
    pear_runtime::standard_sources()
        .iter()
        .map(|(name, _)| *name)
        .collect()
}

/// Load the same embedded public source for the checker and editor.
pub fn standard_module(name: &str) -> Option<ModuleUnit> {
    let (_, text) = pear_runtime::standard_sources()
        .iter()
        .find(|(module, _)| *module == name)?;
    let source = SourceFile::new(standard_path(name), *text);
    let program = pear_parser::parse(&source).expect("bundled standard source must parse");
    Some(ModuleUnit { source, program })
}

pub(crate) fn trusted_standard(unit: &ModuleUnit) -> bool {
    pear_runtime::standard_sources().iter().any(|(name, text)| {
        unit.program.module.as_deref() == Some(*name)
            && unit.source.path == standard_path(name)
            && unit.source.text == *text
    })
}

/// Direct checker clients receive the same prelude and standard dependencies as
/// filesystem clients. User dependencies still come from the supplied module map.
pub(crate) fn complete_standard_modules(
    entry: &ModuleUnit,
    modules: &mut BTreeMap<String, ModuleUnit>,
) {
    let mut pending = imports(entry);
    pending.extend(modules.values().flat_map(imports));
    pending.push(("std.prelude".into(), entry.program.span.clone(), false));
    while let Some((name, _, _)) = pending.pop() {
        if !modules.contains_key(&name)
            && name != module_name(entry)
            && let Some(unit) = standard_module(&name)
        {
            pending.extend(imports(&unit));
            modules.insert(name, unit);
        }
    }
}
