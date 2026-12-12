use std::collections::BTreeMap;

use alloy::primitives::{Address, U256};
use erc7730::plan::{AddressSource, Binding, Calldata, Chain, Formatter, TokenAmount};
use eyre::{ContextCompat, OptionExt, Result, WrapErr, bail, ensure};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value};

use crate::constant;

pub(super) fn compile(
    format: Option<&str>,
    params: Option<&Value>,
    doc: &Value,
    bind: impl Fn(&str, &str) -> Result<Binding>,
) -> Result<Formatter> {
    let mut p = Params {
        rest: match params {
            Some(Value::Object(map)) => map.clone(),
            Some(_) => {
                bail!("expected an object for formatter params");
            }
            None => Map::new(),
        },
        doc,
        bind,
    };
    let formatter = match format {
        None => Formatter::Unspecified,
        Some("raw") => Formatter::Raw,
        Some("amount") => Formatter::Amount,
        Some("chainId") => Formatter::ChainId,
        Some("duration") => Formatter::Duration,
        Some("date") => {
            ensure!(
                p.take::<String>("encoding")?.as_deref() == Some("timestamp"),
                "expected timestamp encoding"
            );
            Formatter::Timestamp
        }
        Some("enum") => return enumeration(p.rest),
        Some("unit") => p.unit()?,
        Some("addressName") => Formatter::AddressName {
            types: p.take("types")?.unwrap_or_default(),
            sources: p.take("sources")?.unwrap_or_default(),
            sender_address: p.addresses("senderAddress")?,
        },
        Some("nftName") => Formatter::NftName(
            p.address("collection")?
                .ok_or_eyre("missing NFT collection")?,
        ),
        Some("tokenTicker") => Formatter::TokenTicker(p.chain()?),
        Some("tokenAmount") => Formatter::TokenAmount(Box::new(TokenAmount {
            token: p.address("token")?,
            chain: p.chain()?,
            native_currency_address: p.addresses("nativeCurrencyAddress")?,
            threshold: p.threshold()?,
        })),
        Some("calldata") => Formatter::Calldata(Box::new(Calldata {
            callee: p.address("callee")?.ok_or_eyre("missing callee")?,
            spender: p.address("spender")?,
            amount: p.path("amountPath")?,
            chain_id: p.take("chainId")?,
        })),
        Some(other) => {
            bail!("unsupported formatter {other}");
        }
    };
    ensure!(
        p.rest.is_empty(),
        "unsupported or conflicting params for {format:?}: {:?}",
        p.rest.keys()
    );
    Ok(formatter)
}

fn enumeration(values: Map<String, Value>) -> Result<Formatter> {
    ensure!(!values.is_empty(), "missing enum values");
    for key in values.keys() {
        ensure!(
            matches!(key.as_str(), "true" | "false") || key.parse::<U256>().is_ok(),
            "unsupported enum key {key}"
        );
    }
    Ok(Formatter::Enum(serde_json::from_value(Value::Object(
        values,
    ))?))
}

// Consume only the keys implemented by the chosen formatter. A literal and
// its Path alternative cannot both be consumed.
struct Params<'a, F> {
    rest: Map<String, Value>,
    doc: &'a Value,
    bind: F,
}

impl<F: Fn(&str, &str) -> Result<Binding>> Params<'_, F> {
    fn take<T: DeserializeOwned>(&mut self, key: &str) -> Result<Option<T>> {
        self.rest
            .remove(key)
            .map(serde_json::from_value)
            .transpose()
            .wrap_err_with(|| format!("invalid {key}"))
    }

    fn unit(&mut self) -> Result<Formatter> {
        let base = self
            .take::<String>("base")?
            .ok_or_eyre("unit needs a base")?;
        Ok(Formatter::Unit {
            base: constant(self.doc, &base)?,
            decimals: self.take("decimals")?.unwrap_or_default(),
            prefix: self.take("prefix")?.unwrap_or_default(),
        })
    }

    fn path(&mut self, key: &str) -> Result<Option<Binding>> {
        self.take::<String>(key)?
            .as_deref()
            .map(|path| (self.bind)(key, path))
            .transpose()
    }

    fn chain(&mut self) -> Result<Option<Chain>> {
        if let Some(path) = self.path("chainIdPath")? {
            return Ok(Some(Chain::Path(path)));
        }
        Ok(self.take("chainId")?.map(Chain::Literal))
    }

    fn threshold(&mut self) -> Result<Option<(U256, String)>> {
        let Some(text) = self.take::<String>("threshold")? else {
            return Ok(None);
        };
        let value = constant(self.doc, &text)?
            .parse()
            .wrap_err("invalid token threshold")?;
        let message = self
            .take("message")?
            .unwrap_or_else(|| "Unlimited".to_owned());
        Ok(Some((value, message)))
    }

    fn literal(&self, value: &str) -> Result<Address> {
        constant(self.doc, value)?
            .parse()
            .wrap_err_with(|| format!("invalid address {value}"))
    }

    fn addresses(&mut self, name: &str) -> Result<Vec<Address>> {
        match self.rest.remove(name) {
            None => Ok(Vec::new()),
            Some(Value::String(text)) => Ok(vec![self.literal(&text)?]),
            Some(values) => serde_json::from_value::<Vec<String>>(values)?
                .iter()
                .map(|s| self.literal(s))
                .collect(),
        }
    }

    fn address(&mut self, name: &str) -> Result<Option<AddressSource>> {
        if let Some(path) = self.path(&format!("{name}Path"))? {
            return Ok(Some(AddressSource::Path(path)));
        }
        match self.rest.remove(name) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(AddressSource::Literal(self.literal(&text)?))),
            Some(map) => self.address_map(&serde_json::from_value(map)?).map(Some),
        }
    }

    fn address_map(&self, reference: &MapReference) -> Result<AddressSource> {
        let name = reference
            .map
            .strip_prefix("$.metadata.maps.")
            .ok_or_eyre("expected a local metadata map")?;
        let entries = self.doc["metadata"]["maps"][name]["values"]
            .as_object()
            .wrap_err_with(|| format!("missing map values for {name}"))?;
        ensure!(!entries.is_empty(), "empty map {name}");
        let mut values = BTreeMap::new();
        for (key, value) in entries {
            let key = if let Ok(address) = key.parse::<Address>() {
                address.to_checksum(None)
            } else {
                key.parse::<U256>()?.to_string()
            };
            let address = self.literal(value.as_str().ok_or_eyre("expected address in map")?)?;
            ensure!(
                values.insert(key, address).is_none(),
                "duplicate key in map {name}"
            );
        }
        Ok(AddressSource::Map {
            key: (self.bind)("keyPath", &reference.key_path)?,
            values,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MapReference {
    map: String,
    key_path: String,
}

#[cfg(test)]
mod tests {
    use alloy::primitives::{Address, U256};
    use erc7730::plan::{AddressSource, Binding, Formatter};
    use eyre::ensure;
    use serde_json::json;

    #[test]
    fn resolves_token_maps_and_thresholds_but_defers_the_map_key() {
        let wrapper = Address::repeat_byte(0xab);
        let token = Address::repeat_byte(0xcd);
        let doc = json!({"metadata": {
            "constants": {"max": U256::MAX, "token": token},
            "maps": {"assets": {"values": {
                (format!("{wrapper:#x}")): "$.metadata.constants.token"
            }}}
        }});
        let params = json!({
            "token": {"map": "$.metadata.maps.assets", "keyPath": "@.to"},
            "threshold": "$.metadata.constants.max"
        });
        let result = super::compile(Some("tokenAmount"), Some(&params), &doc, |_, path| {
            ensure!(path == "@.to");
            Ok(Binding::To)
        })
        .unwrap();
        let Formatter::TokenAmount(amount) = result else {
            panic!()
        };
        let Some(AddressSource::Map { key, values }) = amount.token else {
            panic!()
        };
        assert_eq!(key, Binding::To);
        assert_eq!(values[&wrapper.to_checksum(None)], token);
        assert_eq!(amount.threshold, Some((U256::MAX, "Unlimited".to_owned())));
    }
}
