//! Inspect or project a bound, straight-line draw without invoking a compute backend.
mod build;
pub use build::build_webgl;
mod math;
mod plan;
mod records;
use records::Data;
mod source;
use crate::ast::*;
use math::Shape;
use plan::{Plan, Rate, Value};
use source::Module;
use std::collections::BTreeMap;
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
    let report = explain(&source, options).map_err(|e| format!("{path}: {e}"))?;
    print!("{report}");
    Ok(())
}

fn bindings(options: &[String]) -> Result<(&str, BTreeMap<&str, Rate>, plan::Profile), String> {
    let mut entry = None;
    let mut profile = None;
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
    Ok((
        entry.ok_or("select a draw with --entry NAME")?,
        rates,
        profile.unwrap_or(plan::Profile::Logical),
    ))
}

fn explain(source: &str, options: &[String]) -> Result<String, String> {
    let (entry, plan, result, profile) = lower(source, options)?;
    plan.report(entry, result, profile)
}

fn lower<'a>(
    source: &str,
    options: &'a [String],
) -> Result<(&'a str, Plan, Value, plan::Profile), String> {
    let (entry, mut rates, profile) = bindings(options)?;
    let module = Module::load(source)?;
    let function = module
        .functions
        .get(entry)
        .ok_or_else(|| format!("unknown graphics entry {entry}"))?;
    let mut plan = Plan::default();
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
    .call(function, &args)?;
    Ok((entry, plan, result.leaf()?, profile))
}

struct Eval<'a> {
    module: &'a Module,
    plan: &'a mut Plan,
    stack: Vec<String>,
    budget: usize,
}
impl Eval<'_> {
    fn call(&mut self, d: &Definition, args: &[Data]) -> Result<Data, String> {
        if self.stack.len() >= 32 || self.stack.contains(&d.name) {
            return Err(format!("recursive or too deep graphics call to {}", d.name));
        }
        if d.contract.explicit
            || d.variadic_param.is_some()
            || !d.type_params.is_empty()
            || !d.modifiers.is_empty()
            || d.derivation.is_some()
        {
            return Err(format!("expected plain unconstrained defn {}", d.name));
        }
        if d.parameters.len() != args.len() {
            return Err(format!("wrong argument count for {}", d.name));
        }
        let mut scope = Scope::new();
        for ((name, ty), v) in d.parameters.iter().zip(args) {
            self.bind(&mut scope, name, Some(ty), v.clone())?;
        }
        self.stack.push(d.name.clone());
        let value = self
            .body(&d.body, &mut scope)
            .map_err(|e| format!("{}: {e}", d.name))?;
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

    fn body(&mut self, body: &[Statement], scope: &mut Scope) -> Result<Data, String> {
        let [lets @ .., Statement::Term(Some(result))] = body else {
            return Err("expected a final term expression".into());
        };
        for stmt in lets {
            let Statement::Let {
                name,
                names,
                ty,
                expr: Some(expr),
                modifiers,
            } = stmt
            else {
                return Err("only pure let bindings before term are supported".into());
            };
            if names.len() > 1 || !modifiers.is_empty() {
                return Err("expected a simple let binding".into());
            }
            let value = self
                .expr(expr, scope)
                .map_err(|e| format!("let {name}: {e}"))?;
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
                    return self.call(d, &values);
                }
                let id = self.module.primitives.get(name).ok_or_else(|| {
                    format!(
                        "unknown graphics function {name}, import the intended operation explicitly"
                    )
                })?;
                if let ("Raster#", [clip, payload]) = (id.as_str(), values.as_slice()) {
                    let clip = clip.leaf()?;
                    return payload.map("payload", &mut |path, v| {
                        self.plan
                            .raster(clip, v, path)
                            .map_err(|e| format!("{path}: {e}"))
                    });
                }
                let leaves = values
                    .iter()
                    .map(Data::leaf)
                    .collect::<Result<Vec<_>, _>>()?;
                self.plan.primitive(id, &leaves).map(Data::Leaf)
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
    let module = Module::load(source)?;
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
        .call(d, &args)?;
    }
    Ok(true)
}
