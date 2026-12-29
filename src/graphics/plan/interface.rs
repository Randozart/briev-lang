//! Allocate logical links once so both stages consume the same declaration.
//! WebGL locations here are attribute locations. Varying ids and uniform ids
//! are compiler-owned keys, not driver-assigned uniform locations.
use super::*;
mod glsl;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Profile {
    Logical,
    WebGl2,
}

impl Profile {
    pub fn label(self) -> &'static str {
        match self {
            Self::Logical => "logical graphics",
            Self::WebGl2 => "webgl2",
        }
    }

    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "logical" => Ok(Self::Logical),
            "webgl2" => Ok(Self::WebGl2),
            _ => Err(format!(
                "unsupported graphics target {name}, expected logical or webgl2"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::graphics) enum Mode {
    Flat,
    Linear,
    Perspective,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Linear => "linear",
            Self::Perspective => "perspective",
        }
    }
}

pub(in crate::graphics) struct Transfer {
    pub clip: usize,
    pub source: usize,
    pub path: String,
    pub mode: Mode,
    pub centroid: bool,
}
impl Transfer {
    pub fn location(&self) -> &'static str {
        if self.mode == Mode::Flat {
            "first"
        } else if self.centroid {
            "centroid"
        } else {
            "centre"
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Uses {
    vertex: bool,
    fragment: bool,
}
impl Uses {
    pub(super) const BOTH: Self = Self {
        vertex: true,
        fragment: true,
    };
    pub(super) const VERTEX: Self = Self {
        vertex: true,
        fragment: false,
    };
    pub(super) const FRAGMENT: Self = Self {
        vertex: false,
        fragment: true,
    };

    pub(super) fn intersect(self, other: Self) -> Self {
        Self {
            vertex: self.vertex && other.vertex,
            fragment: self.fragment && other.fragment,
        }
    }

    pub(super) fn empty(self) -> bool {
        !self.vertex && !self.fragment
    }

    fn include(&mut self, other: Self) {
        self.vertex |= other.vertex;
        self.fragment |= other.fragment;
    }
    pub(super) fn label(self) -> &'static str {
        match (self.vertex, self.fragment) {
            (true, true) => "vertex+fragment",
            (true, false) => "vertex",
            (false, true) => "fragment",
            (false, false) => "unused",
        }
    }
}

// Variability alone cannot tell whether a uniform is read by one stage or both.
fn stage_uses(plan: &Plan, live: &BTreeSet<usize>, root: usize) -> Result<Vec<Uses>, String> {
    let mut uses = vec![Uses::default(); plan.steps.len()];
    uses[root].fragment = true;
    for &id in live.iter().rev() {
        let step = &plan.steps[id];
        let demanded = uses[id];
        if (demanded.vertex && !step.allowed.vertex)
            || (demanded.fragment && !step.allowed.fragment)
        {
            return Err(format!(
                "G042: %{id} requires {} but permits {}. Transfer geometry with raster before fragment use.",
                demanded.label(),
                step.allowed.label()
            ));
        }
        let consumer = match step.kind {
            Kind::Raster(_) => Uses::VERTEX,
            _ => uses[id],
        };
        step.inputs
            .iter()
            .for_each(|&arg| uses[arg].include(consumer));
    }
    Ok(uses)
}

struct Attribute {
    input: usize,
    location: usize,
    columns: usize,
    divisor: usize,
}
struct Link<'a> {
    transfer: &'a Transfer,
    reader: usize,
    shape: Shape,
}

#[derive(Default)]
pub(super) struct Interface<'a> {
    pub(super) uses: Vec<Uses>,
    pub(super) aliases: std::collections::BTreeMap<usize, usize>,
    pub(super) selected: std::collections::BTreeMap<usize, bool>,
    attributes: Vec<Attribute>,
    uniforms: Vec<(usize, Uses)>,
    links: Vec<Link<'a>>,
}

impl<'a> Interface<'a> {
    pub fn derive(
        plan: &'a Plan,
        live: &BTreeSet<usize>,
        profile: Profile,
        root: usize,
    ) -> Result<Self, String> {
        let mut out = Self::default();
        let mut location = 0;
        let uses = stage_uses(plan, live, root)?;
        for &id in live {
            let s = &plan.steps[id];
            if profile == Profile::WebGl2 {
                validate_webgl(s).map_err(|reason| match &s.origin {
                    Some(trace) => format!("{reason}\n  call path: {trace} -> {}", s.kind),
                    None => format!("{}: {reason}", s.kind),
                })?;
            }
            match &s.kind {
                Kind::Input(_) if s.value.rate == Rate::Draw => out.uniforms.push((id, uses[id])),
                Kind::Input(_) => {
                    let columns = match s.value.shape {
                        Shape::Matrix(_, c) => c,
                        _ => 1,
                    };
                    out.attributes.push(Attribute {
                        input: id,
                        location,
                        columns,
                        divisor: usize::from(s.value.rate == Rate::Instance),
                    });
                    location += columns;
                }
                Kind::Raster(t) => out.links.push(Link {
                    transfer: t,
                    reader: id,
                    shape: s.value.shape,
                }),
                Kind::Bool(_)
                | Kind::Choice { .. }
                | Kind::Float(_)
                | Kind::Int(_)
                | Kind::Binary(_)
                | Kind::Call(_) => (),
            }
        }
        // Portable minimum for ES 3.0. No varying packing in this profile.
        if profile == Profile::WebGl2 && (location > 16 || out.links.len() > 15) {
            return Err(format!(
                "webgl2 portable interface exceeded: {location}/16 attribute and {}/15 varying slots",
                out.links.len()
            ));
        }
        out.uses = uses;
        Ok(out)
    }

    pub fn describe(&self, profile: Profile, clip: usize) -> String {
        let target = if profile == Profile::WebGl2 {
            "webgl2"
        } else {
            "logical"
        };
        let mut text = format!("interface {target} triangle\nvertex position = %{clip}\n");
        for a in &self.attributes {
            text.push_str(&format!(
                "attribute {} columns {} divisor {} = %{}\n",
                a.location, a.columns, a.divisor, a.input
            ));
        }
        for (i, (id, stages)) in self.uniforms.iter().enumerate() {
            text.push_str(&format!("uniform {i} = %{id} {}\n", stages.label()));
        }
        for (i, link) in self.links.iter().enumerate() {
            let t = link.transfer;
            text.push_str(&format!(
                "varying {i} {} {} {} / {} vertex %{} -> fragment %{}\n",
                t.path,
                link.shape,
                t.mode.name(),
                t.location(),
                t.source,
                link.reader
            ));
        }
        text
    }
}

fn validate_webgl(step: &Step) -> Result<(), String> {
    let id = step.value.id;
    if let Kind::Raster(t) = &step.kind {
        match t.mode {
            Mode::Linear => {
                return Err(format!(
                    "webgl2 %{} {} requires screen-linear interpolation, no equivalent lowering available. Choose perspective only if its interpolation is acceptable.",
                    id, t.path
                ));
            }
            Mode::Flat => {
                return Err(format!(
                    "webgl2 %{} {} requires first logical vertex, provoking vertex remap unavailable. If the value is constant across the draw, bind it as a draw input instead.",
                    id, t.path
                ));
            }
            Mode::Perspective => (),
        }
    }
    match step.value.shape {
        Shape::Matrix(1, _) | Shape::Matrix(_, 1) | Shape::Vector(1) => Err(format!(
            "webgl2 %{id} cannot represent {} directly. Use a scalar or dimensions from 2 through 4.",
            step.value.shape
        )),
        Shape::Bool if matches!(step.kind, Kind::Input(_)) => Err(format!(
            "webgl2 %{id} has no Boolean input binding. Compare a numeric input instead."
        )),
        Shape::Int => Err(format!(
            "webgl2 %{id} requires a proven integer width, Int projection unavailable. Keep integer operations on the host."
        )),
        _ => Ok(()),
    }
}
