//! Registry v2 comparison only. Mock names, currency units, threshold messages
//! and interpolated intents are independent of any wallet policy.

use std::collections::BTreeMap;

use alloy::primitives::{Address, U256};
use erc7730::{
    Asset, Description, Field, Operation, TextBudget, Value, format,
    plan::{Formatter, NameSource, Part},
};
use eyre::{OptionExt, Result, WrapErr, ensure, eyre};
use serde::Deserialize;
use serde_json::{Value as Json, json};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Provider {
    tokens: BTreeMap<Address, Token>,
    address_names: BTreeMap<Address, String>,
    ens_names: BTreeMap<Address, String>,
    nft_collection_names: BTreeMap<Address, String>,
}

#[derive(Debug, Deserialize)]
struct Token {
    symbol: String,
    decimals: u8,
}

pub(super) fn render(operation: &Operation, provider: &Provider) -> Result<Json> {
    let description = operation.description.as_ref().map_err(|e| eyre!("{e}"))?;
    provider.render_call(description, &mut TextBudget::default())
}

impl Provider {
    fn render_call(&self, description: &Description, budget: &mut TextBudget) -> Result<Json> {
        let format = description.format;
        let mut output = json!({"intent": budget.write(format_args!("{}", format.intent))?});
        if let Some(owner) = &description.descriptor.owner {
            output["owner"] = Json::String(budget.write(format_args!("{owner}"))?);
        }
        let rows = self.rows(description, budget)?;
        if !format.interpolation.is_empty() {
            output["interpolatedIntent"] =
                Json::String(interpolate(&format.interpolation, &rows, budget)?);
        }
        let mut fields = Vec::new();
        for (field, value) in rows {
            if field.visible {
                let label = budget.write(format_args!("{}", field.item.label))?;
                fields.push(json!({"label": label, "value": value}));
            }
        }
        output["fields"] = Json::Array(fields);
        Ok(output)
    }

    fn rows<'a>(
        &self,
        description: &'a Description,
        budget: &mut TextBudget,
    ) -> Result<Vec<(&'a Field, Json)>> {
        // The v2 schema flattens groups and omits visual separators. Retain
        // repeated labels and the leaf ordinal for array interpolation.
        let mut rows = Vec::new();
        for field in &description.fields {
            if !field.visible
                && !description
                    .format
                    .interpolation
                    .contains(&Part::Field(field.index.try_into()?))
            {
                continue;
            }
            let value = match field
                .child
                .and_then(|i| description.children[i].description.as_ref().ok())
            {
                Some(child) => self.render_call(child, budget)?,
                None => Json::String(
                    self.scalar(field, budget)
                        .wrap_err_with(|| format!("field {}", field.item.label))?,
                ),
            };
            rows.push((field, value));
        }
        Ok(rows)
    }

    fn scalar(&self, field: &Field, budget: &mut TextBudget) -> Result<String> {
        use Formatter as F;
        let value = &field.value;
        let contract = field.asset.and_then(|asset| asset.address);
        let number = || value.uint().ok_or_eyre("expected unsigned quantity");
        if let Some(label) = &field.item.encrypted_fallback {
            return Ok(budget.write(format_args!("{label}"))?);
        }
        match &field.item.formatter {
            F::Raw | F::Unspecified | F::Calldata(_) => {}
            F::AddressName {
                sources,
                sender_address,
                ..
            } => {
                return self.address(value, sources, sender_address, budget);
            }
            F::NftName(_) => {
                if let Some(name) = contract.and_then(|a| self.nft_collection_names.get(&a)) {
                    return Ok(budget.write(format_args!("{name} #{}", number()?))?);
                }
            }
            F::TokenTicker(_) => {
                if let Some(token) = contract.and_then(|a| self.tokens.get(&a)) {
                    return Ok(budget.write(format_args!("{}", token.symbol))?);
                }
            }
            F::Amount | F::TokenAmount(_) => return self.amount(field, budget),
            F::Unit {
                base,
                decimals,
                prefix,
            } => {
                ensure!(!prefix, "SI prefixes are absent from this pin");
                let scaled = format::quantity(value, *decimals).ok_or_eyre("invalid unit")?;
                return Ok(budget.write(format_args!("{scaled}{base}"))?);
            }
            F::Timestamp | F::Permit2Expiration | F::WyvernExpiration => {
                let date = format::timestamp(number()?).ok_or_eyre("timestamp out of range")?;
                return Ok(budget.write(format_args!("{date}"))?);
            }
            F::Duration => {
                return Ok(budget.write(format_args!("{}", format::duration(number()?)))?);
            }
            F::ChainId => {
                let id = number()?;
                if let Some(name) = chain_name(id) {
                    return Ok(budget.write(format_args!("{name}"))?);
                }
                return Ok(budget.write(format_args!("Chain {id}"))?);
            }
            F::Enum(values) => {
                let key = match value {
                    Value::Bool(v) => v.to_string(),
                    _ => number()?.to_string(),
                };
                let label = values.get(&key).unwrap_or(&key);
                return Ok(budget.write(format_args!("{label}"))?);
            }
        }
        Ok(budget.write(format_args!("{}", format::raw(value)))?)
    }

    fn address(
        &self,
        value: &Value,
        sources: &[NameSource],
        sender_address: &[Address],
        budget: &mut TextBudget,
    ) -> Result<String> {
        let Some(address) = value.address() else {
            return Ok(budget.write(format_args!("{}", format::raw(value)))?);
        };
        if sender_address.contains(&address) {
            return Ok(budget.write(format_args!("Sender"))?);
        }
        if let Some(name) = self.name(address, sources) {
            return Ok(budget.write(format_args!("{name}"))?);
        }
        Ok(budget.write(format_args!("{address}"))?)
    }

    fn name(&self, address: Address, sources: &[NameSource]) -> Option<&str> {
        let allowed = |source| sources.is_empty() || sources.contains(&source);
        if allowed(NameSource::Local)
            && let Some(local) = self.address_names.get(&address)
        {
            return Some(local);
        }
        if allowed(NameSource::Ens) {
            return self.ens_names.get(&address).map(String::as_str);
        }
        None
    }

    fn amount(&self, field: &Field, budget: &mut TextBudget) -> Result<String> {
        let Some((symbol, decimals)) = field.asset.as_ref().and_then(|asset| self.units(asset))
        else {
            let raw = format::quantity(&field.value, 0).ok_or_eyre("invalid amount")?;
            return Ok(budget.write(format_args!("{raw}"))?);
        };
        if let Some(message) = threshold_message(field) {
            return Ok(budget.write(format_args!("{message} {symbol}"))?);
        }
        let amount = format::quantity(&field.value, decimals).ok_or_eyre("invalid amount")?;
        Ok(budget.write(format_args!("{amount} {symbol}"))?)
    }

    fn units(&self, asset: &Asset) -> Option<(&str, u8)> {
        if let Some(address) = asset.address {
            // The v2 mock provider is keyed solely by address.
            let token = self.tokens.get(&address)?;
            return Some((&token.symbol, token.decimals));
        }
        // Native currencies exercised by the calldata fixtures, all at 18 decimals.
        let symbol = match asset.chain_id {
            1 | 10 | 130 | 4663 | 8453 | 16_942 | 42_161 | 81_457 | 560_048 | 11_155_111 => "ETH",
            14 => "FLR",
            19 => "SGB",
            56 => "BNB",
            137 => "POL",
            146 => "S",
            43_114 => "AVAX",
            _ => return None,
        };
        Some((symbol, 18))
    }
}

fn threshold_message(field: &Field) -> Option<&str> {
    let Formatter::TokenAmount(token) = &field.item.formatter else {
        return None;
    };
    let (threshold, message) = token.threshold.as_ref()?;
    (field.value.uint()? >= *threshold).then_some(message)
}

// The fixture provider has no chain table. Supply the EIP-155 names used by
// the pinned chainId fields. Descriptor-specific aliases are ordinary enums.
fn chain_name(id: U256) -> Option<&'static str> {
    Some(match u64::try_from(id).ok()? {
        1 => "Ethereum Mainnet",
        137 => "Polygon Mainnet",
        1868 => "Soneium",
        4153 => "RISE",
        8453 => "Base",
        25_363 => "Fluent",
        42_161 => "Arbitrum One",
        59_144 => "Linea",
        _ => return None,
    })
}

fn interpolate(parts: &[Part], rows: &[(&Field, Json)], budget: &mut TextBudget) -> Result<String> {
    let mut result = String::new();
    for part in parts {
        match part {
            Part::Text(text) => result.push_str(&budget.write(format_args!("{text}"))?),
            Part::Field(index) => {
                let mut separator = "";
                for (_, value) in rows
                    .iter()
                    .filter(|(field, _)| field.index == usize::from(*index))
                {
                    let text = value.as_str().ok_or_eyre("expected scalar interpolation")?;
                    result.push_str(&budget.write(format_args!("{separator}{text}"))?);
                    separator = " and ";
                }
                ensure!(
                    !separator.is_empty(),
                    "unresolved interpolation field {index}"
                );
            }
        }
    }
    Ok(result)
}

#[test]
fn nested_hex_fields_share_the_outer_text_budget() {
    use alloy::{
        primitives::{B256, Bytes, address},
        sol,
        sol_types::SolCall,
    };
    use erc7730::{Call, Failure, evaluate};

    sol! {
        function multicall(bytes[] data);
        function commitVote(bytes32 identifier, uint256 time, bytes ancillaryData, bytes32 hash);
    }
    let vote = commitVoteCall {
        identifier: B256::ZERO,
        time: U256::ZERO,
        ancillaryData: vec![0x42; 16 * 1024].into(),
        hash: B256::ZERO,
    };
    let encoded = Bytes::from(vote.abi_encode());
    let batch = |count| {
        let data = vec![encoded.clone(); count];
        evaluate(Call {
            chain_id: 1,
            to: Some(address!("004395edb43EFca9885CEdad51EC9fAf93Bd34ac")),
            from: None,
            value: Some(U256::ZERO),
            data: multicallCall { data }.abi_encode().into(),
        })
    };
    let provider = Provider::default();
    let single = render(&batch(1), &provider).unwrap();
    assert!(single["fields"][0]["value"].is_object());
    let err = render(&batch(2), &provider).unwrap_err();
    assert_eq!(err.downcast_ref::<Failure>(), Some(&Failure::Text));
}
