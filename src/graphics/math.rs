use crate::ast::BinaryOpKind;
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Function {
    Normalize,
    Dot,
    Length,
    Cross,
    Reflect,
    Mix,
    Clamp,
    Max,
}
impl Function {
    pub fn name(self) -> &'static str {
        match self {
            Self::Normalize => "normalize",
            Self::Dot => "dot",
            Self::Length => "length",
            Self::Cross => "cross",
            Self::Reflect => "reflect",
            Self::Mix => "mix",
            Self::Clamp => "clamp",
            Self::Max => "max",
        }
    }
}
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Shape {
    Bool,
    Float,
    Int,
    Vector(usize),
    Matrix(usize, usize),
}

impl fmt::Display for Shape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool => write!(f, "Bool"),
            Self::Float => write!(f, "Float32"),
            Self::Int => write!(f, "Int"),
            Self::Vector(n) => write!(f, "Vector<Float32,{n}>"),
            Self::Matrix(r, c) => write!(f, "Matrix<Float32,{r},{c}>"),
        }
    }
}

impl Shape {
    pub fn binary(self, op: BinaryOpKind, rhs: Self) -> Result<Self, String> {
        use BinaryOpKind::{Add, Div, Mul, Sub};
        use Shape::*;
        match (self, op, rhs) {
            (
                Float | Int,
                BinaryOpKind::Gt | BinaryOpKind::Lt | BinaryOpKind::Ge | BinaryOpKind::Le,
                b,
            ) if self == b => Ok(Bool),
            (Float | Int | Bool, BinaryOpKind::Eq | BinaryOpKind::Neq, b) if self == b => Ok(Bool),
            (Bool, _, _) | (_, _, Bool) => {
                Err(format!("invalid graphics operands {self} {op} {rhs}"))
            }
            (a, Add | Sub, b) if a == b => Ok(a),
            (Int, Mul | Div, Int) => Ok(Int),
            (Float, Mul, b) if b != Int => Ok(b),
            (a, Mul | Div, Float) if a != Int => Ok(a),
            (Vector(n), Mul | Div, Vector(m)) if n == m => Ok(self),
            (Matrix(r, c), Mul, Matrix(k, n)) if c == k => Ok(Matrix(r, n)),
            (Matrix(r, c), Mul, Vector(k)) if c == k => Ok(Vector(r)),
            (Vector(r), Mul, Matrix(1, c)) => Ok(Matrix(r, c)),
            _ => Err(format!("incompatible graphics operands {self} {op} {rhs}")),
        }
    }

    pub fn intrinsic(function: Function, args: &[Self]) -> Result<Self, String> {
        use Shape::*;
        let name = function.name();
        match (function, args) {
            (Function::Normalize, [v @ Vector(_)]) => Ok(*v),
            (Function::Dot, [Vector(n), Vector(m)]) if n == m => Ok(Float),
            (Function::Length, [Vector(_)]) => Ok(Float),
            (Function::Cross, [Vector(3), Vector(3)]) => Ok(Vector(3)),
            (Function::Reflect, [v @ Vector(n), Vector(m)]) if n == m => Ok(*v),
            (Function::Mix, [a @ (Float | Vector(_)), b, Float]) if a == b => Ok(*a),
            (Function::Clamp, [v @ (Float | Vector(_)), Float, Float]) => Ok(*v),
            (Function::Max, [a, b]) if a == b && !matches!(a, Matrix(..) | Bool) => Ok(*a),
            _ => Err(format!("incompatible arguments to {name}: {args:?}")),
        }
    }
}
