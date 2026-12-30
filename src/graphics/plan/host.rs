//! Typed source-facing view of the same interface used for device emission.
use super::*;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Default)]
pub(in crate::graphics) struct Source {
    pub digest: String,
    pub parameters: BTreeMap<String, Position>,
}

#[derive(Clone, Copy, Serialize)]
pub(in crate::graphics) struct Position {
    pub line: usize,
    pub column: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Field<'a> {
    path: &'a str,
    parameter: Position,
    #[serde(rename = "type")]
    ty: String,
    rate: Rate,
    stages: &'static str,
    binding: Option<usize>,
    layout: Option<Layout>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Layout {
    pub(super) rows: usize,
    pub(super) columns: usize,
    pub(super) column_bytes: usize,
    pub(super) stride_bytes: usize,
    order: &'static str,
}

impl Layout {
    pub(super) fn new(shape: Shape) -> Self {
        let (rows, columns) = match shape {
            Shape::Matrix(r, c) => (r, c),
            Shape::Vector(n) => (n, 1),
            _ => (1, 1),
        };
        Self {
            rows,
            columns,
            column_bytes: rows * 4,
            stride_bytes: rows * columns * 4,
            order: "column-major",
        }
    }
}

pub(in crate::graphics) fn digest(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

impl Plan {
    pub(super) fn descriptor(
        &self,
        entry: &str,
        interface: &Interface<'_>,
        shaders: &crate::graphics::build::Shaders,
    ) -> Result<String, String> {
        let mut fields = Vec::new();
        for step in &self.steps {
            let Kind::Input(path) = &step.kind else {
                continue;
            };
            let value = step.value;
            let uses = interface.uses[value.id];
            let root = path.split('.').next().unwrap_or(path);
            let parameter = *self
                .source
                .parameters
                .get(root)
                .ok_or_else(|| format!("missing source position for {entry}.{path}"))?;
            fields.push(Field {
                path,
                parameter,
                ty: value.shape.to_string(),
                rate: value.rate,
                stages: uses.label(),
                binding: (!uses.empty()).then_some(value.id),
                layout: (!uses.empty()).then(|| Layout::new(value.shape)),
            });
        }
        let host = serde_json::json!({
            "version": 1, "bindingsVersion": 1, "entry": entry, "target": "webgl2",
            "topology": "triangles", "profile": "glsl-es-300", "fields": fields,
            "blake3": {
                "sourceGraph": self.source.digest,
                "vertex": digest(&shaders.vertex), "fragment": digest(&shaders.fragment),
                "bindings": digest(&shaders.bindings)
            }
        });
        Ok(format!("{host:#}\n"))
    }
}
