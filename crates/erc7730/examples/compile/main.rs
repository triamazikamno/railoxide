//! Compile a local Ethereum ERC-7730 registry checkout into a fresh candidate directory.
//! cargo run --locked --offline -p erc7730 --example compile -- REGISTRY OUTPUT

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env, fs,
    path::Path,
};

use alloy::{dyn_abi::DynSolType, hex, primitives::Selector};
use erc7730::plan::{Descriptor, Registry};
use eyre::{OptionExt, Result, WrapErr, ensure, eyre};
use serde::Deserialize;
use serde_json::Value;

mod binding;
mod display;
mod formatter;
mod generate;
mod signature;
mod source;

const REVISION: &str = "39ec54235d61581ada2ce7db92a2b50703e729a4";
// SHA-256 over index.calldata.json and every referenced descriptor and include.
const PIN: &str = "965cad3eb640457839a0b39dec9510fd3a902842f9ae5d4d393ad42ca4fc9731";

fn main() -> Result<()> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let [root, output] = args.as_slice() else {
        return Err(eyre!("usage: compile REGISTRY OUTPUT"));
    };
    let (sources, digest) = source::load(Path::new(root))?;
    let actual = hex::encode(digest);
    ensure!(
        actual == PIN,
        "registry inputs differ from the pin ({actual})"
    );
    let candidate = generate(&sources)?;
    ensure!(
        candidate == generate(&sources)?,
        "nondeterministic compiler output"
    );
    let typed = source::typed::generate(Path::new(root))?;
    ensure!(
        typed == source::typed::generate(Path::new(root))?,
        "nondeterministic typed compiler output"
    );
    let (rust, data) = candidate;
    // Never overwrite the active set. Conformance and publication are separate.
    let output = Path::new(output);
    fs::create_dir(output)?;
    fs::write(output.join("decoders.rs"), &rust)?;
    fs::write(output.join("registry.msgpack"), &data)?;
    fs::write(output.join("typed.msgpack"), typed.data)?;
    let source = "https://github.com/ethereum/clear-signing-erc7730-registry";
    fs::write(
        output.join("SOURCES.md"),
        format!(
            "# ERC-7730 registry\n\n\
             [Ethereum registry contributors]({source}/tree/{REVISION}), \
             [CC0 1.0]({source}/blob/{REVISION}/LICENSE.md)\n\n\
             Revision `{REVISION}`\n\n\
             Reproduce with `crates/erc7730/update.py REGISTRY --check` from the workspace root.\n\n\
             Calldata registry inputs SHA-256 `{actual}`\n{}",
            typed.sources
        ),
    )?;
    println!("{} decoder bytes, {} data bytes", rust.len(), data.len());
    Ok(())
}

type Sources = BTreeMap<String, source::Descriptor>;

fn generate(sources: &Sources) -> Result<(String, Vec<u8>)> {
    let (registry, shapes) = compile(sources)?;
    reconcile(sources, &registry, &shapes)?;
    let rust = generate::decoders(&shapes)?;
    let data = rmp_serde::to_vec(&registry)?;
    ensure!(
        rmp_serde::from_slice::<Registry>(&data)? == registry,
        "lossy display plan encoding"
    );
    Ok((rust, data))
}

fn compile(sources: &Sources) -> Result<(Registry, Vec<DynSolType>)> {
    let mut compiler = Compiler::default();
    for (name, source) in sources {
        compiler
            .descriptor(name, source)
            .wrap_err_with(|| format!("descriptor {name}"))?;
    }
    Ok((compiler.registry, compiler.shapes))
}

// Assign IDs in sorted descriptor/signature order. Neither hash table is
// traversed for output. Identical inherited formats can share a plan too.
#[derive(Default)]
struct Compiler {
    registry: Registry,
    shapes: Vec<DynSolType>,
    shape_ids: HashMap<DynSolType, u16>,
    format_ids: HashMap<Vec<u8>, u16>,
}

impl Compiler {
    fn descriptor(&mut self, name: &str, source: &source::Descriptor) -> Result<()> {
        let doc = &source.resolved()?;
        let mut formats = BTreeMap::new();
        let rules = doc["display"]["formats"]
            .as_object()
            .ok_or_eyre("expected formats")?
            .iter()
            .collect::<BTreeMap<_, _>>();
        for (key, rule) in rules {
            let (selector, id) = self
                .format(doc, key, rule)
                .wrap_err_with(|| format!("format {key}"))?;
            if let Some(other) = formats.insert(selector, id) {
                let previous = &self.registry.formats[usize::from(other)].signature;
                return Err(eyre!(
                    "selector collision {selector} between {key} and {previous}"
                ));
            }
        }
        let id = u16::try_from(self.registry.descriptors.len())?;
        for &deployment in &source.deployments {
            ensure!(
                self.registry.deployments.insert(deployment, id).is_none(),
                "conflicting deployment {deployment:?}"
            );
        }
        self.registry.descriptors.push(Descriptor {
            source: name.into(),
            id: Option::deserialize(&doc["context"]["$id"])?,
            owner: Option::deserialize(&doc["metadata"]["owner"])?,
            contract_name: Option::deserialize(&doc["metadata"]["contractName"])?,
            formats,
        });
        Ok(())
    }

    fn format(&mut self, doc: &Value, key: &str, rule: &Value) -> Result<(Selector, u16)> {
        let function = signature::parse(key)?;
        let ty = signature::shape(&function)?;
        let shape = if let Some(&id) = self.shape_ids.get(&ty) {
            id
        } else {
            let id = u16::try_from(self.shapes.len())?;
            self.shape_ids.insert(ty.clone(), id);
            self.shapes.push(ty);
            id
        };
        let format = display::compile(
            doc,
            key,
            &binding::Scope::root(&function.inputs),
            shape,
            rule,
        )?;
        let bytes = rmp_serde::to_vec(&format)?;
        let id = if let Some(&id) = self.format_ids.get(&bytes) {
            id
        } else {
            let id = u16::try_from(self.registry.formats.len())?;
            self.format_ids.insert(bytes, id);
            self.registry.formats.push(format);
            id
        };
        Ok((function.selector(), id))
    }
}

fn reconcile(sources: &Sources, registry: &Registry, shapes: &[DynSolType]) -> Result<()> {
    let mut formats = 0;
    let mut pairs = BTreeSet::new();
    for (name, source) in sources {
        let mut keys = BTreeSet::new();
        for deployment in &source.deployments {
            let id = registry
                .deployments
                .get(deployment)
                .ok_or_else(|| eyre!("{name}: missing {deployment:?}"))?;
            let descriptor = &registry.descriptors[usize::from(*id)];
            ensure!(
                descriptor.source == *name,
                "{name}: wrong deployment {deployment:?}"
            );
            for (&selector, &id) in &descriptor.formats {
                let format = &registry.formats[usize::from(id)];
                pairs.insert((selector, format.shape));
                keys.insert(&format.signature);
            }
        }
        let expected = source.doc["display"]["formats"]
            .as_object()
            .ok_or_eyre("expected formats")?;
        ensure!(
            keys == expected.keys().collect(),
            "{name}: effective formats do not match"
        );
        formats += keys.len();
    }
    let counts = (
        registry.deployments.len(),
        registry.descriptors.len(),
        formats,
        shapes.len(),
        pairs.len(),
    );
    ensure!(
        counts == (2160, 673, 3301, 595, 1197),
        "incomplete pin: {counts:?}"
    );
    Ok(())
}

fn constant<'a>(doc: &'a Value, mut text: &'a str) -> Result<String> {
    let mut seen = BTreeSet::new();
    while text.starts_with("$.") {
        ensure!(seen.insert(text), "cyclic constant {text}");
        let key = text
            .strip_prefix("$.metadata.constants.")
            .ok_or_else(|| eyre!("unsupported reference {text}"))?;
        text = doc["metadata"]["constants"][key]
            .as_str()
            .ok_or_else(|| eyre!("missing string constant {text}"))?;
    }
    Ok(text.into())
}

#[cfg(test)]
fn linked_shapes() -> &'static [DynSolType] {
    use std::sync::LazyLock;
    static SHAPES: LazyLock<Vec<DynSolType>> = LazyLock::new(|| {
        let registry: Registry =
            rmp_serde::from_slice(include_bytes!("../../generated/registry.msgpack")).unwrap();
        let mut shapes = BTreeMap::new();
        for format in registry.formats {
            let function = signature::parse(&format.signature).unwrap();
            let shape = signature::shape(&function).unwrap();
            let entry = shapes.entry(format.shape).or_insert_with(|| shape.clone());
            assert_eq!(entry, &shape);
        }
        shapes.into_values().collect()
    });
    &SHAPES
}

#[cfg(test)]
mod tests;
