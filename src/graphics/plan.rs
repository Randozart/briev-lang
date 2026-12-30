mod fold;
pub(super) mod host;
mod interface;
mod reuse;
use super::{Shape, math::Function};
use crate::ast::BinaryOpKind;
pub(super) use interface::Profile;
use interface::{Interface, Mode, Transfer, Uses};
use std::{collections::BTreeSet, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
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

pub(super) enum Kind {
    Input(String),
    Bool(bool),
    // Ordered inputs are predicate, taken result and fallback result.
    // The branch-local steps occupy [start,split) and [split,join).
    Choice {
        start: usize,
        split: usize,
        location: Option<(usize, usize)>,
    },
    Float(f32),
    Int(i64),
    Binary(BinaryOpKind),
    Call(Function),
    Raster(Transfer),
}
impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Input(n) => write!(f, "input {n}"),
            Self::Bool(v) => write!(f, "{v}"),
            Self::Choice {
                start,
                split,
                location,
            } => {
                write!(f, "choice arms @{start} @{split}")?;
                if let Some((line, col)) = location {
                    write!(f, " defn {line}:{col}")?;
                }
                Ok(())
            }
            Self::Float(n) => write!(f, "{n:?}"),
            Self::Int(n) => write!(f, "{n}"),
            Self::Binary(op) => write!(f, "{op}"),
            Self::Call(func) => f.write_str(func.name()),
            Self::Raster(t) => write!(f, "raster {} / {}", t.mode.name(), t.location()),
        }
    }
}
struct Draw<'a> {
    entry: &'a str,
    clip: usize,
    result: Value,
}

struct Step {
    allowed: Uses,
    varying_parent: Option<usize>,
    origin: Option<Rc<str>>,
    value: Value,
    inputs: Vec<usize>,
    kind: Kind,
}

impl Step {
    fn arm(&self, taken: bool) -> usize {
        self.inputs[if taken { 1 } else { 2 }]
    }
}

#[derive(Default)]
pub(super) struct Plan {
    pub source: host::Source,
    steps: Vec<Step>,
    pub guards: Vec<Value>,
    pub reference: bool,
    pub origin: Option<Rc<str>>,
}

impl Plan {
    pub fn cursor(&self) -> usize {
        self.steps.len()
    }

    fn varying_guard(&self) -> Option<usize> {
        self.guards
            .iter()
            .find(|guard| guard.rate > Rate::Draw)
            .map(|g| g.id)
    }

    fn placement(&self, op: &Kind, rate: Rate, args: &[Value]) -> Result<Uses, String> {
        match op {
            Kind::Raster(_) => return Ok(Uses::FRAGMENT),
            Kind::Input(_) if rate > Rate::Draw => return Ok(Uses::VERTEX),
            _ => (),
        }
        let mut allowed = Uses::BOTH;
        for v in args.iter().chain(&self.guards) {
            allowed = allowed.intersect(self.steps[v.id].allowed);
            if allowed.empty() {
                let deps = args
                    .iter()
                    .chain(&self.guards)
                    .map(|a| {
                        let step = &self.steps[a.id];
                        format!("%{} {} ({})", a.id, step.kind, step.allowed.label())
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(format!(
                    "G042: {deps} -> {op} requires incompatible stages. Transfer geometry with raster(clip, payload) before the decision or compute on geometry before raster."
                ));
            }
        }
        Ok(allowed)
    }

    pub fn diagnostic(&self, reason: String) -> String {
        let reason = match self.guards.last() {
            Some(g) => format!(
                "{reason}\n  controlled by %{} {} ({:?})",
                g.id, self.steps[g.id].kind, g.rate
            ),
            None => reason,
        };
        match &self.origin {
            Some(trace) => format!("{reason}\n  call path: {trace}"),
            None => reason,
        }
    }

    pub fn add(
        &mut self,
        shape: Shape,
        rate: Rate,
        op: Kind,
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
            allowed: self.placement(&op, rate, args)?,
            varying_parent: self.varying_guard(),
            origin: self.origin.clone(),
            value,
            kind: op,
            inputs: args.iter().map(|a| a.id).collect(),
        });
        Ok(value)
    }

    pub fn input(&mut self, shape: Shape, rate: Rate, name: &str) -> Result<Value, String> {
        self.add(shape, rate, Kind::Input(name.into()), &[])
    }
    pub fn pure(&mut self, shape: Shape, op: Kind, args: &[Value]) -> Result<Value, String> {
        let mut rate = Rate::Constant;
        for a in args {
            a.unmarked()?;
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
            ("Dot#", [_, _]) => self.call(Function::Dot, args),
            ("Length#", [_]) => self.call(Function::Length, args),
            ("Cross#", [_, _]) => self.call(Function::Cross, args),
            ("Reflect#", [_, _]) => self.call(Function::Reflect, args),
            ("Mix#", [_, _, _]) => self.call(Function::Mix, args),
            ("Clamp#", [_, _, _]) => self.call(Function::Clamp, args),
            ("Max#", [_, _]) => self.call(Function::Max, args),
            ("Normalize#", [_]) => self.call(Function::Normalize, args),
            _ => Err(format!("unsupported primitive or wrong arity for {id}")),
        }
    }

    fn call(&mut self, func: Function, args: &[Value]) -> Result<Value, String> {
        let shapes = args.iter().map(|a| a.shape).collect::<Vec<_>>();
        let shape = Shape::intrinsic(func, &shapes)?;
        self.pure(shape, Kind::Call(func), args)
    }

    pub fn raster(&mut self, clip: Value, payload: Value, path: &str) -> Result<Value, String> {
        if !self.guards.is_empty() {
            return Err(
                "conditional raster is unsupported. Transfer the payload before the choice".into(),
            );
        }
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
        self.add(
            payload.shape,
            Rate::Fragment,
            Kind::Raster(transfer),
            &[clip, payload],
        )
    }

    fn resolve(
        &self,
        result: Value,
        profile: Profile,
    ) -> Result<(BTreeSet<usize>, usize, Interface<'_>), String> {
        result.unmarked()?;
        if result.geometry() {
            return Err(format!(
                "G042: {} reaches fragment output without raster. Transfer the result with raster(clip, result) or transfer vertex inputs before shading",
                self.steps[result.id].kind
            ));
        }
        if result.shape == Shape::Bool {
            return Err("a predicate is not a colour. Choose a numeric result".into());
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
            .ok_or_else(|| "no live raster boundary for fragment output".to_string())?;
        if !clips.is_empty() {
            return Err(
                "incompatible clip positions across raster calls, share one clip binding".into(),
            );
        }
        let mut interface = Interface::derive(self, &live, profile, result.id)?;
        if profile == Profile::WebGl2 && !self.reference {
            interface.selected = self.specialise(&mut live, result.id);
            interface.aliases = self.reuse(&live, &interface.uses);
        }
        Ok((live, clip, interface))
    }

    pub fn emit(&self, entry: &str, result: Value) -> Result<super::build::Bundle, String> {
        let (live, clip, interface) = self
            .resolve(result, Profile::WebGl2)
            .map_err(|e| format!("webgl2 draw {entry}: {e}"))?;
        let shaders = interface.emit(
            self,
            &live,
            Draw {
                entry,
                clip,
                result,
            },
        )?;
        let host = self.descriptor(entry, &interface, &shaders)?;
        Ok(super::build::Bundle { shaders, host })
    }

    pub fn report(&self, entry: &str, result: Value, profile: Profile) -> Result<String, String> {
        let (live, clip, interface) = self
            .resolve(result, profile)
            .map_err(|e| format!("{} draw {entry}: {e}", profile.label()))?;
        let mut report = format!("graphics {entry} (triangle, logical plan)\n");
        let keep_reason = match (profile, self.reference) {
            (Profile::Logical, _) => "",
            (_, true) => "  keep both arms: reference mode\n",
            (_, false) => "  keep both arms: predicate not proven\n",
        };
        for id in live {
            let s = &self.steps[id];
            if let Some(prior) = interface.aliases.get(&id) {
                report.push_str(&format!(
                    "%{id} reuse %{prior} (dominating {} in {}) -> {}\n",
                    s.kind,
                    interface.uses[id].label(),
                    s.value.shape
                ));
                continue;
            }
            if let Some(&taken) = interface.selected.get(&id) {
                let selected = s.arm(taken);
                report.push_str(&format!(
                    "%{id} folded choice: predicate %{} proven {}, use %{selected} -> {}\n",
                    s.inputs[0], taken, s.value.shape
                ));
                continue;
            }
            let rate = format!("{:?}", s.value.rate).to_lowercase();
            let refs = s
                .inputs
                .iter()
                .map(|n| format!(" %{n}"))
                .collect::<String>();
            report.push_str(&format!(
                "%{id} {rate} {}{refs} -> {}\n",
                s.kind, s.value.shape
            ));
            if let Kind::Choice { .. } = s.kind {
                report.push_str(keep_reason);
                let test = self.steps[s.inputs[0]].value;
                let control = s
                    .varying_parent
                    .or_else(|| (test.rate > Rate::Draw).then_some(test.id));
                let reason = control.map_or_else(
                    || "draw-uniform".to_string(),
                    |v| format!("potentially varying via %{v}"),
                );
                report.push_str(&format!(
                    "  predicate %{} ({:?}), control {reason}, legal {}, used {}\n",
                    test.id,
                    test.rate,
                    s.allowed.label(),
                    interface.uses[id].label()
                ));
            }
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
            Shape::Bool => return Err("transfer a numeric value and compare after raster".into()),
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
