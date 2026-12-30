//! Resolve selected pure helpers in their own modules. Read the actual standard
//! declarations so aliases preserve both primitive identity and shape metadata.
use super::*;
use crate::{lexer, parser::Parser, type_universe::TypeUniverse};
use plan::host::{Position, digest};
use std::{path::PathBuf, rc::Rc};

pub(super) struct Helper {
    pub module: Rc<Module>,
    pub name: String,
    pub path: PathBuf,
}

// Cache by canonical path so aliases and diamonds cannot expand a module tree exponentially.
#[derive(Default)]
struct Imports {
    active: Vec<PathBuf>,
    loaded: BTreeMap<PathBuf, Rc<Module>>,
}

impl Imports {
    fn resolve(&mut self, parent: &Path, relative: &str) -> Result<(PathBuf, Rc<Module>), String> {
        let path = parent
            .with_file_name(relative)
            .canonicalize()
            .map_err(|e| format!("graphics import {relative}: {e}"))?;
        if path.extension().is_none_or(|ext| ext != "bv") || !path.is_file() {
            return Err(format!("expected a regular .bv helper file: {relative}"));
        }
        if let Some(module) = self.loaded.get(&path) {
            return Ok((path, module.clone()));
        }
        if self.active.contains(&path) {
            return Err(format!("cyclic graphics import {}", path.display()));
        }
        if self.active.len() >= 16 || self.active.len() + self.loaded.len() >= 64 {
            return Err("graphics import limit exceeded (16 levels, 64 modules)".into());
        }
        let source = std::fs::read_to_string(&path).map_err(|e| format!("{relative}: {e}"))?;
        self.active.push(path.clone());
        let module = Module::parse(&path, &source, self).map_err(|e| format!("{relative}: {e}"))?;
        self.active.pop();
        let module = Rc::new(module);
        self.loaded.insert(path.clone(), module.clone());
        Ok((path, module))
    }
}

fn parse(source: &str) -> Result<Vec<TopLevel>, String> {
    parse_items(source, None)
}

type Sites = BTreeMap<String, BTreeMap<String, Position>>;

// Retain the source token for each parameter, including contextual names
// and unused parameters with an implicit Int type.
fn identifier(parser: &Parser<'_>, token: &lexer::Token) -> Option<String> {
    match token {
        lexer::Token::Identifier(name) => Some(name.clone()),
        _ => parser.keyword_as_identifier(token),
    }
}

fn parameter_sites(parser: &Parser<'_>, sites: &mut Sites) {
    use lexer::Token::{Colon, Comma, Defn, LBrace, LParen, RParen};
    let mut current = None;
    for triple in parser.tokens.windows(3) {
        match triple {
            [(Defn, _), (name, _), _] if current.is_none() => current = identifier(parser, name),
            [(LBrace, _), ..] => current = None,
            [
                (LParen | Comma, _),
                (token, at),
                (Colon | Comma | RParen, _),
            ] => {
                let Some(name) = &current else { continue };
                let Some(field) = identifier(parser, token) else {
                    continue;
                };
                let s = parser.make_span(at.clone());
                let position = Position {
                    line: s.line,
                    column: s.column,
                };
                sites
                    .entry(name.clone())
                    .or_default()
                    .insert(field, position);
            }
            _ => {}
        }
    }
}

fn parse_items(source: &str, parameters: Option<&mut Sites>) -> Result<Vec<TopLevel>, String> {
    let mut parser = Parser::new(lexer::tokenize(source)?, source);
    let mut items = parser.parse_program().map_err(|e| e.to_string())?;
    // The general AST leaves defn spans empty. In the graphics module
    // grammar each definition has a unique token pair. Use the same token
    // stream to retain the declaration site without changing native ASTs.
    let sites: BTreeMap<_, _> = parser
        .tokens
        .windows(2)
        .filter_map(|pair| {
            let [(lexer::Token::Defn, span), (name, _)] = pair else {
                return None;
            };
            Some((identifier(&parser, name)?, span))
        })
        .collect();
    if let Some(map) = parameters {
        parameter_sites(&parser, map);
    }
    for item in &mut items {
        if let TopLevel::Definition(d) = item
            && let Some(span) = sites.get(&d.name)
        {
            d.span = Some(parser.make_span((*span).clone()));
        }
    }
    Ok(items)
}

pub(super) struct Module {
    pub records: BTreeMap<String, StructDef>,
    pub functions: BTreeMap<String, Definition>,
    pub primitives: BTreeMap<String, String>,
    pub helpers: BTreeMap<String, Helper>,
    universe: TypeUniverse,
    pub sites: Sites,
    pub digest: String,
    dependencies: BTreeMap<String, String>,
}

impl Module {
    pub fn load(path: &Path, source: &str) -> Result<Self, String> {
        Self::parse(path, source, &mut Imports::default())
    }

    fn parse(path: &Path, source: &str, imports: &mut Imports) -> Result<Self, String> {
        let mut module = Self {
            records: BTreeMap::new(),
            functions: BTreeMap::new(),
            primitives: BTreeMap::new(),
            helpers: BTreeMap::new(),
            universe: TypeUniverse::new(),
            sites: Sites::new(),
            digest: String::new(),
            dependencies: BTreeMap::new(),
        };
        let mut names = std::collections::BTreeSet::new();
        for item in parse_items(source, Some(&mut module.sites))? {
            match item {
                TopLevel::StaticStruct(s) => {
                    unique(&mut names, &s.name)?;
                    module.records.insert(s.name.clone(), s);
                }
                TopLevel::Definition(d) => {
                    unique(&mut names, &d.name)?;
                    module.functions.insert(d.name.clone(), d);
                }
                TopLevel::Import(i) => module.import(path, &i, imports, &mut names)?,
                _ => {
                    return Err(
                        "graphics inspection supports imports, structs and pure defn declarations only"
                            .into(),
                    );
                }
            }
        }
        for name in module.records.keys() {
            module.validate_record(name, 0, &mut 1024)?;
        }
        // Hash the exact bytes parsed, with ordered literal edges, never machine paths.
        module.digest =
            digest(&serde_json::json!([digest(source), module.dependencies]).to_string());
        Ok(module)
    }

    fn import(
        &mut self,
        path: &Path,
        i: &Import,
        imports: &mut Imports,
        names: &mut std::collections::BTreeSet<String>,
    ) -> Result<(), String> {
        if i.symbols.is_empty() {
            return Err("select specific graphics imports".into());
        }
        let relative = i.path();
        let helper = if relative.starts_with("./") || relative.starts_with("../") {
            if !matches!(i.kind, ImportKind::Literal(_)) || !relative.ends_with(".bv") {
                return Err(format!(
                    "expected a relative .bv helper import, got {relative}"
                ));
            }
            let resolved = imports.resolve(path, relative)?;
            self.dependencies
                .insert(relative.into(), resolved.1.digest.clone());
            Some(resolved)
        } else {
            None
        };
        for (local, export) in &i.symbols {
            unique(names, local)?;
            let Some((file, module)) = &helper else {
                self.bind(relative, local, export)?;
                continue;
            };
            if !module.functions.contains_key(export) {
                return Err(format!("no defn {export} in {relative}"));
            }
            self.helpers.insert(
                local.clone(),
                Helper {
                    module: module.clone(),
                    name: export.clone(),
                    path: file.clone(),
                },
            );
        }
        Ok(())
    }

    fn bind(&mut self, path: &str, local: &str, export: &str) -> Result<(), String> {
        let source = match path {
            "std/graphics.bv" => include_str!("../../lib/std/graphics.bv"),
            "std/types/tensor.bv" => include_str!("../../lib/std/types/tensor.bv"),
            _ => return Err(format!("unsupported graphics import {path}")),
        };
        self.dependencies.insert(path.into(), digest(source));
        for item in parse(source)? {
            match item {
                TopLevel::TypeDef(mut td) if td.name == export => {
                    td.name = local.into();
                    return crate::backend::register_types::register_typedefs(
                        &[TopLevel::TypeDef(td)],
                        &mut self.universe,
                        64,
                    );
                }
                TopLevel::Definition(d) if d.name == export => {
                    self.primitives.insert(local.into(), primitive(&d)?.into());
                    return Ok(());
                }
                _ => continue,
            }
        }
        Err(format!("no export {export} in {path}"))
    }

    pub fn shape(&self, ty: &Type) -> Result<Shape, String> {
        match ty {
            Type::Custom(n) if n == "Float" => Ok(Shape::Float),
            Type::Custom(n) if n == "Bool" => Ok(Shape::Bool),
            Type::Custom(n) if n == "Int" => Ok(Shape::Int),
            Type::Applied(name, args) => {
                let info = self
                    .universe
                    .get(name)
                    .ok_or_else(|| format!("unbound graphics type {name}"))?;
                if args.len() != info.type_params.len() || args.first() != Some(&Type::float()) {
                    return Err(format!(
                        "expected a Float32 tensor with declared dimensions, got {ty}"
                    ));
                }
                match self.universe.matrix_shape(ty) {
                    Some((r @ 1..=4, 1, 1)) if args.len() == 2 => Ok(Shape::Vector(r as usize)),
                    Some((r @ 1..=4, c @ 1..=4, 1)) => Ok(Shape::Matrix(r as usize, c as usize)),
                    _ => Err(format!(
                        "expected literal graphics dimensions 1..4, got {ty}"
                    )),
                }
            }
            _ => Err(format!("unsupported graphics type {ty:?}")),
        }
    }
}

fn unique(names: &mut std::collections::BTreeSet<String>, name: &str) -> Result<(), String> {
    if names.insert(name.into()) {
        Ok(())
    } else {
        Err(format!("duplicate declaration {name}"))
    }
}

// Validate the closed graphics ABI independently of CPU intrinsic dispatch.
// A wrapper must forward all operands unchanged, including their order.
fn primitive(d: &Definition) -> Result<&str, String> {
    let [Statement::Term(Some(Expr::Call(id, args, _)))] = d.body.as_slice() else {
        return Err(format!("expected primitive wrapper for {}", d.name));
    };
    let (params, output): (&[&str], &str) = match id.as_str() {
        "Raster#" => (&["C", "T"], "T"),
        "Dot#" => (&["T", "T"], "Float"),
        "Length#" => (&["T"], "Float"),
        "Mix#" => (&["T", "T", "Float"], "T"),
        "Clamp#" => (&["T", "Float", "Float"], "T"),
        "Cross#" | "Reflect#" | "Max#" => (&["T", "T"], "T"),
        "Normalize#" | "Flat#" | "Linear#" | "Centroid#" | "Perspective#" => (&["T"], "T"),
        _ => return Err(format!("unknown graphics primitive {id}")),
    };
    let expected = params
        .iter()
        .copied()
        .filter(|name| *name != "Float")
        .collect::<std::collections::BTreeSet<_>>();
    let valid = d.type_params.iter().map(|t| t.name.as_str()).eq(expected)
        && d.parameters
            .iter()
            .map(|(_, ty)| ty.clone())
            .eq(params.iter().map(|t| Type::Custom(t.to_string())))
        && args
            .iter()
            .zip(&d.parameters)
            .all(|(arg, (n, _))| matches!(arg,Expr::Identifier(a) if a==n))
        && args.len() == params.len()
        && d.output_type == Some(OutputType::Single(Type::Custom(output.into())));
    if !valid {
        return Err(format!("incorrect graphics wrapper for {id}"));
    }
    Ok(id)
}

pub(super) fn check_library(source: &str) -> Result<(), String> {
    let mut names = std::collections::BTreeSet::new();
    for item in parse(source)? {
        let TopLevel::Definition(d) = item else {
            return Err("expected graphics primitive declarations".into());
        };
        unique(&mut names, &d.name)?;
        primitive(&d)?;
    }
    Ok(())
}

pub(super) fn uses_graphics(source: &str) -> bool {
    source.contains("std/graphics.bv")
        && parse(source).is_ok_and(|items| {
            items
                .iter()
                .any(|i| matches!(i,TopLevel::Import(i) if i.path()=="std/graphics.bv"))
        })
}
