use alloy::{hex, primitives::U256};

use crate::plan::{self, Iteration, Literal, Visibility};

use super::{Failure, Field, Value, binding::Context};

pub(super) fn expand(
    context: &Context<'_>,
    plan: &'static [plan::Field],
    remaining: &mut usize,
) -> Result<Vec<Field>, Failure> {
    let mut fields = Expansion {
        context,
        remaining,
        index: 0,
        output: Vec::new(),
    };
    fields.group(plan, None, false)?;
    Ok(fields.output)
}

struct Expansion<'a> {
    context: &'a Context<'a>,
    remaining: &'a mut usize,
    index: usize,
    output: Vec<Field>,
}

impl Expansion<'_> {
    fn group(
        &mut self,
        plan: &'static [plan::Field],
        group: Option<&'static str>,
        bundled: bool,
    ) -> Result<(), Failure> {
        let start = self.output.len();
        let mut width = None;
        for field in plan {
            let before = self.output.len();
            self.field(field, group)?;
            if bundled {
                let count = self.output.len() - before;
                if count != *width.get_or_insert(count) {
                    return Err(Failure::Binding);
                }
            }
        }
        if bundled {
            // Fields expanded in declaration order. Stable sorting interleaves
            // equal positions without disturbing the order within a bundle.
            self.output[start..].sort_by(|a, b| a.indices.cmp(&b.indices));
        }
        Ok(())
    }

    fn field(
        &mut self,
        field: &'static plan::Field,
        group: Option<&'static str>,
    ) -> Result<(), Failure> {
        match field {
            plan::Field::Group {
                label,
                fields,
                iteration,
                scope,
            } => {
                // A tuple-array scope repeats its field group per element.
                let bundled = match iteration {
                    Some(mode) => *mode == Iteration::Bundled,
                    None => {
                        matches!(scope, Some(plan::Binding::Argument(path)) if path.contains(&plan::Step::Each))
                    }
                };
                self.group(fields, label.as_deref(), bundled)
            }
            plan::Field::Item(item) => self.item(item, group),
        }
    }

    fn item(
        &mut self,
        item: &'static plan::Item,
        group: Option<&'static str>,
    ) -> Result<(), Failure> {
        let index = self.index;
        self.index += 1;
        self.context
            .visit(&item.binding, &mut Vec::new(), |value, indices| {
                *self.remaining = self.remaining.checked_sub(1).ok_or(Failure::Fields)?;
                let visible = visibility(&item.visibility, value, self.context.call.chain_id)?;
                let asset = self.context.asset(&item.formatter, value, indices)?;
                self.output.push(Field {
                    item,
                    group,
                    index,
                    indices: indices.to_vec(),
                    visible,
                    value: value.clone(),
                    asset,
                    child: None,
                });
                Ok(())
            })
    }
}

fn visibility(rule: &Visibility, value: &Value, chain_id: u64) -> Result<bool, Failure> {
    let matches = |values: &[Literal]| values.iter().any(|literal| equal(value, literal));
    match rule {
        Visibility::RequireCurrentChain if value.uint() != Some(U256::from(chain_id)) => {
            Err(Failure::Condition)
        }
        Visibility::RequireCurrentChain | Visibility::Always | Visibility::Optional => Ok(true),
        Visibility::MustMatch(allowed) if !matches(allowed) => Err(Failure::Condition),
        Visibility::MustMatch(_) | Visibility::Never => Ok(false),
        Visibility::IfNotIn(hidden) => Ok(!matches(hidden)),
    }
}

fn equal(value: &Value, literal: &Literal) -> bool {
    match (value, literal) {
        (Value::Bool(v), Literal::Bool(b)) => v == b,
        (_, Literal::Number(n)) => value.uint() == Some(U256::from(*n)),
        (Value::String(v), Literal::Text(s)) => v == s,
        (Value::Address(a), Literal::Text(s)) => s.parse().ok() == Some(*a),
        (Value::Bytes(bytes), Literal::Text(s)) => {
            hex::decode(s).is_ok_and(|v| bytes.as_ref() == v)
        }
        (Value::FixedBytes(bytes, len), Literal::Text(s)) => {
            hex::decode(s).is_ok_and(|v| bytes[..usize::from(*len)] == v)
        }
        (Value::Uint(n, _), Literal::Text(s)) => s.parse().ok() == Some(*n),
        _ => false,
    }
}
