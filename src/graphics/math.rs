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
    pub fn binary(self, op: &str, rhs: Self) -> Result<Self, String> {
        use Shape::*;
        match (self, op, rhs) {
            (a, "+" | "-", b) if a == b => Ok(a),
            (Int, "*" | "/", Int) => Ok(Int),
            (Float, "*", b) if b != Int => Ok(b),
            (a, "*" | "/", Float) if a != Int => Ok(a),
            (Vector(n), "*" | "/", Vector(m)) if n == m => Ok(self),
            (Matrix(r, c), "*", Matrix(k, n)) if c == k => Ok(Matrix(r, n)),
            (Matrix(r, c), "*", Vector(k)) if c == k => Ok(Vector(r)),
            (Vector(r), "*", Matrix(1, c)) => Ok(Matrix(r, c)),
            _ => Err(format!("incompatible graphics operands {self} {op} {rhs}")),
        }
    }

    pub fn intrinsic(name: &str, args: &[Self]) -> Result<Self, String> {
        use Shape::*;
        match (name, args) {
            ("normalize", [v @ Vector(_)]) => Ok(*v),
            ("dot", [Vector(n), Vector(m)]) if n == m => Ok(Float),
            ("max", [a, b]) if a == b && !matches!(a, Matrix(..)) => Ok(*a),
            _ => Err(format!("incompatible arguments to {name}: {args:?}")),
        }
    }
}
