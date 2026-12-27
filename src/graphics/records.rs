//! Records stay logical. Only their individual live leaves become GPU resources.
use super::*;
use std::rc::Rc;

#[derive(Clone)]
pub(super) enum Data {
    Leaf(Value),
    Record(Rc<Record>),
}

pub(super) struct Record {
    name: String,
    fields: BTreeMap<String, Data>,
}

impl Data {
    pub fn leaf(&self) -> Result<Value, String> {
        match self {
            Self::Leaf(v) => Ok(*v),
            Self::Record(r) => Err(format!("select a field of {}", r.name)),
        }
    }

    pub fn field(&self, name: &str) -> Result<Self, String> {
        let Self::Record(r) = self else {
            return Err(format!("expected record for field {name}"));
        };
        r.fields
            .get(name)
            .cloned()
            .ok_or_else(|| format!("unknown field {}.{name}", r.name))
    }

    pub fn check(&self, module: &Module, ty: &Type) -> Result<(), String> {
        match self {
            Self::Leaf(v) if module.shape(ty)? == v.shape => Ok(()),
            Self::Record(r) if matches!(ty,Type::Custom(n) if *n==r.name) => Ok(()),
            _ => Err(format!("expected {ty}, found {}", self.label())),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Leaf(v) => v.shape.to_string(),
            Self::Record(r) => r.name.clone(),
        }
    }

    pub fn map(
        &self,
        path: &str,
        apply: &mut impl FnMut(&str, Value) -> Result<Value, String>,
    ) -> Result<Self, String> {
        match self {
            Self::Leaf(v) => apply(path, *v).map(Self::Leaf),
            Self::Record(r) => {
                let mut fields = BTreeMap::new();
                for (key, value) in &r.fields {
                    let child = format!("{path}.{key}");
                    fields.insert(key.clone(), value.map(&child, apply)?);
                }
                Ok(Self::Record(Rc::new(Record {
                    name: r.name.clone(),
                    fields,
                })))
            }
        }
    }
}

impl Module {
    pub fn record(&self, name: &str, fields: BTreeMap<String, Data>) -> Result<Data, String> {
        let schema = self
            .records
            .get(name)
            .ok_or_else(|| format!("unknown graphics record {name}"))?;
        for (field, ty) in &schema.fields {
            let value = fields
                .get(field)
                .ok_or_else(|| format!("missing field {name}.{field}"))?;
            value
                .check(self, ty)
                .map_err(|e| format!("{name}.{field}: {e}"))?;
        }
        if fields.len() != schema.fields.len() {
            return Err(format!("unexpected field in {name}"));
        }
        Ok(Data::Record(Rc::new(Record {
            name: name.into(),
            fields,
        })))
    }

    pub fn input(
        &self,
        plan: &mut Plan,
        name: &str,
        ty: &Type,
        rate: Rate,
    ) -> Result<Data, String> {
        let record = match ty {
            Type::Custom(n) => self.records.get(n),
            _ => None,
        };
        let Some(r) = record else {
            return plan.input(self.shape(ty)?, rate, name).map(Data::Leaf);
        };
        let mut fields = BTreeMap::new();
        for (field, ty) in &r.fields {
            let path = format!("{name}.{field}");
            fields.insert(field.clone(), self.input(plan, &path, ty, rate)?);
        }
        self.record(&r.name, fields)
    }

    // Bound the *expanded* data, including repeated uses of a nested type.
    pub fn validate_record(
        &self,
        name: &str,
        depth: usize,
        budget: &mut usize,
    ) -> Result<(), String> {
        if depth >= 32 {
            return Err(format!("recursive or deeply nested graphics record {name}"));
        }
        let schema = &self.records[name];
        if schema.fields.is_empty()
            || schema.union
            || schema.coll
            || schema.pack
            || !schema.type_params.is_empty()
        {
            return Err(format!("expected plain nonempty graphics struct {name}"));
        }
        let mut seen = std::collections::BTreeSet::new();
        for (key, ty) in &schema.fields {
            *budget = budget
                .checked_sub(1)
                .ok_or("graphics record exceeds 1024 fields")?;
            if !seen.insert(key) {
                return Err(format!("duplicate field {name}.{key}"));
            }
            match ty {
                Type::Custom(n) if self.records.contains_key(n) => {
                    self.validate_record(n, depth + 1, budget)?
                }
                _ => {
                    self.shape(ty)?;
                }
            }
        }
        Ok(())
    }
}
