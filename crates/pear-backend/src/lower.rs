mod analysis;
mod boundary;
mod emit;
mod facts;
mod reach;

#[cfg(test)]
#[path = "../tests/support/lookup.rs"]
mod lookup_tests;

use crate::{Result, error};
use pear_core::{ast::*, contracts::CheckedProgram};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn quoted(text: &str) -> String {
    let mut result = String::from("\"");
    for byte in text.bytes() {
        match byte {
            b'"' => result.push_str("\\\""),
            b'\\' => result.push_str("\\\\"),
            32..=126 => result.push(byte as char),
            _ => result.push_str(&format!("\\{byte:03o}")),
        }
    }
    result.push('"');
    result
}

pub(crate) fn symbol(name: &str) -> String {
    let mut result = String::from("pear_fn_");
    for byte in name.bytes() {
        result.push_str(&format!("{byte:02x}"));
    }
    result
}

pub(crate) fn finish_source() -> &'static str {
    "int pear_finish(PearContext *ctx,PearValue *out,int *failed){\
     int reported=pear_tag(out)==PEAR_RESULT&&!pear_result_is_ok(ctx,out);\
     int status=reported;\
     if(reported)pear_report_error(ctx,pear_result_value(ctx,out));\
     pear_drop(ctx,out);pear_record_end(ctx);\
     if(pear_context_failed(ctx)){const char *m=pear_context_error(ctx);\
       if(!reported||strcmp(m,\"task cancelled\")){\
         PearValue *e=pear_string(m,strlen(m));pear_report_error(ctx,e);pear_drop(ctx,e);\
       }status=1;\
     }\
     if(failed)*failed=status;\
     if(!status)status=pear_exit_code(ctx);\
     pear_context_free(ctx);return status;}\n"
}

#[derive(Clone)]
enum Body {
    Function(FunctionDecl),
    Script(Block, Vec<String>),
    Constructor(ClassDecl),
    Refinement(Expr),
    State(StateDecl),
    Event(StateDecl, String),
    Effect(String, pear_core::types::Type),
    Primitive(String),
}

#[derive(Clone)]
struct Definition {
    name: String,
    module: String,
    parameters: Vec<Parameter>,
    fields: Vec<String>,
    body: Body,
}

pub(crate) struct Function {
    pub name: String,
    pub symbol: String,
    pub modes: String,
    pub source: String,
}

pub(crate) struct Lowered {
    pub functions: BTreeMap<String, Function>,
    pub dependencies: BTreeMap<String, String>,
}

impl Lowered {
    pub fn registrations(&self, lazy: bool) -> String {
        let mut source = String::new();
        for function in self.functions.values() {
            source.push_str(&format!(
                "pear_register(ctx, {}, {}, {});\n",
                quoted(&function.name),
                if lazy { "NULL" } else { &function.symbol },
                quoted(&function.modes)
            ));
        }
        source
    }

    pub fn native_source(&self) -> String {
        let mut source = String::from("#include \"pear_runtime.h\"\n#include <stdio.h>\n");
        for function in self.functions.values() {
            source.push_str(&function.source);
        }
        source.push_str(&self.entry_source());
        source
    }

    pub fn entry_source(&self) -> String {
        let mut source =
            String::from("#include \"pear_runtime.h\"\n#include <stdio.h>\n#include <string.h>\n");
        for function in self.functions.values() {
            source.push_str(&format!(
                "PearValue *{}(PearContext*,size_t,PearValue *const*);\n",
                function.symbol
            ));
        }
        source.push_str(finish_source());
        source.push_str(
            "int main(int argc,char **argv) {\n\
             PearContext *ctx=pear_context_new_with_args(argc>1?argc-1:0,argc>1?(const char *const *)(argv+1):NULL);\n\
             if(!ctx){fputs(\"cannot allocate runtime context\\n\",stderr);return 1;}\n\
             if(pear_context_failed(ctx))return pear_finish(ctx,NULL,NULL);\n",
        );
        source.push_str(&self.registrations(false));
        source.push_str(
            "PearValue *out=pear_call(ctx,\"__pear_entry\",0,NULL);\nreturn pear_finish(ctx,out,NULL);\n}\n",
        );
        source
    }
}

struct Catalog<'a> {
    checked: &'a CheckedProgram,
    definitions: BTreeMap<String, Definition>,
    layouts: BTreeMap<String, facts::Layout>,
    globals: BTreeSet<String>,
    mutable_globals: bool,
    effects: BTreeSet<String>,
}

fn parameter(name: &str, mode: Ownership) -> Parameter {
    Parameter {
        name: name.into(),
        mode,
        annotation: None,
        default: None,
        span: Default::default(),
    }
}

fn pattern_names(pattern: &Pattern, names: &mut Vec<String>) {
    match &pattern.kind {
        PatternKind::Name(name) => names.push(name.clone()),
        PatternKind::Tuple(patterns)
        | PatternKind::Variant {
            arguments: patterns,
            ..
        } => {
            for pattern in patterns {
                pattern_names(pattern, names);
            }
        }
        _ => {}
    }
}

impl Catalog<'_> {
    fn effect_operation(&self, name: &str) -> Option<(String, String)> {
        if self.definitions.contains_key(name) {
            return None;
        }
        let (effect, operation) = name.rsplit_once('.')?;
        if self.effects.contains(effect)
            || self
                .checked
                .functions
                .get(name)
                .is_some_and(|signature| signature.uses.contains(effect))
        {
            Some((effect.into(), operation.into()))
        } else {
            None
        }
    }

    fn insert(
        &mut self,
        module: &str,
        name: String,
        fields: Vec<String>,
        body: Body,
        parameters: Vec<Parameter>,
    ) {
        self.definitions.insert(
            name.clone(),
            Definition {
                name,
                module: module.into(),
                parameters,
                fields,
                body,
            },
        );
    }

    fn declarations(&mut self, module: &str, statements: &[Stmt]) -> Result<()> {
        for statement in statements {
            match &statement.kind {
                StmtKind::Function(function) => {
                    self.insert(
                        module,
                        format!("{module}.{}", function.name),
                        vec![],
                        Body::Function(function.clone()),
                        function.parameters.clone(),
                    );
                }
                StmtKind::Class(class) => {
                    let name = format!("{module}.{}", class.name);
                    let mut fields: Vec<String> = class
                        .fields
                        .iter()
                        .map(|field| field.name.clone())
                        .collect();
                    let parameters = class
                        .constructor
                        .as_ref()
                        .map(|c| c.parameters.clone())
                        .unwrap_or_default();
                    for parameter in &parameters {
                        if !fields.contains(&parameter.name) {
                            fields.push(parameter.name.clone());
                        }
                    }
                    self.insert(
                        module,
                        name.clone(),
                        fields.clone(),
                        Body::Constructor(class.clone()),
                        parameters,
                    );
                    if let Some(layout) = self.record_layout(&name, class, &fields) {
                        self.layouts.insert(name.clone(), layout);
                    }
                    for method in class.methods.iter().chain(class.destructor.iter()) {
                        let mut parameters = vec![parameter("self", Ownership::Ref)];
                        parameters.extend(method.parameters.clone());
                        let method_name = if class.destructor.as_ref() == Some(method) {
                            "destruct"
                        } else {
                            &method.name
                        };
                        self.insert(
                            module,
                            format!("{name}.{method_name}"),
                            fields.clone(),
                            Body::Function(method.clone()),
                            parameters,
                        );
                    }
                }
                StmtKind::TypePrototype {
                    target: _, methods, ..
                } => {
                    let target = self
                        .checked
                        .symbols
                        .get(&statement.id)
                        .cloned()
                        .ok_or_else(|| {
                            error("checked type prototype has no canonical target symbol")
                        })?;
                    for method in methods {
                        let mut parameters = vec![parameter("self", Ownership::Ref)];
                        parameters.extend(method.parameters.clone());
                        let name = format!("{target}.{}", method.name);
                        let fields = self
                            .checked
                            .fields
                            .get(&target)
                            .map(|fields| fields.keys().cloned().collect())
                            .unwrap_or_default();
                        self.insert(
                            module,
                            name,
                            fields,
                            Body::Function(method.clone()),
                            parameters,
                        );
                    }
                }
                StmtKind::Type(declaration) => {
                    if let Some(predicate) = &declaration.target.refinement {
                        self.insert(
                            module,
                            format!("{module}.{}.check", declaration.name),
                            vec![],
                            Body::Refinement((**predicate).clone()),
                            vec![parameter("self", Ownership::Ref)],
                        );
                    }
                }
                StmtKind::State(state) => {
                    let name = format!("{module}.{}", state.name);
                    self.insert(
                        module,
                        name.clone(),
                        vec![],
                        Body::State(state.clone()),
                        vec![],
                    );
                    let events: BTreeSet<_> =
                        state.transitions.iter().map(|t| t.event.clone()).collect();
                    for event in events {
                        let transition =
                            state.transitions.iter().find(|t| t.event == event).unwrap();
                        let mut parameters = vec![parameter("self", Ownership::Take)];
                        parameters.extend(transition.parameters.clone());
                        self.insert(
                            module,
                            format!("{name}.{event}"),
                            vec![],
                            Body::Event(state.clone(), event),
                            parameters,
                        );
                    }
                }
                StmtKind::Effect(effect) => {
                    self.effects.insert(format!("{module}.{}", effect.name));
                }
                StmtKind::Binding {
                    pattern, mutable, ..
                } => {
                    self.mutable_globals |= mutable;
                    let mut names = vec![];
                    pattern_names(pattern, &mut names);
                    self.globals
                        .extend(names.into_iter().map(|name| format!("{module}.{name}")));
                }
                StmtKind::ValuePrototype { name, .. } => {
                    self.globals.insert(format!("{module}.{name}"));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// `lazy` makes direct calls resolve their target when they first run.
pub(crate) fn lower(checked: &CheckedProgram, lazy: bool) -> Result<Lowered> {
    let mut catalog = Catalog {
        checked,
        definitions: BTreeMap::new(),
        layouts: BTreeMap::new(),
        globals: BTreeSet::new(),
        mutable_globals: false,
        effects: BTreeSet::new(),
    };
    for (name, unit) in &checked.modules {
        catalog.declarations(name, &unit.program.statements)?;
    }
    let entry_module = checked
        .entry
        .program
        .module
        .as_deref()
        .unwrap_or("__main__");
    catalog.declarations(entry_module, &checked.entry.program.statements)?;
    for (name, unit) in &checked.modules {
        if unit.program.statements.iter().all(|statement| {
            matches!(
                statement.kind,
                StmtKind::Import(_)
                    | StmtKind::Function(_)
                    | StmtKind::Class(_)
                    | StmtKind::Type(_)
                    | StmtKind::TypePrototype { .. }
                    | StmtKind::State(_)
                    | StmtKind::Effect(_)
                    | StmtKind::Model(_)
            )
        }) {
            continue;
        }
        catalog.insert(
            name,
            format!("{name}.__init"),
            vec![],
            Body::Script(
                Block {
                    statements: unit.program.statements.clone(),
                    span: unit.program.span.clone(),
                },
                vec![],
            ),
            vec![],
        );
    }
    fn order(
        name: &str,
        checked: &CheckedProgram,
        visiting: &mut BTreeSet<String>,
        ordered: &mut Vec<String>,
    ) {
        if !visiting.insert(name.into()) {
            return;
        }
        if let Some(unit) = checked.modules.get(name) {
            for statement in &unit.program.statements {
                if let StmtKind::Import(import) = &statement.kind {
                    order(&import.module, checked, visiting, ordered);
                }
            }
            ordered.push(format!("{name}.__init"));
        }
    }
    let mut ordered = vec![];
    let mut visiting = BTreeSet::new();
    for name in checked.modules.keys() {
        order(name, checked, &mut visiting, &mut ordered);
    }
    ordered.retain(|name| catalog.definitions.contains_key(name));
    catalog.insert(
        entry_module,
        "__pear_entry".into(),
        vec![],
        Body::Script(
            Block {
                statements: checked.entry.program.statements.clone(),
                span: checked.entry.program.span.clone(),
            },
            ordered,
        ),
        vec![],
    );
    let mut functions = BTreeMap::new();
    loop {
        let pending = catalog
            .definitions
            .values()
            .find(|definition| !functions.contains_key(&definition.name))
            .cloned();
        let Some(definition) = pending else {
            break;
        };
        let function = emit::emit(&mut catalog, &definition, lazy)?;
        functions.insert(definition.name, function);
    }
    Ok(Lowered {
        functions,
        dependencies: pear_verifier::IncrementalCache::fingerprints(checked),
    })
}
