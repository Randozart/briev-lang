//! Project selected ABV draws into an RBV root before ordinary module resolution.
use super::build::{Shaders, compile};
use crate::ast::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const WEBGL: &str = "std/web/webgl.bv";

struct Draw {
    path: PathBuf,
    options: Vec<String>,
}

impl Draw {
    fn constructor(&self, local: String) -> Result<TopLevel, String> {
        let source = std::fs::read_to_string(&self.path)
            .map_err(|e| format!("cannot read {}: {e}", self.path.display()))?;
        let bundle = compile(&self.path, &source, &self.options)
            .map_err(|e| format!("{} as {local}: {e}", self.path.display()))?;
        // Keep the source-facing descriptor alongside the exact live device
        // bindings. Legacy gl_program ignores the additive host field.
        let mut shaders = bundle.shaders;
        let mut bindings: serde_json::Value = serde_json::from_str(&shaders.bindings)
            .map_err(|e| format!("invalid generated bindings for {local}: {e}"))?;
        bindings["host"] = serde_json::from_str(&bundle.host)
            .map_err(|e| format!("invalid generated descriptor for {local}: {e}"))?;
        shaders.bindings = bindings.to_string();
        Ok(program(local, shaders))
    }
}

// Embed byte literals directly. Shader text must never be parsed as host source.
fn program(name: String, shaders: Shaders) -> TopLevel {
    let args = vec![
        Expr::Identifier("contextId".into()),
        Expr::Quoted(shaders.vertex.into_bytes()),
        Expr::Quoted(shaders.fragment.into_bytes()),
        Expr::Quoted(shaders.bindings.into_bytes()),
    ];
    TopLevel::Definition(Definition {
        name,
        parameters: vec![("contextId".into(), Type::int())],
        output_type: Some(OutputType::Single(Type::int())),
        contract: Contract::new(Expr::Bool(true), Expr::Bool(true)),
        body: vec![Statement::Term(Some(Expr::Call(
            "gl_program".into(),
            args,
            None,
        )))],
        type_params: vec![],
        outputs: vec![],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        span: None,
        variadic_param: None,
        doc: None,
    })
}

type Draws = BTreeMap<String, Draw>;

fn draw_path(root: &Path, import: &Import) -> Result<PathBuf, String> {
    let relative = import.path();
    if matches!(import.kind, ImportKind::Literal(_))
        && (relative.starts_with("./") || relative.starts_with("../"))
    {
        return Ok(root.with_file_name(relative));
    }
    Err(format!(
        "use a relative shader path such as \"./paint.abv\", got {relative}"
    ))
}

fn collect_draws(root: &Path, imports: Vec<Import>) -> Result<Draws, String> {
    let mut draws = Draws::new();
    let mut selected = BTreeSet::new();
    for import in imports {
        let path = draw_path(root, &import)?;
        let canonical = path
            .canonicalize()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        import.symbols.into_iter().try_for_each(|(local, entry)| {
            if !selected.insert((canonical.clone(), entry.clone())) {
                return Err(format!(
                    "duplicate graphics entry {entry} in {}",
                    path.display()
                ));
            }
            let options = vec!["--target".into(), "webgl2".into(), "--entry".into(), entry];
            let draw = Draw {
                path: path.clone(),
                options,
            };
            if draws.insert(local.clone(), draw).is_some() {
                return Err(format!(
                    "duplicate graphics name {local}. Rename one import"
                ));
            }
            Ok(())
        })?;
    }
    Ok(draws)
}

fn assign_rates(draws: &mut Draws, rates: &[String]) -> Result<(), String> {
    let one = draws.keys().next().filter(|_| draws.len() == 1).cloned();
    for pair in rates.chunks(2) {
        let [flag, list] = pair else {
            return Err("missing graphics rate list".into());
        };
        list.split(',').try_for_each(|field| {
            let (local, name) = match field.split_once('.') {
                Some(qualified) => qualified,
                None => (one.as_deref().ok_or_else(|| format!("ambiguous graphics input {field}. Qualify each input as localName.parameter"))?, field),
            };
            let draw = draws.get_mut(local).ok_or_else(|| format!("unknown imported draw {local}"))?;
            draw.options.extend([flag.clone(), name.into()]);
            Ok::<_, String>(())
        })?;
    }
    Ok(())
}

fn install_bridge(items: &mut Vec<TopLevel>, draws: &Draws) -> Result<(), String> {
    for name in items.iter().filter_map(crate::import_resolver::item_name) {
        check_name(name, draws)?;
    }
    let mut supplied = false;
    let imports = items.iter().filter_map(|item| match item {
        TopLevel::Import(i) => Some(i),
        _ => None,
    });
    for i in imports {
        if let Some(alias) = &i.alias {
            check_name(alias, draws)?;
        }
        i.symbols.iter().try_for_each(|(local, exported)| {
            if local == "gl_program" && exported == local && i.path() == WEBGL {
                supplied = true;
                return Ok(());
            }
            check_name(local, draws)
        })?;
    }
    if !supplied {
        let symbols = vec![("gl_program".into(), "gl_program".into())];
        items.push(TopLevel::Import(Import::literal(WEBGL, symbols)));
    }
    Ok(())
}

fn check_name(name: &str, draws: &Draws) -> Result<(), String> {
    if name == "gl_program" || draws.contains_key(name) {
        return Err(format!(
            "graphics name {name} is already bound. Rename the conflicting declaration"
        ));
    }
    Ok(())
}

fn take_draws(items: &mut Vec<TopLevel>) -> Vec<Import> {
    let mut imports = Vec::new();
    items.retain(|item| {
        if let TopLevel::Import(i) = item
            && i.path().ends_with(".abv")
            && !i.symbols.is_empty()
        {
            imports.push(i.clone());
            return false;
        }
        true
    });
    imports
}

pub(crate) fn project(
    root: &str,
    items: &mut Vec<TopLevel>,
    rates: &[String],
) -> Result<(), String> {
    let imports = if root.ends_with(".rbv") {
        take_draws(items)
    } else {
        Vec::new()
    };
    if imports.is_empty() {
        return if rates.is_empty() {
            Ok(())
        } else {
            Err("draw rates require an RBV page with a selective .abv import".into())
        };
    }
    let mut draws = collect_draws(Path::new(root), imports)?;
    if draws.contains_key("gl_program") {
        return Err("rename the imported draw to avoid gl_program".into());
    }
    assign_rates(&mut draws, rates)?;
    install_bridge(items, &draws)?;
    for (local, draw) in draws {
        items.push(draw.constructor(local)?);
    }
    Ok(())
}
