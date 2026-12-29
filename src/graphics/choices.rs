//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Structured choices share the parent plan and expression budget.
use super::*;

impl Eval<'_> {
    pub(super) fn choice(
        &mut self,
        predicate: Value,
        yes: impl FnOnce(&mut Self) -> Result<Data, String>,
        no: impl FnOnce(&mut Self) -> Result<Data, String>,
    ) -> Result<Data, String> {
        if predicate.shape != Shape::Bool {
            return Err(format!(
                "expected a Bool condition, found {}. Compare scalar values",
                predicate.shape
            ));
        }
        if self.plan.guards.len() >= 32 {
            return Err(
                "graphics choice nesting exceeds 32. Split the decision on the host".into(),
            );
        }
        self.plan.guards.push(predicate);
        let start = self.plan.cursor();
        let taken = yes(self)?.leaf()?;
        let split = self.plan.cursor();
        let fallback = no(self)?.leaf()?;
        self.plan.guards.pop();
        if taken.shape != fallback.shape {
            return Err(format!(
                "choice results differ: {} and {}. Return the same shape from both arms",
                taken.shape, fallback.shape
            ));
        }
        let location = self
            .stack
            .last()
            .and_then(|d| d.span)
            .map(|s| (s.line, s.column));
        self.plan
            .pure(
                taken.shape,
                plan::Kind::Choice {
                    start,
                    split,
                    location,
                },
                &[predicate, taken, fallback],
            )
            .map(Data::Leaf)
    }

    pub(super) fn match_value(
        &mut self,
        subject: Value,
        arms: &[MatchArm],
        scope: &Scope,
    ) -> Result<Data, String> {
        if !matches!(subject.shape, Shape::Bool | Shape::Int | Shape::Float) {
            return Err("select a scalar graphics match subject".into());
        }
        // Complementary Boolean literals cover the domain without a wildcard.
        if let [a, b] = arms
            && let (Pattern::Literal(Expr::Bool(first)), Pattern::Literal(Expr::Bool(last))) =
                (&a.pattern, &b.pattern)
            && first != last
            && a.guard.is_none()
            && b.guard.is_none()
        {
            let (yes, no) = if *first { (a, b) } else { (b, a) };
            return self.choice(
                subject,
                |ev| ev.expr(&yes.body, scope),
                |ev| ev.expr(&no.body, scope),
            );
        }
        self.arms(subject, arms, scope)
    }

    fn arms(&mut self, subject: Value, arms: &[MatchArm], scope: &Scope) -> Result<Data, String> {
        let Some((arm, rest)) = arms.split_first() else {
            return Err("incomplete graphics match. Add a final _ => value arm".into());
        };
        let mut local = scope.clone();
        let test = match &arm.pattern {
            Pattern::Binding(name) => {
                local.insert(name.clone(), Data::Leaf(subject));
                None
            }
            Pattern::Wildcard => None,
            Pattern::Literal(literal) if arm.guard.is_none() => {
                let other = self.expr(literal, scope)?.leaf()?;
                let op = BinaryOpKind::Eq;
                subject.shape.binary(op, other.shape)?;
                Some(
                    self.plan
                        .pure(Shape::Bool, plan::Kind::Binary(op), &[subject, other])?,
                )
            }
            _ => {
                return Err(
                    "use a scalar literal, guarded binding or wildcard in a graphics match".into(),
                );
            }
        };
        let predicate = match &arm.guard {
            Some(guard) => Some(self.expr(guard, &local)?.leaf()?),
            None => test,
        };
        let Some(predicate) = predicate else {
            if !rest.is_empty() {
                return Err(
                    "unreachable graphics match arm. Put the unconditional arm last".into(),
                );
            }
            return self.expr(&arm.body, &local);
        };
        self.choice(
            predicate,
            |ev| ev.expr(&arm.body, &local),
            |ev| ev.arms(subject, rest, scope),
        )
    }
}
