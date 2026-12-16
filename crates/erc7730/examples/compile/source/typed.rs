//! Compile effective EIP-712 formats independently from the index. Reconcile
//! the resulting deployment × format pairs with every indexed candidate.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use alloy::{
    dyn_abi::{DynSolType, Eip712Types, Resolver},
    hex,
    primitives::{Address, B256},
};
use erc7730::plan::{
    Binding, Descriptor, Field, Format, Formatter, Item, TypedFormat, TypedRegistry, Visibility,
};
use eyre::{OptionExt, Result, WrapErr, ensure, eyre};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{Deployment, Sources, deployment, json};
use crate::{binding::Scope, display};

const INDEX: &str = "index.eip712.json";
const PIN: &str = "57e334d5c84da9cbf6c91679a90ef40560dbd91bc5dceace947982175466a296";
const LOCAL: &str = "local/eip712-CoW.json";
const LOCAL_PIN: &str = "8c19a929681cf6774c8f48ad105cd88a426284390a6867841daf813856fa5884";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Candidate {
    path: String,
    encode_type_hashes: [B256; 1],
}

type Index = BTreeMap<(u64, Address, B256), (String, String)>;

fn read_index(doc: Value) -> Result<Index> {
    let entries: BTreeMap<String, BTreeMap<String, Vec<Candidate>>> = serde_json::from_value(doc)?;
    let mut index = Index::new();
    for (key, groups) in entries {
        let (chain, verifier) = deployment(&key)?;
        for (primary, candidates) in groups {
            for candidate in candidates {
                let [hash] = candidate.encode_type_hashes;
                let identity = (candidate.path, primary.clone());
                ensure!(
                    index.insert((chain, verifier, hash), identity).is_none(),
                    "duplicate typed mapping {key} {primary} {hash}"
                );
            }
        }
    }
    Ok(index)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Context {
    deployments: Vec<Deployment>,
    #[serde(default)]
    domain: Domain,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Domain {
    name: Option<String>,
    version: Option<String>,
    verifying_contract: Option<Address>,
}

#[derive(PartialEq, Eq)]
pub(crate) struct Bundle {
    pub(crate) data: Vec<u8>,
    pub(crate) sources: String,
}

fn upstream(root: &Path) -> Result<TypedRegistry> {
    let mut sources = Sources {
        root: root.canonicalize()?,
        files: BTreeMap::new(),
    };
    let path = sources.local_path(Path::new(""), INDEX)?;
    let index = read_index(sources.read(&path)?).wrap_err(INDEX)?;
    let mut docs = Vec::new();
    for name in index
        .values()
        .map(|(path, _)| path)
        .collect::<BTreeSet<_>>()
    {
        ensure!(
            name.starts_with("registry/"),
            "unexpected upstream path {name}"
        );
        let path = sources.local_path(Path::new(""), name)?;
        let doc = sources
            .include(path)
            .wrap_err_with(|| format!("descriptor {name}"))?;
        docs.push((name, doc));
    }
    let digest = hex::encode(sources.digest());
    ensure!(
        digest == PIN,
        "typed registry inputs differ from the pin ({digest})"
    );
    let mut registry = TypedRegistry::default();
    for (name, doc) in docs {
        compile(&mut registry, name, &doc).wrap_err_with(|| format!("descriptor {name}"))?;
    }
    reconcile(&registry, &index)?;
    let signatures = registry
        .formats
        .iter()
        .map(|plan| &plan.format.signature)
        .collect::<BTreeSet<_>>();
    let counts = (
        registry.mappings.len(),
        registry.descriptors.len(),
        registry.formats.len(),
        signatures.len(),
    );
    ensure!(
        counts == (1809, 129, 182, 105),
        "incomplete typed pin: {counts:?}"
    );

    Ok(registry)
}

pub(crate) fn generate(root: &Path) -> Result<Bundle> {
    let mut registry = upstream(root)?;
    let bytes = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(LOCAL))?;
    let local_digest = hex::encode(Sha256::digest(&bytes));
    ensure!(
        local_digest == LOCAL_PIN,
        "{LOCAL} differs from the pin ({local_digest})"
    );
    compile(&mut registry, LOCAL, &json::parse(&bytes)?).wrap_err(LOCAL)?;
    let data = rmp_serde::to_vec(&registry)?;
    ensure!(
        rmp_serde::from_slice::<TypedRegistry>(&data)? == registry,
        "lossy typed plan encoding"
    );
    Ok(Bundle {
        data,
        sources: format!(
            "\nEIP-712 registry inputs SHA-256 `{PIN}`\n\n\
             [RailOxide CoW descriptor](../{LOCAL}), [MIT](../../../LICENSE)\n\n\
             Local descriptor SHA-256 `{local_digest}`\n"
        ),
    })
}

fn reconcile(registry: &TypedRegistry, index: &Index) -> Result<()> {
    for (&(chain, verifier, hash), (path, primary)) in index {
        let id = registry
            .mappings
            .get(&(chain, verifier, hash))
            .ok_or_else(|| {
                eyre!("{path}: no format for indexed {chain}:{verifier} {primary} type hash {hash}")
            })?;
        let plan = &registry.formats[usize::from(*id)];
        let descriptor = &registry.descriptors[usize::from(plan.descriptor)];
        ensure!(
            &descriptor.source == path && &plan.primary_type == primary,
            "{path}: {primary} maps to {} in {} for {chain}:{verifier} {hash}",
            plan.primary_type,
            descriptor.source
        );
    }
    if let Some(key) = registry.mappings.keys().find(|k| !index.contains_key(k)) {
        return Err(eyre!("unindexed typed deployment or type hash {key:?}"));
    }
    Ok(())
}

fn compile(registry: &mut TypedRegistry, path: &str, doc: &Value) -> Result<()> {
    let doc = &super::expand(doc, doc, &mut Vec::new())?;
    let context = Context::deserialize(&doc["context"]["eip712"])?;
    ensure!(!context.deployments.is_empty(), "missing typed deployments");
    let descriptor = u16::try_from(registry.descriptors.len())?;
    registry.descriptors.push(Descriptor {
        source: path.into(),
        id: Option::deserialize(&doc["context"]["$id"])?,
        owner: Option::deserialize(&doc["metadata"]["owner"])?,
        contract_name: Option::deserialize(&doc["metadata"]["contractName"])?,
        formats: BTreeMap::new(),
    });
    let formats = doc["display"]["formats"]
        .as_object()
        .ok_or_eyre("expected formats")?;
    ensure!(!formats.is_empty(), "empty typed formats");
    for (key, rule) in formats.iter().collect::<BTreeMap<_, _>>() {
        let (hash, plan) = compile_format(doc, key, rule, &context.domain, descriptor, path)
            .wrap_err_with(|| format!("format {key}"))?;
        let id = u16::try_from(registry.formats.len())?;
        registry.formats.push(plan);
        for deployment in &context.deployments {
            let key = (deployment.chain_id, deployment.address, hash);
            ensure!(
                context
                    .domain
                    .verifying_contract
                    .is_none_or(|v| v == deployment.address),
                "domain verifyingContract disagrees with deployment {key:?}"
            );
            if let Some(previous) = registry.mappings.insert(key, id) {
                let previous = &registry.formats[usize::from(previous)];
                let source = &registry.descriptors[usize::from(previous.descriptor)].source;
                return Err(eyre!(
                    "overlapping typed deployment {key:?} in {source} and {path}"
                ));
            }
        }
    }
    Ok(())
}

fn compile_format(
    doc: &Value,
    key: &str,
    rule: &Value,
    domain: &Domain,
    descriptor: u16,
    path: &str,
) -> Result<(B256, TypedFormat)> {
    let (primary, _) = key.split_once('(').ok_or_eyre("missing primary type")?;
    let mut resolver = Resolver::default();
    resolver.ingest_string(key)?;
    ensure!(
        resolver.encode_type(primary)? == key,
        "expected canonical reachable declarations"
    );
    let root = Scope::typed(resolver.resolve(primary)?);
    let mode = |member| {
        let (binding, ty) = root.resolve(&root, member)?;
        ensure!(ty == DynSolType::Uint(8), "invalid execution mode {member}");
        Ok::<_, eyre::Report>(binding)
    };
    let (operation, replacement_pattern) = match (path, primary) {
        ("registry/opensea/eip712-opensea.json", "Order") => {
            let (mask, ty) = root.resolve(&root, "replacementPattern")?;
            ensure!(ty == DynSolType::Bytes, "invalid Wyvern replacement mask");
            (Some(mode("howToCall")?), Some(mask))
        }
        (_, "SafeTx") if path.starts_with("registry/safe/") => (Some(mode("operation")?), None),
        _ => (None, None),
    };
    let mut format = display::compile(doc, key, &root, 0, rule)?;
    correct_display(path, primary, &root, &mut format)?;
    Ok((
        resolver.type_hash(primary)?,
        TypedFormat {
            descriptor,
            local: path == LOCAL,
            name: domain.name.clone(),
            version: domain.version.clone(),
            primary_type: primary.into(),
            types: Eip712Types::from(&resolver),
            operation,
            replacement_pattern,
            format,
        },
    ))
}

// Scope corrections to the pinned descriptor and signed member. A changed
// binding or formatter must be reviewed when updating the registry.
fn correct_display(path: &str, primary: &str, root: &Scope<'_>, format: &mut Format) -> Result<()> {
    match (path, primary) {
        (
            "registry/1inch/eip712-AggregationRouterV6.json"
            | "registry/1inch/eip712-1inch-limit-order.json",
            "Order",
        ) => {
            if path == "registry/1inch/eip712-AggregationRouterV6.json" {
                mark_router_v6_receiver(root, format)?;
            }
            // Custom getters can change the maker's proceeds in both versions.
            relabel_amount(
                root,
                format,
                "takingAmount",
                "Receive minimum",
                "Reference receive amount",
            )
        }
        ("registry/opensea/eip712-opensea.json", "Order") => mark_expiration(
            root,
            format,
            "expirationTime",
            256,
            Formatter::WyvernExpiration,
        ),
        ("registry/uniswap/eip712-uniswap-permit2.json", "PermitSingle" | "PermitBatch") => {
            let member = if primary == "PermitSingle" {
                "details.expiration"
            } else {
                "details.[].expiration"
            };
            mark_expiration(root, format, member, 48, Formatter::Permit2Expiration)
        }
        ("registry/paraswap/eip712-Velora-DeltaV2.json", "Order") => {
            // destAmount is denominated in the origin token. The plan has
            // no destination asset or scaling terms for a bridge fill.
            let (binding, ty) = root.resolve(root, "bridge.destinationChainId")?;
            let item =
                bound_item(&mut format.fields, &binding).ok_or_eyre("missing destination chain")?;
            ensure!(
                ty == DynSolType::Uint(256)
                    && item.formatter == Formatter::Raw
                    && item.visibility == Visibility::Always,
                "unexpected destination chain"
            );
            item.visibility = Visibility::RequireCurrentChain;
            Ok(())
        }
        (_, "PermitWitnessTransferFrom") => correct_witness(path, root, format),
        _ => Ok(()),
    }
}

// Permit2 authenticates the witness but does not enforce its outputs.
// A spender can supply its own address as the reactor as well.
fn correct_witness(path: &str, root: &Scope<'_>, format: &mut Format) -> Result<()> {
    let (output, label) = match path {
        "registry/uniswap/eip712-UniswapX-LimitOrder.json" => {
            relabel_amount(root, format, "witness.inputAmount", "Send", "Witness input")?;
            ("witness.outputs.[].amount", "Min amount to receive")
        }
        "registry/uniswap/eip712-UniswapX-DutchOrder.json"
        | "registry/uniswap/eip712-UniswapX-ExclusiveDutchOrder.json" => {
            relabel_amount(
                root,
                format,
                "witness.inputStartAmount",
                "Spend max",
                "Starting input",
            )?;
            ("witness.outputs.[].endAmount", "Minimum amounts to receive")
        }
        "registry/uniswap/eip712-uniswap-V2DutchOrder.json" => {
            relabel_amount(
                root,
                format,
                "witness.baseInputStartAmount",
                "Spend max",
                "Base starting input",
            )?;
            ("witness.baseOutputs.[].endAmount", "Min amount to receive")
        }
        _ => return Ok(()),
    };
    format.intent = format!("Permit2 transfer · {} format", format.intent);
    relabel_amount(
        root,
        format,
        output,
        label,
        "Stated output (Permit2 does not enforce payment)",
    )
}

fn bound_item<'a>(fields: &'a mut [Field], binding: &Binding) -> Option<&'a mut Item> {
    fields.iter_mut().find_map(|field| match field {
        Field::Group { fields, .. } => bound_item(fields, binding),
        Field::Item(item) if &item.binding == binding => Some(item.as_mut()),
        Field::Item(_) => None,
    })
}

fn mark_expiration(
    root: &Scope<'_>,
    format: &mut Format,
    member: &str,
    width: usize,
    formatter: Formatter,
) -> Result<()> {
    let (binding, ty) = root.resolve(root, member)?;
    let item = bound_item(&mut format.fields, &binding).ok_or_eyre("missing expiration")?;
    ensure!(
        ty == DynSolType::Uint(width) && item.formatter == Formatter::Timestamp,
        "unexpected expiration for {member}"
    );
    item.formatter = formatter;
    Ok(())
}

fn relabel_amount(
    root: &Scope<'_>,
    format: &mut Format,
    member: &str,
    original: &str,
    label: &str,
) -> Result<()> {
    let (binding, _) = root.resolve(root, member)?;
    let input = bound_item(&mut format.fields, &binding).ok_or_eyre("missing token amount")?;
    ensure!(
        input.label == original && matches!(input.formatter, Formatter::TokenAmount(_)),
        "unexpected token amount for {member}"
    );
    input.label = label.into();
    Ok(())
}

// OrderLib.getReceiver resolves zero to the maker. The pinned V6 descriptor
// omits the senderAddress marker present on the earlier 1inch order.
fn mark_router_v6_receiver(root: &Scope<'_>, format: &mut Format) -> Result<()> {
    let (receiver, ty) = root.resolve(root, "receiver")?;
    ensure!(ty == DynSolType::Address, "expected an address receiver");
    let item = bound_item(&mut format.fields, &receiver).ok_or_eyre("missing V6 receiver")?;
    ensure!(item.formatter == Formatter::Raw, "expected raw V6 receiver");
    item.formatter = Formatter::AddressName {
        types: vec![],
        sources: vec![],
        sender_address: vec![Address::ZERO],
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use alloy::primitives::B256;
    use erc7730::plan::TypedRegistry;
    use serde_json::json;

    use super::{LOCAL, compile, reconcile};

    #[test]
    fn typed_publication_rejects_conflicts_wrong_hash_and_unsigned_value() {
        let upstream = "registry/cow/eip712-Settlement.json";
        let mut doc = super::json::parse(include_bytes!("../../../local/eip712-CoW.json")).unwrap();
        let mut registry = TypedRegistry::default();
        compile(&mut registry, upstream, &doc).unwrap();
        let (chain, verifier, _) = *registry.mappings.keys().next().unwrap();
        let wrong = [(
            (chain, verifier, B256::ZERO),
            (upstream.into(), "Order".into()),
        )]
        .into();
        let error = reconcile(&registry, &wrong).unwrap_err().to_string();
        assert!(
            error.contains(upstream) && error.contains("type hash"),
            "{error}"
        );

        let error = compile(&mut registry, LOCAL, &doc).unwrap_err().to_string();
        assert!(error.contains(upstream) && error.contains(LOCAL), "{error}");

        let rules = doc["display"]["formats"].as_object_mut().unwrap();
        rules.values_mut().next().unwrap()["fields"][0]["path"] = json!("@.value");
        let error = compile(&mut TypedRegistry::default(), LOCAL, &doc).unwrap_err();
        let message = format!("{error:#}");
        assert!(
            message.contains("@.value") && message.contains("Order("),
            "{message}"
        );
    }
}
