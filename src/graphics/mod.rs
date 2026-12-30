//! Inspect or project a bound draw without invoking a compute backend.
mod build;
pub use build::build_webgl;
mod choices;
mod math;
mod import;
pub(crate) use import::project as project_imports;
mod plan;
mod records;
use records::Data;
mod source;
use crate::ast::*;
use math::Shape;
use plan::{Plan, Rate, Value};
use source::Module;
use std::{collections::BTreeMap, path::Path, rc::Rc};
type Scope = BTreeMap<String, Data>;

pub fn is_webgl_build(args: &[String]) -> bool {
    let flags = args.split(|a| a == "--").next().unwrap_or_default();
    flags
        .windows(2)
        .any(|p| p[0] == "--target" && p[1] == "webgl2")
        && flags.iter().any(|a| a.ends_with(".abv"))
}

pub fn run(args: &[String]) -> Result<(), String> {
    let [mode, path, options @ ..] = args else {
        return Err("expected explain graphics <file.abv> --entry NAME and input bindings".into());
    };
    if mode != "graphics" || !path.ends_with(".abv") {
        return Err("expected explain graphics <file.abv>".into());
    }
    let source = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let report = explain(Path::new(path), &source, options).map_err(|e| format!("{path}: {e}"))?;
    print!("{report}");
    Ok(())
}

struct Bindings<'a> {
    entry: &'a str,
    rates: BTreeMap<&'a str, Rate>,
    profile: plan::Profile,
    reference: bool,
}

fn bindings(options: &[String]) -> Result<Bindings<'_>, String> {
    let mut entry = None;
    let mut profile = None;
    let mut reference = None;
    let mut rates = BTreeMap::new();
    for pair in options.chunks(2) {
        let [flag, value] = pair else {
            return Err(format!("missing value for {}", pair[0]));
        };
        let rate = match flag.as_str() {
            "--entry" if entry.is_none() => {
                entry = Some(value.as_str());
                continue;
            }
            "--target" if profile.is_none() => {
                profile = Some(plan::Profile::parse(value)?);
                continue;
            }
            "--graphics-opt" if reference.is_none() => {
                reference = Some(match value.as_str() {
                    "off" => true,
                    "on" => false,
                    _ => return Err("use --graphics-opt on or off".into()),
                });
                continue;
            }
            "--vertex" => Rate::Vertex,
            "--instance" => Rate::Instance,
            "--draw" => Rate::Draw,
            _ => return Err(format!("unknown or repeated graphics option {flag}")),
        };
        value.split(',').try_for_each(|name| {
            if name.is_empty() || rates.insert(name, rate).is_some() {
                return Err(format!("empty or duplicate binding {name}"));
            }
            Ok::<_, String>(())
        })?;
    }
    if reference.is_some() && profile != Some(plan::Profile::WebGl2) {
        return Err("--graphics-opt requires --target webgl2".into());
    }
    Ok(Bindings {
        entry: entry.ok_or("select a draw with --entry NAME")?,
        rates,
        profile: profile.unwrap_or(plan::Profile::Logical),
        reference: reference.unwrap_or(false),
    })
}

fn explain(path: &Path, source: &str, options: &[String]) -> Result<String, String> {
    let (entry, plan, result, profile) = lower(path, source, options)?;
    plan.report(entry, result, profile)
}

fn lower<'a>(
    path: &Path,
    source: &str,
    options: &'a [String],
) -> Result<(&'a str, Plan, Value, plan::Profile), String> {
    let Bindings {
        entry,
        rates,
        profile,
        reference,
    } = bindings(options)?;
    evaluate(path, source, entry, rates)
        .map(|(mut plan, result)| {
            plan.reference = reference;
            (entry, plan, result, profile)
        })
        .map_err(|e| format!("{} draw {entry}: {e}", profile.label()))
}

fn evaluate(
    path: &Path,
    source: &str,
    entry: &str,
    mut rates: BTreeMap<&str, Rate>,
) -> Result<(Plan, Value), String> {
    let mut module = Module::load(path, source)?;
    let function = module
        .functions
        .get(entry)
        .ok_or_else(|| format!("unknown graphics entry {entry}"))?;
    let mut plan = Plan::default();
    plan.source.digest = std::mem::take(&mut module.digest);
    plan.source.parameters = module.sites.remove(entry).unwrap_or_default();
    let mut args = vec![];
    for (name, ty) in &function.parameters {
        let rate = rates
            .remove(name.as_str())
            .ok_or_else(|| format!("missing binding for {entry}.{name}"))?;
        args.push(module.input(&mut plan, name, ty, rate)?);
    }
    if let Some(name) = rates.keys().next() {
        return Err(format!("unknown binding {name}"));
    }
    let result = Eval {
        module: &module,
        plan: &mut plan,
        stack: vec![],
        budget: 8192,
    }
    .call(function, &args, None)
    .map_err(|e| plan.diagnostic(e))?;
    Ok((plan, result.leaf()?))
}

struct Eval<'a> {
    module: &'a Module,
    plan: &'a mut Plan,
    stack: Vec<&'a Definition>,
    budget: usize,
}
impl<'a> Eval<'a> {
    fn call(
        &mut self,
        d: &'a Definition,
        args: &[Data],
        imported: Option<(&str, &Path)>,
    ) -> Result<Data, String> {
        let frame = match imported {
            Some((alias, path)) if alias != d.name => {
                format!("{alias} ({} in {})", d.name, path.display())
            }
            Some((_, path)) => format!("{} ({})", d.name, path.display()),
            None => d.name.clone(),
        };
        let parent = self.plan.origin.clone();
        let trace = match &parent {
            Some(prefix) => format!("{prefix} -> {frame}"),
            None => frame,
        };
        self.plan.origin = Some(Rc::from(trace));
        let result = if imported.is_some() && args.iter().any(|arg| matches!(arg, Data::Record(_)))
        {
            Err("records cannot cross graphics modules. Pass individual fields instead.".into())
        } else {
            self.evaluate_body(d, args).and_then(|value| match &value {
                Data::Record(_) if imported.is_some() => Err("records cannot cross graphics modules. Return a scalar, vector or matrix instead.".into()),
                _ => Ok(value),
            })
        };
        // Keep the deepest frame on failure. Evaluation always stops at the first error.
        if result.is_ok() {
            self.plan.origin = parent;
        }
        result.map_err(|reason| match d.span {
            Some(span) => format!(
                "{reason}\n  defn {} at {}:{}",
                d.name, span.line, span.column
            ),
            None => reason,
        })
    }

    fn evaluate_body(&mut self, d: &'a Definition, args: &[Data]) -> Result<Data, String> {
        if self.stack.len() >= 32 || self.stack.iter().any(|f| std::ptr::eq(*f, d)) {
            return Err(format!("recursive or too deep graphics call to {}", d.name));
        }
        if d.contract.explicit {
            return Err(format!(
                "expected plain unconstrained defn {}. Graphics cannot verify this contract. For draw-wide values, keep the checked call on the host and bind its result.",
                d.name
            ));
        }
        if d.variadic_param.is_some()
            || !d.type_params.is_empty()
            || !d.modifiers.is_empty()
            || d.derivation.is_some()
        {
            return Err(format!("expected plain unconstrained defn {}", d.name));
        }
        if d.parameters.len() != args.len() {
            return Err(format!(
                "wrong argument count for {}. Pass {} arguments, received {}.",
                d.name,
                d.parameters.len(),
                args.len()
            ));
        }
        let mut scope = Scope::new();
        for ((name, ty), v) in d.parameters.iter().zip(args) {
            self.bind(&mut scope, name, Some(ty), v.clone())?;
        }
        self.stack.push(d);
        let value = self.body(&d.body, &mut scope, false)?;
        self.stack.pop();
        match &d.output_type {
            None => Ok(value),
            Some(OutputType::Single(ty)) => {
                value
                    .check(self.module, ty)
                    .map_err(|e| format!("{} return: {e}", d.name))?;
                Ok(value)
            }
            _ => Err(format!("unsupported return type for {}", d.name)),
        }
    }

    // Switch lexical environments without resetting the draw's work or recursion budget.
    fn imported(
        &mut self,
        alias: &str,
        import: &'a source::Helper,
        args: &[Data],
    ) -> Result<Data, String> {
        let function = &import.module.functions[&import.name];
        let caller = std::mem::replace(&mut self.module, &import.module);
        let result = self.call(function, args, Some((alias, &import.path)));
        self.module = caller;
        result
    }

    fn bind(
        &self,
        scope: &mut Scope,
        name: &str,
        ty: Option<&Type>,
        v: Data,
    ) -> Result<(), String> {
        if let Some(t) = ty {
            v.check(self.module, t)
                .map_err(|e| format!("{name}: {e}"))?;
        }
        if scope.insert(name.into(), v).is_some() {
            return Err(format!("duplicate binding {name}"));
        }
        Ok(())
    }

    fn body(
        &mut self,
        body: &[Statement],
        scope: &mut Scope,
        nested: bool,
    ) -> Result<Data, String> {
        let [lets @ .., Statement::Term(Some(result))] = body else {
            return Err("expected a final term expression".into());
        };
        self.sequence(
            lets,
            result,
            scope,
            nested.then(std::collections::BTreeSet::new),
        )
    }

    fn sequence(
        &mut self,
        lets: &[Statement],
        result: &Expr,
        scope: &mut Scope,
        mut locals: Option<std::collections::BTreeSet<String>>,
    ) -> Result<Data, String> {
        for (index, stmt) in lets.iter().enumerate() {
            if let Statement::Guarded(test, taken) = stmt {
                let predicate = self.expr(test, scope)?.leaf()?;
                let mut local = scope.clone();
                return self.choice(
                    predicate,
                    |ev| ev.body(taken, &mut local, true),
                    |ev| ev.sequence(&lets[index + 1..], result, scope, locals),
                );
            }
            let Statement::Let {
                name,
                names,
                ty,
                expr: Some(expr),
                modifiers,
            } = stmt
            else {
                let operation = match stmt {
                    Statement::Assign(..) => "assignment",
                    Statement::Wait(..) => "wait",
                    Statement::Check(..) => "check",
                    Statement::Expression(Expr::Call(name, ..)) => name,
                    _ => "statement",
                };
                return Err(format!(
                    "{operation} is unsupported. Use pure let bindings and returning guards before term or move this work to the host."
                ));
            };
            if names.len() > 1 || !modifiers.is_empty() {
                return Err("expected a simple let binding".into());
            }
            let value = self
                .expr(expr, scope)
                .map_err(|e| format!("let {name}: {e}"))?;
            if locals
                .as_mut()
                .is_some_and(|seen| seen.insert(name.clone()))
            {
                scope.remove(name);
            }
            self.bind(scope, name, ty.as_ref(), value)?;
        }
        self.expr(result, scope)
    }

    fn expr(&mut self, e: &Expr, scope: &Scope) -> Result<Data, String> {
        self.budget = self
            .budget
            .checked_sub(1)
            .ok_or("graphics expression budget exceeded")?;
        match e {
            Expr::Bool(v) => self
                .plan
                .add(Shape::Bool, Rate::Constant, plan::Kind::Bool(*v), &[])
                .map(Data::Leaf),
            Expr::Match(subject, arms) => {
                let subject = self.expr(subject, scope)?.leaf()?;
                self.match_value(subject, arms, scope)
            }
            Expr::Identifier(n) => scope
                .get(n)
                .cloned()
                .ok_or_else(|| format!("unbound graphics value {n}")),
            Expr::Float(v) if (*v as f32).is_finite() => self
                .plan
                .add(
                    Shape::Float,
                    Rate::Constant,
                    plan::Kind::Float(*v as f32),
                    &[],
                )
                .map(Data::Leaf),
            Expr::Decimal(v) => self
                .plan
                .add(Shape::Int, Rate::Constant, plan::Kind::Int(*v), &[])
                .map(Data::Leaf),
            Expr::Field(base, key) => self.expr(base, scope)?.field(key),
            Expr::StructLiteral {
                type_name,
                fields,
                specs,
            } if specs.is_empty() => {
                let mut data = BTreeMap::new();
                for (name, expr) in fields {
                    if data.insert(name.clone(), self.expr(expr, scope)?).is_some() {
                        return Err(format!("duplicate field {type_name}.{name}"));
                    }
                }
                self.module.record(type_name, data)
            }
            Expr::BinaryOp(op, l, r) => {
                let a = self.expr(l, scope)?.leaf()?;
                let b = self.expr(r, scope)?.leaf()?;

                let shape = a.shape.binary(*op, b.shape)?;
                self.plan
                    .pure(shape, plan::Kind::Binary(*op), &[a, b])
                    .map(Data::Leaf)
            }
            Expr::Call(name, args, _) if !scope.contains_key(name) => {
                let values = args
                    .iter()
                    .map(|a| self.expr(a, scope))
                    .collect::<Result<Vec<_>, _>>()?;
                if let Some(d) = self.module.functions.get(name) {
                    return self.call(d, &values, None);
                }
                if let Some(import) = self.module.helpers.get(name) {
                    return self.imported(name, import, &values);
                }
                let id = self.module.primitives.get(name).ok_or_else(|| {
                    if name.ends_with('#') {
                        format!("intrinsic {name} has no graphics binding. Use a supported graphics wrapper. For draw-wide values, compute on the host and bind the result.")
                    } else {
                        format!("unknown graphics function {name}. Import a compatible defn in the file that calls it.")
                    }
                })?;
                if let ("Raster#", [clip, payload]) = (id.as_str(), values.as_slice()) {
                    let clip = clip.leaf()?;
                    return payload.map("payload", &mut |path, v| {
                        self.plan
                            .raster(clip, v, path)
                            .map_err(|e| format!("{name} (Raster#) {path}: {e}"))
                    });
                }
                let leaves = values
                    .iter()
                    .map(Data::leaf)
                    .collect::<Result<Vec<_>, _>>()?;
                self.plan
                    .primitive(id, &leaves)
                    .map(Data::Leaf)
                    .map_err(|e| format!("{name} ({id}): {e}"))
            }
            _ => Err(format!("unsupported graphics expression {e}")),
        }
    }
}

// Without a draw, parameters have no frequency constraint yet. Check every
// definition's shape and explicit crossings. Only a bound plan can validate
// vertex-to-fragment transfers and require a live attachment.
pub(crate) fn check_module(path: &str, source: &str) -> Result<bool, String> {
    if std::path::Path::new(path).ends_with("lib/std/graphics.bv") {
        source::check_library(source)?;
        return Ok(true);
    }
    if !path.ends_with(".abv") || !source::uses_graphics(source) {
        return Ok(false);
    }
    check_definitions(path, source).map_err(|e| format!("graphics check (unbound) {path}: {e}"))?;
    Ok(true)
}

fn check_definitions(path: &str, source: &str) -> Result<(), String> {
    let module = Module::load(Path::new(path), source)?;
    for d in module.functions.values() {
        let mut plan = Plan::default();
        let args = d
            .parameters
            .iter()
            .map(|(name, ty)| module.input(&mut plan, name, ty, Rate::Draw))
            .collect::<Result<Vec<_>, _>>()?;
        Eval {
            module: &module,
            plan: &mut plan,
            stack: vec![],
            budget: 8192,
        }
        .call(d, &args, None)
        .map_err(|e| plan.diagnostic(e))?;
    }
    Ok(())
}
