//! Resolve local registry inputs before interpreting any display rules.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use alloy::primitives::Address;
use eyre::{OptionExt, Result, WrapErr, ensure, eyre};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

mod json;
pub(super) mod typed;

#[cfg(test)]
mod tests;

type Deployments = BTreeSet<(u64, Address)>;

pub(super) struct Descriptor {
    pub deployments: Deployments,
    pub doc: Value,
}

const INDEX: &str = "index.calldata.json";

pub(super) fn load(root: &Path) -> Result<(BTreeMap<String, Descriptor>, [u8; 32])> {
    let mut sources = Sources {
        root: root.canonicalize()?,
        files: BTreeMap::new(),
    };
    let index = sources
        .local_path(Path::new(""), INDEX)
        .and_then(|path| sources.read(&path))
        .wrap_err(INDEX)?;
    let mut descriptors = BTreeMap::new();
    for (name, deployments) in group_by_descriptor(&index).wrap_err(INDEX)? {
        let doc = sources
            .descriptor(&name, &deployments)
            .wrap_err_with(|| format!("descriptor {name}"))?;
        descriptors.insert(name, Descriptor { deployments, doc });
    }
    Ok((descriptors, sources.digest()))
}

fn deployment(key: &str) -> Result<(u64, Address)> {
    let (chain, address) = key
        .strip_prefix("eip155:")
        .and_then(|id| id.split_once(':'))
        .ok_or_else(|| eyre!("invalid deployment {key}"))?;
    Ok((
        chain.parse().wrap_err_with(|| format!("chain in {key}"))?,
        address
            .parse()
            .wrap_err_with(|| format!("address in {key}"))?,
    ))
}

fn group_by_descriptor(index: &Value) -> Result<BTreeMap<String, Deployments>> {
    let entries = index.as_object().ok_or_eyre("expected an index object")?;
    ensure!(!entries.is_empty(), "empty calldata index");
    let mut seen = BTreeSet::new();
    let mut groups = BTreeMap::<String, Deployments>::new();
    for (key, value) in entries {
        let deployment = deployment(key)?;
        ensure!(seen.insert(deployment), "duplicate deployment {key}");
        let name = value
            .as_str()
            .ok_or_else(|| eyre!("expected path for {key}"))?;
        groups
            .entry(name.to_owned())
            .or_default()
            .insert(deployment);
    }
    Ok(groups)
}

struct Sources {
    root: PathBuf,
    files: BTreeMap<String, Vec<u8>>,
}

impl Sources {
    // Hash the bytes actually parsed, once per input, in slash-path order.
    fn digest(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        for (path, bytes) in &self.files {
            hash.update(path);
            hash.update([0]);
            hash.update((bytes.len() as u64).to_be_bytes());
            hash.update(bytes);
        }
        hash.finalize().into()
    }

    fn local_path(&self, parent: &Path, name: &str) -> Result<PathBuf> {
        ensure!(
            !name.contains([':', '\\']) && Path::new(name).is_relative(),
            "external reference {name}"
        );
        let path = self.root.join(parent).join(name).canonicalize()?;
        let relative = path
            .strip_prefix(&self.root)
            .wrap_err("path escapes registry")?;
        ensure!(path.is_file(), "not a file: {name}");
        Ok(relative.to_owned())
    }

    fn read(&mut self, path: &Path) -> Result<Value> {
        let name = path
            .to_str()
            .ok_or_eyre("non-UTF-8 input path")?
            .replace('\\', "/");
        let bytes = match self.files.entry(name) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(fs::read(self.root.join(path))?)
            }
        };
        json::parse(bytes).wrap_err_with(|| format!("invalid JSON in {}", path.display()))
    }

    fn descriptor(&mut self, name: &str, indexed: &Deployments) -> Result<Value> {
        let path = self.local_path(Path::new(""), name)?;
        let doc = self.include(path)?;
        check_deployments(&doc, indexed)?;
        ensure!(
            doc["display"]["formats"]
                .as_object()
                .is_some_and(|formats| !formats.is_empty()),
            "missing or empty display.formats"
        );
        Ok(doc)
    }

    fn include(&mut self, mut path: PathBuf) -> Result<Value> {
        let mut visiting = BTreeSet::new();
        let mut overrides = Vec::new();
        loop {
            ensure!(
                visiting.insert(path.clone()),
                "cyclic include at {}",
                path.display()
            );
            let mut doc = self.read(&path)?;
            let object = doc
                .as_object_mut()
                .ok_or_eyre("expected a descriptor object")?;
            let Some(reference) = object.remove("includes") else {
                for layer in overrides.into_iter().rev() {
                    merge(&mut doc, layer);
                }
                return Ok(doc);
            };
            let name = reference
                .as_str()
                .ok_or_eyre("expected a local includes path")?;
            path = self
                .local_path(path.parent().ok_or_eyre("missing parent")?, name)
                .wrap_err_with(|| format!("{} includes {name}", path.display()))?;
            overrides.push(doc);
        }
    }
}

impl Descriptor {
    // Expand only after checking the pin. A small, acyclic graph of references
    // can otherwise multiply into a very large tree.
    pub(super) fn resolved(&self) -> Result<Value> {
        expand(&self.doc, &self.doc, &mut Vec::new())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Deployment {
    chain_id: u64,
    address: Address,
}

fn check_deployments(doc: &Value, indexed: &Deployments) -> Result<()> {
    // The pinned Aave LPV3 descriptor repeats its chain 59144 deployment.
    // Compare sets in both directions. Only the index assigns ownership.
    let declared: Deployments =
        Vec::<Deployment>::deserialize(&doc["context"]["contract"]["deployments"])
            .wrap_err("context.contract.deployments")?
            .into_iter()
            .map(|deployment| (deployment.chain_id, deployment.address))
            .collect();
    if let Some((chain, address)) = indexed.symmetric_difference(&declared).next() {
        return Err(eyre!(
            "index and context.contract.deployments disagree on {chain}:{address}"
        ));
    }
    Ok(())
}

// The including file overrides scalars and arrays. Only fields merge by
// path, preserving inherited positions and appending genuinely new rows.
fn merge(base: &mut Value, overrides: Value) {
    match (base, overrides) {
        (Value::Object(base), Value::Object(overrides)) => {
            for (key, value) in overrides {
                match (key.as_str(), base.get_mut(&key), value) {
                    ("fields", Some(Value::Array(fields)), Value::Array(rows)) => {
                        merge_fields(fields, rows);
                    }
                    (_, Some(existing), value) => merge(existing, value),
                    (_, None, value) => {
                        base.insert(key, value);
                    }
                }
            }
        }
        (base, value) => *base = value,
    }
}

fn merge_fields(fields: &mut Vec<Value>, rows: Vec<Value>) {
    for row in rows {
        let existing = row["path"]
            .as_str()
            .and_then(|path| fields.iter_mut().find(|field| field["path"] == path));
        if let Some(existing) = existing {
            merge(existing, row);
        } else {
            fields.push(row);
        }
    }
}

// References see the complete merged document, including local overrides of
// definitions and enums. A field may further override its definition's params.
fn expand<'a>(doc: &'a Value, node: &'a Value, stack: &mut Vec<&'a str>) -> Result<Value> {
    match node {
        Value::Array(rows) => rows
            .iter()
            .map(|row| expand(doc, row, stack))
            .collect::<Result<_>>()
            .map(Value::Array),
        Value::Object(object) => {
            let mut values = serde_json::Map::new();
            for (key, value) in object {
                if key != "$ref" {
                    values.insert(key.clone(), expand(doc, value, stack)?);
                }
            }
            let Some(reference) = object.get("$ref") else {
                return Ok(Value::Object(values));
            };
            let path = reference.as_str().ok_or_eyre("non-string $ref")?;
            ensure!(!stack.contains(&path), "cyclic $ref {path}");
            let target = path
                .strip_prefix("$.")
                .and_then(|rest| rest.split('.').try_fold(doc, |item, key| item.get(key)))
                .filter(|value| value.is_object())
                .ok_or_else(|| eyre!("invalid or missing local $ref {path}"))?;
            stack.push(path);
            let mut base = expand(doc, target, stack)?;
            stack.pop();
            merge(&mut base, Value::Object(values));
            Ok(base)
        }
        value => Ok(value.clone()),
    }
}
