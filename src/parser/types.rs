// ── Type Parser ────────────────────────────────────────────────────────
// 2026-07-12: Phase 1.4 — Parse Briev type annotations.
// Flat code: each function is max 2 levels of nesting.

use super::helpers::Parser;
use crate::ast::{BitRange, Dimension, Expr, Type};
use crate::errors::SyntaxError;
use crate::lexer::Token;

impl<'a> Parser<'a> {
    /// Parse a type annotation.
    /// 2026-07-16: Bits-thesis — all type names are Token::Identifier.
    /// Dispatch on identifier string, not token variant.
    pub fn parse_type(&mut self) -> Result<Type, SyntaxError> {
        self.parse_type_with_dimension_expressions(true)
    }

    /// 2026-12-19 (#317): parse the head of an ungrouped return type.
    ///
    /// A bracket expression immediately after the head (`-> Int[N * 2]`) is
    /// an existing contract bracket, not an array extent. Formula-sized array
    /// returns use the grouped type syntax: `-> (Int[N * 2])`.
    pub(crate) fn parse_return_type_head(&mut self) -> Result<Type, SyntaxError> {
        self.parse_type_with_dimension_expressions(false)
    }

    fn parse_type_with_dimension_expressions(
        &mut self,
        allow_expr_dims: bool,
    ) -> Result<Type, SyntaxError> {
        // 2026-12-18 (#274): `&T` is a mutable pointer type; `&T[N]` is a
        // fixed-length slice sugar over `Slice<T>`. The same `&` already
        // appears in expression position for address-of, so type position is
        // the only place this prefix can occur.
        if self.eat(&Token::Ampersand) {
            // The inner head shares this level's bracket policy: an ungrouped
            // `-> &Int[N * 2]` stays pointer-return-plus-contract, while the
            // grouped `-> (&Int[N * 2])` carries a fixed-slice extent.
            let inner = self.parse_type_with_dimension_expressions(allow_expr_dims)?;
            return Ok(ampersand_type(inner));
        }
        // 2026-08-22 (Phase 5, SPEC §8.6): `dyn TraitName` — a trait object.
        // `dyn` is contextual (no Token); recognized only in type-prefix
        // position, so identifiers named dyn elsewhere are untouched.
        if self.check_identifier("dyn") {
            if let Some(Token::Identifier(trait_name)) =
                self.tokens.get(self.pos + 1).map(|(t, _)| t)
            {
                let trait_name = trait_name.clone();
                self.pos += 2;
                return Ok(Type::Dyn(Box::new(Type::Custom(trait_name))));
            }
        }
        let base = match self.peek() {
            Some(Token::Identifier(name)) => {
                let name = name.clone();
                self.pos += 1;
                match name.as_str() {
                    // Type::int() etc. are frontend conveniences for Bits(N) + metadata.
                    "Int" => ("Int", Type::int()),
                    "UInt" | "u32" | "U32" => ("UInt", Type::Custom("UInt".into())),
                    "Float" | "Float32" | "F32" => ("Float", Type::float()),
                    "Float64" | "F64" | "Double" => ("Float64", Type::float64()),
                    "String" => ("String", Type::string()),
                    "Bool" => ("Bool", Type::bool_()),
                    "Void" => return Ok(Type::void()),
                    "Char" => ("Char", Type::char_()),
                    "Blob" => ("Blob", Type::blob()),
                    // 2026-08-03: callback/function-pointer type annotation:
                    //   fn(Int) -> Int  /  fn(Int)  (void return)
                    // Crosses an FFI boundary as an opaque function pointer.
                    "fn" => return self.parse_fn_type(),
                    _ if name.starts_with('#') => {
                        // 2026-09-11 (fundamentals doctrine, Phase A4): the
                        // CATEGORY hashwords are RETIRED — hard error, no
                        // alias. The fundamental name is both the base type
                        // and the protocol: write `Float`, `String<UTF8>`.
                        // Target protocols (#System, #Web, #Link) are a
                        // different mechanism — they pass through verbatim.
                        const RETIRED: &[&str] = &[
                            "Int", "UInt", "Float", "String", "Bool", "Char", "Blob", "Bit",
                            "Data", "Bits",
                        ];
                        let bare = name.trim_start_matches('#');
                        if RETIRED.contains(&bare) {
                            return self.error_at_current(&format!(
                                "#{} is retired — write {}{}",
                                bare,
                                bare,
                                "; the fundamental name is both the base type and the protocol"
                            ));
                        }
                        return Ok(Type::Custom(name));
                    }
                    _ => {
                        // Unknown name — delegate to parse_named_type_body
                        // (handles Ptr<T>, Foo<T>, .ext suffixes, Custom types)
                        let ty = self.parse_named_type_body(&name, allow_expr_dims)?;
                        return Ok(ty);
                    }
                }
            }
            Some(Token::LParen) => return self.parse_tuple_type(),
            _ => return self.error_at_current("expected type"),
        };
        // 2026-08-25 (sized scalars, user decision): `Int<8>` / `UInt<8>` /
        // `Bool<1>` — angle brackets are compile-time type-level
        // specialization (delimiter contract, SPEC): here a bit-width
        // specialization of the primitive. Produces the Constrained type the
        // hardware lowering already maps to iN. Primitives take no generic
        // args, so `<` in type position here is unambiguous.
        let prim_name = base.0;
        if matches!(prim_name, "Int" | "UInt" | "Bool") && self.check(&Token::Lt) {
            if let Some(Token::Integer(w)) = self.peek_next() {
                let w = *w as usize;
                if w == 0 || w > 64 {
                    return self.error_at_current("width in Int<N>/UInt<N> must be 1..=64");
                }
                if prim_name == "Bool" && w != 1 {
                    return self.error_at_current("Bool<1> is the only valid Bool width");
                }
                self.pos += 2; // consume '<' and the width literal
                if !self.eat_type_close() {
                    return self.error_at_current("expected '>' after the width");
                }
                let base_ty = match prim_name {
                    "Int" => Type::int(),
                    "UInt" => Type::Custom("UInt".into()),
                    _ => Type::bool_(),
                };
                return self.parse_array_suffix(
                    Type::Constrained(Box::new(base_ty), BitRange::Single(w)),
                    allow_expr_dims,
                );
            }
        }
        // 2026-09-11 (fundamentals doctrine, Phase A): `Float<Posit>` /
        // `String<C_String>` / `Char<ASCII>` — the fundamental IS the
        // protocol, so the variant rides on the type in angle brackets
        // (replaces `Float<Posit>`). Produces Applied(fundamental, [variant])
        // which the casting graph peels to (category, variant).
        if matches!(prim_name, "Float" | "String" | "Char") && self.check(&Token::Lt) {
            if let Some(Token::Identifier(variant)) = self.peek_next() {
                let variant = variant.clone();
                self.pos += 2; // consume '<' and the variant identifier
                if !self.eat_type_close() {
                    return self.error_at_current("expected '>' after the protocol variant");
                }
                return self.parse_array_suffix(
                    Type::Applied(prim_name.to_string(), vec![Type::Custom(variant)]),
                    allow_expr_dims,
                );
            }
        }
        // 2026-08-05 (Phase 3): free-form dot-extension type suffixes
        // (`String.c`, `Int.c.sso`) are removed; host/target qualifiers live
        // in configured GLUE bindings and protocol variants (SPEC §8.7).
        // 2026-07-25: Array syntax: Int[1024] → Type::Vector.
        // 2026-08-07: MULTI-dim — `T[M][N]` accumulates dimensions into one
        // `Type::Vector(inner, [M, N])` (the `Matrix<T, Rows, Cols>` enabler,
        // SPEC §16.6).
        // 2026-07-31: `[` is an array suffix ONLY when the next token is an
        // integer literal (`Int[8]`) or an identifier directly followed by
        // `]` (`T[N]` generic array). A contract bracket (`-> Int [b != 0]`)
        // is left for parse_contract.
        // 2026-11-20 (wave-6 W6-2, index types): `u32 in xs` — an index
        // VALUE statically bound to collection `xs` (Goose-borrowed; SPEC
        // §15-analog). Only unsigned scalar spellings form index types; the
        // element type rides in the IndexIn for diagnostics. Parsed here —
        // before the array suffix loop — so `u32 in xs` never misparses as
        // an array of u32.
        // 2026-12-06 (typed-asm plan C1): `Int in lo..hi` — a RANGE-bound
        // value (Zig's Log2Int end state). The bound is a FACT about a value,
        // not a second representation, so it reuses Constrained: codegen
        // erases it to the carrier, arithmetic returns the plain carrier (a
        // sum of bounded values is not bounded), and only the places that
        // reason about range read the bound.
        if let Some(bound_ty) = self.try_parse_numeric_range(&prim_name)? {
            return Ok(bound_ty);
        }
        if matches!(&prim_name[..], "UInt" | "u32" | "U32")
            && self
                .peek()
                .map(|t| matches!(t, Token::Identifier(n) if n == "in"))
                .unwrap_or(false)
        {
            self.pos += 1; // consume the identifier `in`
            let Some(Token::Identifier(coll)) = self.peek().map(|t| t.clone()) else {
                return self.error_at_current("expected the collection name after `in`");
            };
            self.pos += 1;
            return Ok(Type::IndexIn(coll, Box::new(Type::Custom("UInt".into()))));
        }
        let mut dims: Vec<Dimension> = Vec::new();
        while let Some(dim) = self.try_parse_array_dimension(allow_expr_dims)? {
            dims.push(dim);
        }
        if !dims.is_empty() {
            // 2026-08-22 (Phase 3): a union of array members — `Int[4] | Float[8]`.
            let first = Type::Vector(Box::new(base.1), dims);
            let mut members = vec![first];
            while self.eat(&Token::Pipe) {
                members.push(self.parse_type()?);
            }
            if members.len() == 1 {
                return Ok(members.pop().unwrap_or_else(|| Type::void()));
            }
            return Ok(Type::Union(members));
        }
        // 2026-08-22 (Phase 3): structural sums — `Int | String` is an
        // anonymous union (SPEC §8.4). `|` binds loosest in type grammar;
        // operands are full types (arrays/generics included).
        let mut members = vec![base.1.clone()];
        while self.eat(&Token::Pipe) {
            members.push(self.parse_type()?);
        }
        if members.len() == 1 {
            return Ok(base.1);
        }
        Ok(Type::Union(members))
    }

    /// Parse a non-greedy sequence of array suffixes and attach it to `inner`.
    /// 2026-12-18 (#281): generic element spellings such as `Bit<8>[N]` and
    /// `Foo<T>[N]` reach this after the inner type has been consumed. Keeping
    /// one helper also prevents built-in and named element types from drifting.
    fn parse_array_suffix(
        &mut self,
        inner: Type,
        allow_expr_dims: bool,
    ) -> Result<Type, SyntaxError> {
        let mut dims: Vec<Dimension> = Vec::new();
        while let Some(dim) = self.try_parse_array_dimension(allow_expr_dims)? {
            dims.push(dim);
        }
        if dims.is_empty() {
            Ok(inner)
        } else {
            Ok(Type::Vector(Box::new(inner), dims))
        }
    }

    /// Parse one array suffix.
    ///
    /// `allow_expr_dims` is true in every unambiguous type position: the
    /// bracket content is parsed with the shared expression parser and
    /// resolved as a compile-time extent. It is false only for the head of an
    /// ungrouped return type, where an unrecognized bracket expression is an
    /// existing contract (`-> Int [b != 0]`) and must stay one; a formula
    /// return array is written `-> (Int[N * 2])`.
    fn try_parse_array_dimension(
        &mut self,
        allow_expr_dims: bool,
    ) -> Result<Option<Dimension>, SyntaxError> {
        if !self.check(&Token::LBracket) {
            return Ok(None);
        }
        self.reject_removed_entry_bracket()?;
        if allow_expr_dims {
            // `[<=N]` / `[>=M, <=N]` is a variadic rest-arity bound, parsed by
            // `parse_rest_bound` after the parameter's type. It is not an
            // array expression dimension.
            if matches!(self.peek_next(), Some(Token::Le) | Some(Token::Ge)) {
                return Ok(None);
            }
            self.pos += 1; // consume LBracket
            let expr = self.parse_expression()?;
            self.expect(Token::RBracket)?;
            return Ok(Some(dimension_from_expression(expr)));
        }
        // Ungrouped return-type head: keep the pre-#317 non-greedy lookahead
        // so `[b != 0]` and `[N * 2]` remain contract brackets.
        match self.peek_next() {
            Some(Token::Integer(_)) => {
                self.pos += 1;
                let size = match self.peek() {
                    Some(&Token::Integer(n)) => {
                        self.pos += 1;
                        n as usize
                    }
                    _ => return self.error_at_current("expected array size (integer)"),
                };
                self.expect(Token::RBracket)?;
                Ok(Some(Dimension::Anonymous(size)))
            }
            Some(Token::Identifier(_)) => {
                let after_ident = self.tokens.get(self.pos + 2).map(|(t, _)| t);
                if !matches!(after_ident, Some(Token::RBracket)) {
                    return Ok(None);
                }
                self.pos += 1;
                let dim = self.expect_identifier()?;
                self.expect(Token::RBracket)?;
                Ok(Some(Dimension::Named(dim, 0)))
            }
            _ => Ok(None),
        }
    }

    /// 2026-08-01 (Phase 2): `Type[#]` (from `-> Int [#]`) is the removed
    /// entry-point marker, NOT a named array dimension. Reject it with the
    /// same clear error as parse_contract so `defn main() -> Int [#]` fails
    /// loudly instead of producing `Int[#]` (a named dimension "#").
    fn reject_removed_entry_bracket(&mut self) -> Result<(), SyntaxError> {
        if let Some(Token::Identifier(ident)) = self.peek_next() {
            if ident == "#"
                && matches!(
                    self.tokens.get(self.pos + 2).map(|(t, _)| t),
                    Some(Token::RBracket)
                )
            {
                return Err(crate::errors::SyntaxError::InvalidStatement {
                    reason: "'[#]' entry-point syntax removed — use the entry!/args! \
                             macros (Phase 3) or write an explicit contract"
                        .to_string(),
                    span: self.current_span(),
                });
            }
        }
        Ok(())
    }

    /// Parse a named type, possibly with generic parameters or pointer prefix.
    fn parse_named_type_body(
        &mut self,
        name: &str,
        allow_expr_dims: bool,
    ) -> Result<Type, SyntaxError> {
        // Bit<N> — numeric bit width, no annotation = flexible.
        // 2026-08-15 (fundamentals): `Bit<N>` is the canonical spelling (the
        // unified bit type); `Bits<N>` and `bits<N>` are accepted aliases so
        // pre-2026-08-15 code keeps parsing. All three normalize to
        // `Type::Bits(N)`.
        if name == "Bit" || name == "Bits" || name == "bits" {
            if self.eat(&Token::Lt) {
                let bits = match self.peek() {
                    Some(&Token::Integer(n)) => {
                        self.pos += 1;
                        n as u64
                    }
                    _ => return self.error_at_current("expected bit count (integer) in Bit<N>"),
                };
                if !self.eat_type_close() {
                    return self.error_at_current("expected '>' or '>>' in Bit<N>");
                }
                return self.parse_array_suffix(Type::Bits(bits), allow_expr_dims);
            }
            return self.parse_array_suffix(Type::Bits(0), allow_expr_dims); // flexible-width Bit
        }

        // Ptr<T> / Ptr<const T> handling. `const` is a contextual token in
        // type position; consuming it here keeps the read-only pointer
        // spelling in the type grammar instead of requiring a transaction
        // or expression to exist.
        if name == "Ptr" {
            if self.eat(&Token::Lt) {
                let is_const = self.eat(&Token::Const);
                let inner = self.parse_type()?;
                if !self.eat_type_close() {
                    return self.error_at_current("expected '>' or '>>' in Ptr<T>");
                }
                return self.parse_array_suffix(
                    if is_const {
                        Type::ptr_const(inner)
                    } else {
                        Type::ptr(inner)
                    },
                    allow_expr_dims,
                );
            }
            return self.parse_array_suffix(Type::ptr(Type::bits(8)), allow_expr_dims);
        }

        // Slice<T> is a structural compiler type (pointer + element count).
        if name == "Slice" && self.eat(&Token::Lt) {
            let element = self.parse_type()?;
            if !self.eat_type_close() {
                return self.error_at_current("expected '>' or '>>' in Slice<T>");
            }
            return Ok(Type::slice(element));
        }

        // Generic type: Foo<T, U>
        if self.eat(&Token::Lt) {
            let mut args = Vec::new();
            loop {
                // 2026-07-31 (A8): a numeric generic argument is a compile-time
                // SIZE parameter (`Stack<Int, 8>`).
                let next_is_int = matches!(self.peek(), Some(Token::Integer(_)));
                if next_is_int {
                    let n = match self.peek() {
                        Some(Token::Integer(n)) => *n,
                        _ => 0,
                    };
                    self.pos += 1;
                    args.push(Type::Number(n));
                } else {
                    args.push(self.parse_type()?);
                }
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            if !self.eat_type_close() {
                return self.error_at_current("expected '>' or '>>' to close generic type");
            }
            return self.parse_array_suffix(Type::Applied(name.to_string(), args), allow_expr_dims);
        }

        // Plain custom arrays and generic element arrays share one suffix
        // rule (2026-12-18 #281): `MyStruct[1024]` and `Bit<8>[1024]` both
        // accumulate the same multi-dimensional suffix, while a following
        // contract bracket stays untouched by the non-greedy lookahead.
        self.parse_array_suffix(Type::Custom(name.to_string()), allow_expr_dims)
    }

    /// Parse a function/callback type: `fn(Int) -> Int` (or `fn(Int)` → void).
    /// 2026-08-03: crosses an FFI boundary as an opaque function pointer.
    fn parse_fn_type(&mut self) -> Result<Type, SyntaxError> {
        self.expect(Token::LParen)?;
        let mut params = Vec::new();
        if !self.check(&Token::RParen) {
            loop {
                params.push(self.parse_type()?);
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
        }
        self.expect(Token::RParen)?;
        let ret = if self.check(&Token::Arrow) {
            self.pos += 1;
            Box::new(self.parse_type()?)
        } else {
            Box::new(Type::void())
        };
        Ok(Type::Function(params, ret))
    }

    /// Parse a tuple type: (Int, String)
    fn parse_tuple_type(&mut self) -> Result<Type, SyntaxError> {
        self.pos += 1; // consume LParen
        let mut types = Vec::new();
        if !self.check(&Token::RParen) {
            loop {
                types.push(self.parse_type()?);
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
        }
        self.expect(Token::RParen)?;
        if types.len() == 1 {
            return Ok(types.into_iter().next().unwrap());
        }
        Ok(Type::Tuple(types))
    }

    /// Parse an optional type annotation: `: Type` or nothing.
    pub fn parse_optional_type(&mut self) -> Result<Option<Type>, SyntaxError> {
        if self.eat(&Token::Colon) {
            self.parse_type().map(Some)
        } else {
            Ok(None)
        }
    }

    /// Parse function return type: `-> Type`
    pub fn parse_return_type(&mut self) -> Result<Option<Type>, SyntaxError> {
        if self.eat(&Token::Arrow) {
            self.parse_type().map(Some)
        } else {
            Ok(None)
        }
    }

    /// Recognize a numeric range type (`Int in 0..64`) at the current
    /// position, consuming it when present.
    ///
    /// 2026-12-06 (typed-asm plan C1): kept separate from `parse_type` so the
    /// type grammar stays readable; the IndexIn form (`u32 in xs`) lives
    /// right after and is distinguished by the integer that follows `in`.
    fn try_parse_numeric_range(&mut self, base: &str) -> Result<Option<Type>, SyntaxError> {
        if !matches!(base, "Int" | "UInt") {
            return Ok(None);
        }
        let has_in = self
            .peek()
            .map(|t| matches!(t, Token::Identifier(n) if n == "in"))
            .unwrap_or(false);
        let bound_follows = matches!(
            self.tokens.get(self.pos + 1).map(|(t, _)| t),
            Some(Token::Integer(_))
        );
        if !has_in || !bound_follows {
            return Ok(None);
        }
        self.pos += 1; // consume the identifier `in`
        let (lo, hi) = self.parse_range_bound()?;
        let carrier = if base == "UInt" {
            Type::Custom("UInt".into())
        } else {
            Type::int()
        };
        Ok(Some(Type::Constrained(
            Box::new(carrier),
            BitRange::Range(lo, hi),
        )))
    }

    /// Parse the bound of a numeric range type: `lo..hi` (hi exclusive) or
    /// `lo..=hi` (stored exclusive as hi + 1).
    ///
    /// 2026-12-06 (typed-asm plan C1): the inclusive spelling exists because
    /// a bit-width bound is naturally "last value", while every range FACT
    /// the prover consumes is half-open — one storage form, no ambiguity.
    fn parse_range_bound(&mut self) -> Result<(usize, usize), SyntaxError> {
        let Some(&Token::Integer(lo)) = self.peek() else {
            return self.error_at_current("expected the lower bound of the range");
        };
        self.pos += 1;
        let inclusive = match self.peek() {
            Some(&Token::DotDot) => false,
            Some(&Token::DotDotEq) => true,
            _ => return self.error_at_current("expected `..` or `..=` in the range bound"),
        };
        self.pos += 1;
        let Some(&Token::Integer(hi)) = self.peek() else {
            return self.error_at_current("expected the upper bound of the range");
        };
        self.pos += 1;
        let (lo, hi) = (lo as usize, hi as usize);
        if inclusive {
            return Ok((lo, hi.saturating_add(1)));
        }
        if hi <= lo {
            return self
                .error_at_current("a range bound needs an upper bound above its lower bound");
        }
        Ok((lo, hi))
    }

    /// Parse type parameters: `<T, U>` or nothing.
    pub fn parse_type_params(&mut self) -> Result<Vec<crate::ast::top::TypeParam>, SyntaxError> {
        if self.eat(&Token::Lt) {
            let mut params = Vec::new();
            loop {
                let name = self.expect_identifier()?;
                // 2026-07-20: Optional bound: K: String or K: String
                let bound = if self.eat(&Token::Colon) {
                    Some(self.parse_type()?)
                } else {
                    None
                };
                params.push(crate::ast::top::TypeParam { name, bound });
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.expect(Token::Gt)?;
            Ok(params)
        } else {
            Ok(Vec::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::Token;
    use logos::Logos;

    fn parse_type_str(src: &str) -> Type {
        let tokens: Vec<(Token, std::ops::Range<usize>)> =
            Token::lexer(src).map(|r| (r.unwrap(), 0..0)).collect();
        let mut p = Parser::new(tokens, src);
        p.parse_type().expect("type should parse")
    }

    #[test]
    fn fn_type_annotation() {
        let t = parse_type_str("fn(Int) -> Int");
        assert!(
            matches!(t, Type::Function(params, ret) if params.len() == 1 && matches!(params[0], Type::Custom(ref n) if n == "Int") && matches!(*ret, Type::Custom(ref n) if n == "Int"))
        );
    }

    #[test]
    fn generic_element_array_type() {
        // 2026-12-18 (#281): array suffixes must apply after generic element
        // spellings, not only after bare keyword/custom names.
        let t = parse_type_str("Bit<8>[33]");
        match t {
            Type::Vector(inner, dims) => {
                assert!(matches!(*inner, Type::Bits(8)));
                assert!(matches!(dims.as_slice(), [Dimension::Anonymous(33)]));
            }
            other => panic!("expected Vector(Bits(8), [33]), got {other:?}"),
        }
    }

    #[test]
    fn multi_dim_array_type() {
        // 2026-08-07 (Phase 7): `T[M][N]` accumulates dims into one Vector —
        // the Matrix<T, Rows, Cols> enabler (SPEC §16.6).
        let t = parse_type_str("Int[2][3]");
        match t {
            Type::Vector(inner, dims) => {
                assert!(matches!(*inner, Type::Custom(ref n) if n == "Int"));
                assert_eq!(dims.len(), 2);
                assert!(matches!(dims[0], Dimension::Anonymous(2)));
                assert!(matches!(dims[1], Dimension::Anonymous(3)));
            }
            other => panic!("expected a 2-dim Vector, got {other:?}"),
        }
    }

    #[test]
    fn formula_array_dimensions_parse_with_shared_expression_ast() {
        // 2026-12-19 (#317): arithmetic extent formulas use the ordinary
        // expression parser and stay unresolved until the frontend folds
        // them against `const` declarations.
        for src in ["Int[2 + 2]", "Int[N * 2]", "Int[(N + 1) * 2]"] {
            let t = parse_type_str(src);
            let Type::Vector(inner, dims) = t else {
                panic!("{src}: expected a vector, got {t:?}");
            };
            assert!(matches!(*inner, Type::Custom(ref n) if n == "Int"));
            assert_eq!(dims.len(), 1, "{src}");
            assert!(
                matches!(dims[0], Dimension::Expression(_, 0)),
                "{src}: expected an unresolved expression dimension, got {:?}",
                dims[0]
            );
        }
    }

    #[test]
    fn multi_dim_array_named_dims() {
        // A generic base accumulates named dims too (`T[Rows][Cols]`).
        let t = parse_type_str("T[Rows][Cols]");
        match t {
            Type::Vector(_, dims) => {
                assert_eq!(dims.len(), 2);
                assert!(matches!(dims[0], Dimension::Named(ref n, _) if n == "Rows"));
                assert!(matches!(dims[1], Dimension::Named(ref n, _) if n == "Cols"));
            }
            other => panic!("expected a 2-dim Vector, got {other:?}"),
        }
    }

    #[test]
    fn fn_type_void_return_defaults() {
        let t = parse_type_str("fn(Int)");
        assert!(
            matches!(t, Type::Function(params, ret) if params.len() == 1 && matches!(*ret, Type::Void))
        );
    }

    #[test]
    fn fn_type_multi_param() {
        let t = parse_type_str("fn(Int, Float) -> Bool");
        assert!(
            matches!(t, Type::Function(params, ret) if params.len() == 2 && matches!(*ret, Type::Custom(ref n) if n == "Bool"))
        );
    }
}

#[cfg(test)]
mod index_type_parse_tests {
    use super::*;

    /// 2026-11-20 (wave-6 W6-2): `u32 in xs` parses as IndexIn(xs, UInt).
    #[test]
    fn index_in_type_parses() {
        let src = "u32 in xs";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let ty = p.parse_type().unwrap();
        assert!(
            matches!(ty, crate::ast::Type::IndexIn(_, _)),
            "expected IndexIn, got {:?}",
            ty
        );
    }

    /// 2026-12-06 (typed-asm plan C1 / INV-16): a half-open numeric range
    /// parses as the Constrained refinement — the carrier stays `Int`.
    #[test]
    fn numeric_range_type_parses_half_open() {
        let src = "Int in 0..64";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let ty = p.parse_type().unwrap();
        match ty {
            crate::ast::Type::Constrained(carrier, crate::ast::BitRange::Range(lo, hi)) => {
                assert_eq!((lo, hi), (0, 64));
                assert_eq!(carrier.as_ref(), &crate::ast::Type::int());
            }
            other => panic!("expected Constrained(Int, Range(0,64)), got {other:?}"),
        }
    }

    /// The inclusive spelling is stored half-open, so every range fact the
    /// prover consumes has one form (`hi` exclusive).
    #[test]
    fn numeric_range_inclusive_spelling_normalizes() {
        let src = "Int in 0..=63";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let ty = p.parse_type().unwrap();
        assert!(
            matches!(
                ty,
                crate::ast::Type::Constrained(_, crate::ast::BitRange::Range(0, 64))
            ),
            "`0..=63` must normalize to Range(0, 64), got {ty:?}"
        );
    }

    /// An empty or inverted bound is a parse error, never a silent unbounded
    /// type (a range that admits nothing cannot license any shift).
    #[test]
    fn numeric_range_inverted_bound_is_rejected() {
        for src in ["Int in 8..8", "Int in 9..4"] {
            let tokens = crate::lexer::tokenize(src).unwrap();
            let mut p = crate::parser::Parser::new(tokens, src);
            assert!(p.parse_type().is_err(), "`{src}` must be rejected");
        }
    }
}

/// 2026-12-19 (#317): classify a parsed bracket expression into the compact
/// dimension forms the rest of the compiler already consumes. Compound
/// expressions stay as source so a later constant edit can re-evaluate them.
fn dimension_from_expression(expr: Expr) -> Dimension {
    match expr {
        Expr::Decimal(n) if n >= 0 && usize::try_from(n).is_ok() => {
            Dimension::Anonymous(n as usize)
        }
        Expr::Identifier(name) => Dimension::Named(name, 0),
        other => Dimension::Expression(Box::new(other), 0),
    }
}

/// Map `&T` / `&T[N]` from type position to the structural pointer/slice type.
/// Kept free so every parser entry point that parses a type prefix gets the
/// same desugaring.
fn ampersand_type(inner: Type) -> Type {
    match inner {
        Type::Vector(element, dims) if !dims.is_empty() => {
            let len = match &dims[0] {
                Dimension::Anonymous(n) => Some(*n),
                Dimension::Named(_, n) | Dimension::Expression(_, n) if *n > 0 => Some(*n),
                Dimension::Named(_, _) | Dimension::Expression(_, _) => None,
            };
            let elem = if dims.len() > 1 {
                Type::Vector(element, dims[1..].to_vec())
            } else {
                *element
            };
            Type::Slice {
                element: Box::new(elem),
                len,
            }
        }
        other => Type::ptr(other),
    }
}
