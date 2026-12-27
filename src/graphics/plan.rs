use super::Shape;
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
    formula: Option<&'static str>,
    centroid: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Value {
    pub shape: Shape,
    rate: Rate,
    id: usize,
    request: Request,
}

struct Step {
    value: Value,
    op: String,
    inputs: Vec<usize>,
    clip: Option<usize>,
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
            clip: None,
        });
        Ok(value)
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
            ("Raster#", [clip, payload]) => self.raster(*clip, *payload),
            ("Flat#", [a]) => a.mark("flat"),
            ("Perspective#", [a]) => a.mark("perspective"),
            ("Linear#", [a]) => a.mark("linear"),
            ("Centroid#", [a]) => a.mark("centroid"),
            ("Dot#" | "Max#" | "Normalize#", _) => {
                let name = id.trim_end_matches('#').to_ascii_lowercase();
                let shapes = args.iter().map(|a| a.shape).collect::<Vec<_>>();
                let shape = Shape::intrinsic(&name, &shapes)?;
                self.pure(shape, name, args)
            }
            _ => Err(format!("unsupported primitive or wrong arity for {id}")),
        }
    }

    fn raster(&mut self, clip: Value, payload: Value) -> Result<Value, String> {
        clip.unmarked()?;
        if clip.shape != Shape::Vector(4) {
            return Err("raster requires a four-component Float32 clip position".into());
        }
        if clip.rate == Rate::Fragment || payload.rate == Rate::Fragment {
            return Err("fragment result cannot feed raster vertex inputs".into());
        }
        let formula = payload.interpolation()?;
        let location = if formula == "flat" {
            "first"
        } else if payload.request.centroid {
            "centroid"
        } else {
            "centre"
        };
        let label = format!("raster {formula} / {location}");
        let v = self.add(payload.shape, Rate::Fragment, label, &[clip, payload])?;
        self.steps[v.id].clip = Some(clip.id);
        Ok(v)
    }

    pub fn report(&self, entry: &str, result: Value) -> Result<String, String> {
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
                clips.extend(step.clip);
            }
        }
        match clips.len() {
            0 => {
                return Err(format!(
                    "{entry} has no live raster boundary for fragment output"
                ));
            }
            1 => (),
            _ => {
                return Err(
                    "incompatible clip positions across raster calls, share one clip binding"
                        .into(),
                );
            }
        }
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
    fn mark(mut self, mode: &'static str) -> Result<Self, String> {
        if mode == "centroid" {
            self.request.centroid = true
        } else if self.request.formula.is_some_and(|f| f != mode) {
            return Err("contradictory interpolation requests".into());
        } else {
            self.request.formula = Some(mode)
        }
        self.interpolation()?;
        Ok(self)
    }
    fn interpolation(self) -> Result<&'static str, String> {
        let default = match self.shape {
            Shape::Int => "flat",
            Shape::Float | Shape::Vector(_) => "perspective",
            Shape::Matrix(..) => return Err("matrix raster payload unsupported".into()),
        };
        let formula = self.request.formula.unwrap_or(default);
        if self.shape == Shape::Int && formula != "flat" {
            return Err("integer payload requires flat interpolation".into());
        }
        if self.request.centroid && formula == "flat" {
            return Err("centroid cannot qualify a flat payload".into());
        }
        Ok(formula)
    }
}
