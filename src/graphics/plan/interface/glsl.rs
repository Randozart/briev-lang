//! Both shaders and their host metadata use the same live links and SSA ids.
//! User spelling is confined to JSON. GLSL identifiers are compiler-owned.
use super::*;
use crate::graphics::build::Bundle;
use serde_json::{Value as Json, json};

fn ty(shape: Shape) -> Result<String, String> {
    match shape {
        Shape::Bool => Ok("bool".into()),
        Shape::Float => Ok("float".into()),
        Shape::Vector(n @ 2..=4) => Ok(format!("vec{n}")),
        Shape::Matrix(r @ 2..=4, c @ 2..=4) => Ok(format!("mat{c}x{r}")),
        _ => Err(format!("no WebGL2 representation for {shape}")),
    }
}

fn expression(step: &Step) -> Result<String, String> {
    match (&step.kind, step.inputs.as_slice()) {
        (Kind::Bool(v), []) => Ok(v.to_string()),
        (Kind::Float(v), []) => Ok(format!("{v:?}")),
        (Kind::Binary(op), [a, b]) => Ok(format!("v{a} {op} v{b}")),
        (Kind::Call(f), [a]) => Ok(format!("{}(v{a})", f.name())),
        (Kind::Call(f), [a, b]) => Ok(format!("{}(v{a}, v{b})", f.name())),
        (Kind::Call(f), [a, b, c]) => Ok(format!("{}(v{a}, v{b}, v{c})", f.name())),
        _ => Err(format!("invalid WebGL2 operand list at %{}", step.value.id)),
    }
}

const HEADER: &str = "#version 300 es\nprecision highp float;\nprecision highp int;\n";

struct Shader {
    source: String,
    lines: Vec<Json>,
}

impl Shader {
    fn new() -> Self {
        Self {
            source: HEADER.into(),
            lines: vec![],
        }
    }
    fn line(&mut self, code: String, id: Option<usize>) {
        self.source.push_str(&code);
        self.source.push('\n');
        self.lines.push(json!(id));
    }
}

impl Interface<'_> {
    pub(in crate::graphics::plan) fn emit(
        &self,
        plan: &Plan,
        live: &BTreeSet<usize>,
        draw: Draw<'_>,
    ) -> Result<Bundle, String> {
        let Draw {
            entry,
            clip,
            result,
        } = draw;
        let mut vertex = Shader::new();
        let mut fragment = Shader::new();
        let attributes = self.attributes(plan, &mut vertex)?;
        let uniforms = self.uniforms(plan, &mut vertex, &mut fragment)?;
        let varyings = self.varyings(&mut vertex, &mut fragment)?;
        let output = ty(result.shape)?;
        fragment.line(
            format!("layout(location = 0) out highp {output} colour;"),
            Some(result.id),
        );
        vertex.line("void main() {".into(), None);
        fragment.line("void main() {".into(), None);
        let regions = Regions {
            plan,
            live,
            indent: "    ".into(),
        };
        regions.emit(self, &mut vertex, &mut fragment, 0..plan.steps.len())?;
        vertex.line(format!("    gl_Position = v{clip};"), Some(clip));
        for link in &self.links {
            vertex.line(
                format!("    v{} = v{};", link.reader, link.transfer.source),
                Some(link.reader),
            );
        }
        fragment.line(format!("    colour = v{};", result.id), Some(result.id));
        vertex.line("}".into(), None);
        fragment.line("}".into(), None);
        let bindings = json!({
            "version":1,"target":"webgl2","entry":entry,"topology":"triangles",
            "attributes":attributes,"uniforms":uniforms,"varyings":varyings,
            "output":{"location":0,"type":output,"name":"colour","value":result.id},
            "sourceMap":{"firstLine":HEADER.lines().count()+1,"vertex":vertex.lines,"fragment":fragment.lines}
        });
        Ok(Bundle {
            vertex: vertex.source,
            fragment: fragment.source,
            bindings: format!("{bindings:#}\n"),
        })
    }

    fn declare(&self, id: usize, code: String, vertex: &mut Shader, fragment: &mut Shader) {
        if self.uses[id].vertex {
            vertex.line(code.clone(), Some(id));
        }
        if self.uses[id].fragment {
            fragment.line(code, Some(id));
        }
    }

    fn attributes(&self, plan: &Plan, vertex: &mut Shader) -> Result<Vec<Json>, String> {
        let mut list = vec![];
        for a in &self.attributes {
            let id = a.input;
            let step = &plan.steps[id];
            let Kind::Input(path) = &step.kind else {
                return Err("invalid attribute source".into());
            };
            let shape = step.value.shape;
            let name = ty(shape)?;
            let components = match shape {
                Shape::Vector(n) | Shape::Matrix(n, _) => n,
                _ => 1,
            };
            vertex.line(
                format!("layout(location = {}) in highp {name} v{id};", a.location),
                Some(id),
            );
            list.push(
                json!({"path":path,"name":format!("v{id}"),"type":name,"location":a.location,
                "columns":a.columns,"components":components,"divisor":a.divisor,
                "strideBytes":4*components*a.columns,"columnBytes":4*components}),
            );
        }
        Ok(list)
    }

    fn uniforms(
        &self,
        plan: &Plan,
        vertex: &mut Shader,
        fragment: &mut Shader,
    ) -> Result<Vec<Json>, String> {
        let mut list = vec![];
        for &(id, uses) in &self.uniforms {
            let step = &plan.steps[id];
            let Kind::Input(path) = &step.kind else {
                return Err("invalid uniform source".into());
            };
            let name = ty(step.value.shape)?;
            self.declare(id, format!("uniform highp {name} v{id};"), vertex, fragment);
            list.push(
                json!({"path":path,"name":format!("v{id}"),"type":name,"stages":uses.label()}),
            );
        }
        Ok(list)
    }

    fn varyings(&self, vertex: &mut Shader, fragment: &mut Shader) -> Result<Vec<Json>, String> {
        let mut list = vec![];
        for link in &self.links {
            let t = link.transfer;
            let id = link.reader;
            let name = ty(link.shape)?;
            let qualifier = if t.centroid { "centroid " } else { "" };
            let decl = format!("highp {name} v{id};");
            vertex.line(format!("{qualifier}out {decl}"), Some(id));
            fragment.line(format!("{qualifier}in {decl}"), Some(id));
            list.push(json!({"path":t.path,"name":format!("v{id}"),"type":name,
                "interpolation":t.mode.name(),"sampling":t.location(),"producer":t.source,"consumer":id}));
        }
        Ok(list)
    }
}

// A join follows both of its arms in SSA order. Walk backwards to skip
// their intervals, then emit siblings in source order. No speculative work.
struct Regions<'a> {
    plan: &'a Plan,
    live: &'a BTreeSet<usize>,
    indent: String,
}

impl Regions<'_> {
    fn emit(
        &self,
        interface: &Interface<'_>,
        vertex: &mut Shader,
        fragment: &mut Shader,
        mut range: std::ops::Range<usize>,
    ) -> Result<(), String> {
        let mut siblings = Vec::new();
        while let Some(id) = range.next_back() {
            if let Kind::Choice { start, .. } = self.plan.steps[id].kind {
                range.end = start;
            }
            if self.live.contains(&id) {
                siblings.push(id);
            }
        }
        for id in siblings.into_iter().rev() {
            let step = &self.plan.steps[id];
            let pad = &self.indent;
            if let Some(&taken) = interface.selected.get(&id) {
                let selected = step.arm(taken);
                let Kind::Choice { start, .. } = step.kind else {
                    return Err("invalid folded choice".into());
                };
                self.emit(interface, vertex, fragment, start..id)?;
                let code = format!("{pad}{} v{id} = v{selected};", ty(step.value.shape)?);
                interface.declare(id, code, vertex, fragment);
                continue;
            }
            let mut line = |text| interface.declare(id, text, vertex, fragment);
            match step.kind {
                Kind::Input(_) | Kind::Raster(_) => (),
                Kind::Choice { start, split, .. } => {
                    let [test, yes, no] = step.inputs[..] else {
                        return Err("invalid choice inputs".into());
                    };
                    let child = Regions {
                        indent: format!("{pad}    "),
                        ..*self
                    };
                    line(format!("{pad}{} v{id};", ty(step.value.shape)?));
                    line(format!("{pad}if (v{test}) {{"));
                    child.emit(interface, vertex, fragment, start..split)?;
                    interface.declare(id, format!("{pad}    v{id} = v{yes};"), vertex, fragment);
                    interface.declare(id, format!("{pad}}} else {{"), vertex, fragment);
                    child.emit(interface, vertex, fragment, split..id)?;
                    interface.declare(id, format!("{pad}    v{id} = v{no};"), vertex, fragment);
                    interface.declare(id, format!("{pad}}}"), vertex, fragment);
                }
                _ => line(format!(
                    "{pad}{} v{id} = {};",
                    ty(step.value.shape)?,
                    expression(step)?
                )),
            }
        }
        Ok(())
    }
}
