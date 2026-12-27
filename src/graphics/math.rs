use crate::ast::BinaryOpKind;
#[derive(Clone, Copy)]
pub(super) enum Function {
    Normalize,
    Dot,
    Max,
}
impl Function {
    pub fn name(self) -> &'static str {
        match self {
            Self::Normalize => "normalize",
            Self::Dot => "dot",
            Self::Max => "max",
        }
    }
}
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    Float,
    Int,
    Vector(usize),
    Matrix(usize, usize),
}

impl fmt::Display for Shape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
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
            (Function::Max, [a, b]) if a == b && !matches!(a, Matrix(..)) => Ok(*a),
            _ => Err(format!("incompatible arguments to {name}: {args:?}")),
        }
    }
}
