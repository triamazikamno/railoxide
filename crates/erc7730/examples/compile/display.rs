use alloy::dyn_abi::DynSolType;
use erc7730::plan::{Binding, Field, Format, Formatter, Item, Iteration, Part, Step, Visibility};
use eyre::{OptionExt, Result, WrapErr, ensure, eyre};
use serde::Deserialize;
use serde_json::Value;

use crate::{binding::Scope, constant, formatter};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Rule {
    #[serde(rename = "$id")]
    _id: Option<String>,
    intent: String,
    interpolated_intent: Option<String>,
    fields: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    #[serde(rename = "$id")]
    _id: Option<String>,
    label: Option<String>,
    iteration: Option<Iteration>,
    path: Option<String>,
    fields: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    #[serde(rename = "$id")]
    _id: Option<String>,
    label: String,
    path: Option<String>,
    value: Option<String>,
    format: Option<String>,
    params: Option<Value>,
    #[serde(default)]
    visible: Visibility,
    separator: Option<String>,
    encryption: Option<Encryption>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Encryption {
    scheme: String,
    plaintext_type: String,
    fallback_label: String,
}

pub(super) fn compile(
    doc: &Value,
    key: &str,
    root: &Scope<'_>,
    shape: u16,
    rule: &Value,
) -> Result<Format> {
    let rule = Rule::deserialize(rule)?;
    ensure!(!rule.intent.is_empty(), "missing intent");
    let mut plan = Plan {
        doc,
        root,
        bindings: Vec::new(),
    };
    let fields = plan.fields(root, rule.fields)?;
    let interpolation =
        plan.interpolate(rule.interpolated_intent.as_deref().unwrap_or_default())?;
    Ok(Format {
        signature: key.into(),
        shape,
        intent: rule.intent,
        interpolation,
        fields,
    })
}

struct Plan<'a> {
    doc: &'a Value,
    root: &'a Scope<'a>,
    bindings: Vec<Binding>,
}

impl Plan<'_> {
    fn fields(&mut self, scope: &Scope<'_>, fields: Vec<Value>) -> Result<Vec<Field>> {
        fields
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                self.field(scope, f)
                    .wrap_err_with(|| format!("fields[{i}]"))
            })
            .collect()
    }

    fn field(&mut self, scope: &Scope<'_>, field: Value) -> Result<Field> {
        if field.get("fields").is_some() {
            let group: Group = serde_json::from_value(field)?;
            let child = group.path.map(|p| scope.group(self.root, &p)).transpose()?;
            return Ok(Field::Group {
                scope: child.as_ref().map(Scope::binding),
                fields: self.fields(child.as_ref().unwrap_or(scope), group.fields)?,
                label: group.label,
                iteration: group.iteration,
            });
        }
        let row: Row = serde_json::from_value(field)?;
        let (binding, ty) = match (row.path, row.value) {
            (Some(path), None) => scope.resolve(self.root, &path)?,
            (None, Some(text)) => (
                Binding::Constant(constant(self.doc, &text)?),
                DynSolType::String,
            ),
            _ => return Err(eyre!("expected exactly one of path or value")),
        };
        let formatter = formatter::compile(
            row.format.as_deref(),
            row.params.as_ref(),
            self.doc,
            |key, path| {
                let (param, t) = scope.resolve(self.root, path)?;
                ensure!(parameter_type(key, &t), "invalid {key} {path} of type {t}");
                ensure!(
                    expansions(&param) <= expansions(&binding),
                    "unbound array index in {key} {path}"
                );
                Ok(param)
            },
        )?;
        ensure!(
            supports(&formatter, &ty),
            "invalid type {ty} for {:?}",
            row.format
        );
        let encrypted_fallback = row
            .encryption
            .map(|e| {
                ensure!(
                    ty == DynSolType::FixedBytes(32)
                        && matches!(formatter, Formatter::TokenAmount(_))
                        && e.scheme == "fhevm"
                        && e.plaintext_type == "uint64",
                    "unsupported encryption"
                );
                Ok::<_, eyre::Report>(e.fallback_label)
            })
            .transpose()?;
        let separator = row.separator.as_deref().map(separator).transpose()?;
        self.bindings.push(binding.clone());
        Ok(Field::Item(Box::new(Item {
            label: row.label,
            binding,
            formatter,
            visibility: row.visible,
            encrypted_fallback,
            separator,
        })))
    }

    fn interpolate(&self, mut text: &str) -> Result<Vec<Part>> {
        let mut parts = Vec::new();
        while let Some((before, rest)) = text.split_once('{') {
            ensure!(!before.contains('}'), "unmatched interpolation delimiter");
            if !before.is_empty() {
                parts.push(Part::Text(before.into()));
            }
            let (path, after) = rest.split_once('}').ok_or_eyre("unclosed interpolation")?;
            let (binding, _) = self.root.resolve(self.root, path)?;
            let mut candidates = self
                .bindings
                .iter()
                .enumerate()
                .filter(|(_, b)| **b == binding);
            let (index, _) = candidates
                .next()
                .ok_or_else(|| eyre!("missing interpolated field {path}"))?;
            ensure!(
                candidates.next().is_none(),
                "ambiguous interpolated field {path}"
            );
            parts.push(Part::Field(index.try_into()?));
            text = after;
        }
        ensure!(!text.contains('}'), "unmatched interpolation delimiter");
        if !text.is_empty() {
            parts.push(Part::Text(text.into()));
        }
        Ok(parts)
    }
}

fn separator(text: &str) -> Result<(String, String)> {
    let (before, after) = text
        .split_once("{index}")
        .ok_or_eyre("missing separator index")?;
    ensure!(
        !before.contains(['{', '}']) && !after.contains(['{', '}']),
        "invalid separator"
    );
    Ok((before.into(), after.into()))
}

fn expansions(binding: &Binding) -> usize {
    match binding {
        Binding::Argument(steps) => steps.iter().filter(|s| **s == Step::Each).count(),
        _ => 0,
    }
}

// These are display inputs, not ABI acceptance rules. The registry also uses
// packed asset IDs and byte slices, e.g. the last 20 bytes of an integer.
fn parameter_type(key: &str, ty: &DynSolType) -> bool {
    use DynSolType as T;
    match key {
        "chainIdPath" | "amountPath" => matches!(ty, T::Uint(_)),
        "tokenPath" => matches!(ty, T::Address | T::Bytes | T::FixedBytes(_) | T::Uint(_)),
        "keyPath" => matches!(ty, T::Address | T::Uint(_)),
        _ => matches!(ty, T::Address),
    }
}

const fn supports(formatter: &Formatter, ty: &DynSolType) -> bool {
    use DynSolType as T;
    use Formatter as F;
    match formatter {
        F::Unspecified | F::Raw => true,
        F::Calldata(_) => matches!(ty, T::Bytes),
        F::Permit2Expiration => matches!(ty, T::Uint(48)),
        F::WyvernExpiration => matches!(ty, T::Uint(256)),
        F::Amount | F::ChainId | F::Duration | F::NftName(_) => matches!(ty, T::Uint(_)),
        F::TokenAmount(_) | F::Unit { .. } | F::Timestamp => {
            matches!(ty, T::Uint(_) | T::Int(_) | T::Bytes | T::FixedBytes(_))
        }
        F::Enum(_) => matches!(ty, T::Bool | T::Uint(_) | T::Bytes | T::FixedBytes(_)),
        F::TokenTicker(_) | F::AddressName { .. } => matches!(
            ty,
            T::Address | T::Uint(_) | T::String | T::Bytes | T::FixedBytes(_)
        ),
    }
}
