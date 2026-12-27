mod interface;
use super::Shape;
pub(super) use interface::Profile;
use interface::{Interface, Mode, Transfer};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Rate {
    Constant,
    Draw,
    Instance,
    Vertex,
    Fragment,
}

#[derive(Clone, Copy, Default)]
struct Request {
    formula: Option<Mode>,
    centroid: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Value {
    pub shape: Shape,
    rate: Rate,
    id: usize,
    request: Request,
}

enum Kind {
    Input,
    Operation,
    Raster(Transfer),
}
struct Step {
    value: Value,
    op: String,
    inputs: Vec<usize>,
    kind: Kind,
}

#[derive(Default)]
pub(super) struct Plan {
    steps: Vec<Step>,
}

impl Plan {
    pub fn add(
        &mut self,
        shape: Shape,
        rate: Rate,
        op: String,
        args: &[Value],
    ) -> Result<Value, String> {
        if self.steps.len() >= 16384 {
            return Err("graphics plan exceeds 16384 steps".into());
        }
        let value = Value {
            shape,
            rate,
            id: self.steps.len(),
            request: Request::default(),
        };
        self.steps.push(Step {
            value,
            op,
            inputs: args.iter().map(|a| a.id).collect(),
            kind: Kind::Operation,
        });
        Ok(value)
    }

    pub fn input(&mut self, shape: Shape, rate: Rate, name: &str) -> Result<Value, String> {
        let v = self.add(shape, rate, format!("input {name}"), &[])?;
        self.steps[v.id].kind = Kind::Input;
        Ok(v)
    }
    pub fn pure(&mut self, shape: Shape, op: String, args: &[Value]) -> Result<Value, String> {
        let mut rate = Rate::Constant;
        for a in args {
            a.unmarked()?;
            if (rate == Rate::Fragment && a.geometry())
                || (a.rate == Rate::Fragment && matches!(rate, Rate::Instance | Rate::Vertex))
            {
                let producer = args
                    .iter()
                    .find(|v| v.geometry())
                    .ok_or("missing geometry input")?;
                return Err(format!(
                    "G042: {} reaches fragment {op} without transfer. Compute {op} on geometry inputs before raster when possible, or pass this input through raster(clip, payload) before {op}",
                    self.steps[producer.id].op
                ));
            }
            rate = rate.max(a.rate);
        }
        self.add(shape, rate, op, args)
    }

    pub fn primitive(&mut self, id: &str, args: &[Value]) -> Result<Value, String> {
        match (id, args) {
            ("Flat#", [a]) => a.mark(Some(Mode::Flat)),
            ("Perspective#", [a]) => a.mark(Some(Mode::Perspective)),
            ("Linear#", [a]) => a.mark(Some(Mode::Linear)),
            ("Centroid#", [a]) => a.mark(None),
            ("Dot#" | "Max#" | "Normalize#", _) => {
                let name = id.trim_end_matches('#').to_ascii_lowercase();
                let shapes = args.iter().map(|a| a.shape).collect::<Vec<_>>();
                let shape = Shape::intrinsic(&name, &shapes)?;
                self.pure(shape, name, args)
            }
            _ => Err(format!("unsupported primitive or wrong arity for {id}")),
        }
    }

    pub fn raster(&mut self, clip: Value, payload: Value, path: &str) -> Result<Value, String> {
        clip.unmarked()?;
        if clip.shape != Shape::Vector(4) {
            return Err("raster requires a four-component Float32 clip position".into());
        }
        if clip.rate == Rate::Fragment || payload.rate == Rate::Fragment {
            return Err("fragment result cannot feed raster vertex inputs".into());
        }
        let transfer = Transfer {
            clip: clip.id,
            source: payload.id,
            path: path.into(),
            mode: payload.interpolation()?,
            centroid: payload.request.centroid,
        };
        let label = format!("raster {} / {}", transfer.mode.name(), transfer.location());
        let v = self.add(payload.shape, Rate::Fragment, label, &[clip, payload])?;
        self.steps[v.id].kind = Kind::Raster(transfer);
        Ok(v)
    }

    pub fn report(&self, entry: &str, result: Value, profile: Profile) -> Result<String, String> {
        result.unmarked()?;
        if result.geometry() {
            return Err(format!(
                "G042: {} reaches fragment output of {entry} without raster. Transfer the result with raster(clip, result) or transfer vertex inputs before shading",
                self.steps[result.id].op
            ));
        }
        if matches!(result.shape, Shape::Matrix(..)) {
            return Err("matrix is not a colour output".into());
        }
        let mut live = BTreeSet::from([result.id]);
        let mut clips = BTreeSet::new();
        for step in self.steps.iter().rev() {
            if live.contains(&step.value.id) {
                live.extend(&step.inputs);
                if let Kind::Raster(t) = &step.kind {
                    clips.insert(t.clip);
                }
            }
        }
        let clip = clips
            .pop_first()
            .ok_or_else(|| format!("{entry} has no live raster boundary for fragment output"))?;
        if !clips.is_empty() {
            return Err(
                "incompatible clip positions across raster calls, share one clip binding".into(),
            );
        }
        let interface = Interface::derive(self, &live, profile, result.id)?;
        let mut report = format!("graphics {entry} (triangle, logical plan)\n");
        for id in live {
            let s = &self.steps[id];
            let rate = format!("{:?}", s.value.rate).to_lowercase();
            let refs = s
                .inputs
                .iter()
                .map(|n| format!(" %{n}"))
                .collect::<String>();
            report.push_str(&format!(
                "%{id} {rate} {}{refs} -> {}\n",
                s.op, s.value.shape
            ));
        }
        report.push_str(&format!("fragment output 0 = %{}\n", result.id));
        report.push_str(&interface.describe(profile, clip));
        Ok(report)
    }
}

impl Value {
    fn geometry(self) -> bool {
        matches!(self.rate, Rate::Vertex | Rate::Instance)
    }
    fn unmarked(self) -> Result<(), String> {
        if self.request.formula.is_some() || self.request.centroid {
            return Err("interpolation requests belong on the raster payload".into());
        }
        Ok(())
    }
    fn mark(mut self, mode: Option<Mode>) -> Result<Self, String> {
        if mode.is_none() {
            self.request.centroid = true
        } else if self.request.formula.is_some_and(|f| Some(f) != mode) {
            return Err("contradictory interpolation requests".into());
        } else {
            self.request.formula = mode
        }
        self.interpolation()?;
        Ok(self)
    }
    fn interpolation(self) -> Result<Mode, String> {
        let default = match self.shape {
            Shape::Int => Mode::Flat,
            Shape::Float | Shape::Vector(_) => Mode::Perspective,
            Shape::Matrix(..) => return Err("matrix raster payload unsupported".into()),
        };
        let formula = self.request.formula.unwrap_or(default);
        if self.shape == Shape::Int && formula != Mode::Flat {
            return Err("integer payload requires flat interpolation".into());
        }
        if self.request.centroid && formula == Mode::Flat {
            return Err("centroid cannot qualify a flat payload".into());
        }
        Ok(formula)
    }
}
