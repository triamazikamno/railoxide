//! Exercise the real typed evaluator on every indexed mapping. A fixture is
//! credited only to its own deployment, even for an inherited format.

use std::{collections::BTreeMap, fmt::Write, path::Path};

use alloy::{
    dyn_abi::TypedData,
    hex,
    primitives::{Address, B256},
};
use erc7730::{Operation, evaluate_typed, evaluate_typed_plan, plan::TypedFormat, typed_registry};
use eyre::{OptionExt, Result, WrapErr, ensure, eyre};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Fixture, load, presentation};

const FIXTURES: &str = "287246c2b0471cad14d8a6236500fc08677e40191123b4e9cb541e09d89b1d76";
const LOCAL: &str = "local/eip712-CoW.json";
const VECTORS: &[u8] = include_bytes!("../../local/eip712-CoW.tests.json");
const LOCAL_PIN: &str = "01051c399c58b38ed2226efd0496ce7071b4d32298dbbc2884f748d9a539835f";
const RARIBLE: &str = "registry/rarible/eip712-rarible-exchange-v2-meta-tx.json";
const VELORA: &str = "registry/paraswap/eip712-Velora-DeltaV2.json";
const MULTISIG: &str = "registry/safe/eip712-Safe-Multisig.json";

type Key = (u64, Address, B256);

#[derive(Default)]
struct Coverage {
    // Zero-based test indices in the descriptor's fixture file.
    cases: BTreeMap<Key, Vec<usize>>,
    // Replay a real message under another deployment only as a supplemental check.
    samples: BTreeMap<u16, TypedData>,
    failed: usize,
}

pub(super) fn run(root: &Path) -> Result<String> {
    let registry = typed_registry();
    check_inventory(&registry.mappings)?;
    let upstream = registry.descriptors.iter().filter(|d| d.source != LOCAL);
    let mut coverage = Coverage::default();
    let mut total = 0;
    for (path, (descriptor, bytes)) in load(root, upstream, FIXTURES, 128)? {
        total += coverage
            .check_file(&descriptor.source, &bytes)
            .wrap_err(path)?;
    }
    ensure!(total == 309, "expected 309 upstream cases, saw {total}");
    let digest = hex::encode(Sha256::digest(VECTORS));
    ensure!(digest == LOCAL_PIN, "local fixture pin mismatch: {digest}");
    let local = coverage.check_file(LOCAL, VECTORS)?;
    ensure!(
        coverage.failed == 0,
        "{} failed typed cases",
        coverage.failed
    );
    let report = coverage.complete()?;
    println!(
        "Typed data: {total} upstream cases, {local} local vectors, {} mappings",
        registry.mappings.len()
    );
    Ok(report)
}

// Independently derived from index.eip712.json in numeric key order. Pin the
// source and primary type too, so a redirected mapping fails just like a gap.
fn check_inventory(mappings: &BTreeMap<Key, u16>) -> Result<()> {
    let mut hash = Sha256::new();
    let mut local = Vec::new();
    for (&(chain, address, digest), &id) in mappings {
        let plan = format_for(id);
        let path = source(plan);
        if plan.local {
            ensure!(path == LOCAL, "unexpected local descriptor {path}");
            local.push(chain);
        } else {
            let primary = &plan.primary_type;
            hash.update(format!(
                "{chain}\t{address:#x}\t{digest:#x}\t{primary}\t{path}\n"
            ));
        }
    }
    ensure!(
        local == [1, 56, 137, 8453, 42_161],
        "wrong CoW deployments: {local:?}"
    );
    let actual = hex::encode(hash.finalize());
    ensure!(
        actual == "f5222eae565a81d9210774a1310d711885298219a87f0fd0de2ae8eb6648d573",
        "typed mappings differ from index.eip712.json: {actual}"
    );
    Ok(())
}

fn format_for(id: u16) -> &'static TypedFormat {
    &typed_registry().formats[usize::from(id)]
}

fn source(plan: &TypedFormat) -> &str {
    &typed_registry().descriptors[usize::from(plan.descriptor)].source
}

impl Coverage {
    fn check_file(&mut self, path: &str, bytes: &[u8]) -> Result<usize> {
        let fixture: Fixture = serde_json::from_slice(bytes)?;
        let name = path.rsplit('/').next().unwrap();
        let prefix = if path == LOCAL { "" } else { "../" };
        ensure!(
            fixture.descriptor == format!("{prefix}{name}"),
            "{path}: wrong descriptor"
        );
        for (index, case) in fixture.tests.iter().enumerate() {
            if let Err(error) = self.case(path, index, case, &fixture.provider) {
                self.failed += 1;
                eprintln!("{path} tests[{index}] {}: {error:#}", case["description"]);
            }
        }
        Ok(fixture.tests.len())
    }

    fn case(
        &mut self,
        path: &str,
        index: usize,
        case: &Value,
        provider: &presentation::Provider,
    ) -> Result<()> {
        let data: TypedData = serde_json::from_value(case["data"].clone())?;
        let domain = &data.domain;
        let digest = data.eip712_signing_hash()?;
        if path == LOCAL {
            ensure!(
                case["digest"] == json!(digest),
                "wrong signing digest, got {digest}"
            );
        }
        let chain = if path == RARIBLE {
            // The field plan is indexed on Polygon. This fixture has no signed
            // chain and must miss in production even on the correct network.
            ensure!(domain.chain_id.is_none() && domain.salt.is_some());
            ensure!(evaluate_typed(137, Address::ZERO, &data).is_none());
            137
        } else {
            u64::try_from(domain.chain_id.ok_or_eyre("missing chain")?)?
        };
        let address = domain.verifying_contract.ok_or_eyre("missing verifier")?;
        let key = (chain, address, data.type_hash()?);
        let &id = typed_registry()
            .mappings
            .get(&key)
            .ok_or_else(|| eyre!("missing mapping {key:?}"))?;
        let plan = format_for(id);
        ensure!(source(plan) == path, "wrong source {}", source(plan));
        let operation = if path == RARIBLE {
            evaluate_typed_plan(chain, Address::ZERO, &data, plan)?
        } else {
            dispatch(chain, &data, plan)?
        };
        let rendered = presentation::render(&operation, provider)?;
        let mut expected = case["expected"].clone();
        correct_order_labels(path, &mut expected)?;
        ensure!(
            rendered == expected,
            "expected {expected}, rendered {rendered}"
        );
        self.cases.entry(key).or_default().push(index);
        self.samples.entry(id).or_insert(data);
        Ok(())
    }

    fn complete(&self) -> Result<String> {
        let mut report =
            format!("# fixtures-sha256\t{FIXTURES}\n# local-fixtures-sha256\t{LOCAL_PIN}\n");
        report.push_str("chain\tverifier\ttype_hash\tprimary_type\tdescriptor\ttests\tsupplemental\twallet_eligibility\n");
        let mut supplemental = 0;
        for (&key, &id) in &typed_registry().mappings {
            let (chain, address, hash) = key;
            let plan = format_for(id);
            let path = source(plan);
            let primary = &plan.primary_type;
            let tests = self.cases.get(&key);
            let check = if tests.is_none() || path == RARIBLE {
                supplemental += 1;
                self.supplement(key, id)
                    .wrap_err_with(|| format!("{path} {primary} {key:?}"))?
            } else {
                "-"
            };
            let cases = tests.map_or_else(|| "-".into(), |indices| format!("{indices:?}"));
            let eligibility = if path == RARIBLE {
                "fixture generic (chain absent, salt present)"
            } else if path == VELORA {
                "same-chain only; bridge orders generic"
            } else if primary == "Permit" {
                "built-in permit or generic foreign owner"
            } else if primary == "SafeTx" {
                "implementation format only; unlisted proxy generic"
            } else {
                "subject to admission, signed domain and display limits"
            };
            writeln!(
                report,
                "{chain}\t{address}\t{hash}\t{primary}\t{path}\t{cases}\t{check}\t{eligibility}"
            )?;
        }
        ensure!(
            supplemental == 1607,
            "unexpected supplemental count: {supplemental}"
        );
        Ok(report)
    }

    fn supplement(&self, (chain, address, hash): Key, id: u16) -> Result<&'static str> {
        let plan = format_for(id);
        ensure!(!plan.local, "missing local order vector on chain {chain}");
        let mut sample = if let Some(data) = self.samples.get(&id) {
            data.clone()
        } else {
            ensure!(source(plan) == MULTISIG, "missing typed fixture");
            multisig(plan)?
        };
        sample.domain.chain_id = Some(alloy::primitives::U256::from(chain));
        sample.domain.verifying_contract = Some(address);
        sample.domain.salt = None;
        if source(plan) == VELORA {
            // Replaying the original destination on another deployment
            // would turn this same-chain fixture into a bridge order.
            sample.message["bridge"]["destinationChainId"] = json!(chain);
        }
        ensure!(sample.type_hash()? == hash, "wrong sample type hash");
        let operation = dispatch(chain, &sample, plan)?;
        let display = presentation::render(&operation, &presentation::Provider::default())?;
        if source(plan) == MULTISIG {
            check_multisig(&sample, &display)?;
            Ok("multisig sample")
        } else {
            Ok("deployment replay")
        }
    }
}

// Keep every signed amount and its position in the comparison. Dutch V2
// has two recipients, so check the label on each repeated output.
fn correct_order_labels(path: &str, expected: &mut Value) -> Result<()> {
    let (original, label) = match path {
        "registry/1inch/eip712-AggregationRouterV6.json"
        | "registry/1inch/eip712-1inch-limit-order.json" => {
            ("Receive minimum", "Reference receive amount")
        }
        "registry/uniswap/eip712-UniswapX-LimitOrder.json" => ("Send", "Witness input"),
        "registry/uniswap/eip712-UniswapX-DutchOrder.json"
        | "registry/uniswap/eip712-UniswapX-ExclusiveDutchOrder.json" => {
            ("Spend max", "Starting input")
        }
        "registry/uniswap/eip712-uniswap-V2DutchOrder.json" => ("Spend max", "Base starting input"),
        _ => return Ok(()),
    };
    let row = &mut expected["fields"][2]["label"];
    ensure!(*row == original, "unexpected amount label in {path}");
    *row = json!(label);
    if path.starts_with("registry/uniswap/") {
        let title = expected["intent"]
            .as_str()
            .ok_or_eyre("missing order intent")?;
        expected["intent"] = json!(format!("Permit2 transfer · {title} format"));
        let fields = expected["fields"]
            .as_array_mut()
            .ok_or_eyre("missing fields")?;
        let (outputs, tail) = fields[3..].as_chunks_mut::<2>();
        ensure!(
            !outputs.is_empty() && tail.len() == 1,
            "unexpected witness fields"
        );
        for [output, _recipient] in outputs {
            let label = &mut output["label"];
            ensure!(
                *label == "Min amount to receive" || *label == "Minimum amounts to receive",
                "unexpected output in {path}"
            );
            *label = json!("Stated output (Permit2 does not enforce payment)");
        }
    }
    Ok(())
}

fn dispatch(chain: u64, data: &TypedData, plan: &TypedFormat) -> Result<Operation> {
    let operation = evaluate_typed(chain, Address::ZERO, data).ok_or_eyre("typed lookup missed")?;
    let result = operation.description.as_ref().map_err(|why| *why)?;
    ensure!(
        result.descriptor.source == source(plan) && result.format == &plan.format,
        "incorrect typed dispatch"
    );
    Ok(operation)
}

// The six Ledger Multisig formats have no corresponding testsv2 file.
// Use distinct, ordered entries and check that the hidden totp never appears.
fn multisig(plan: &TypedFormat) -> Result<TypedData> {
    Ok(serde_json::from_value(json!({
        "domain": {"name": "Ledger Multisig", "version": "1.0.0"},
        "types": plan.types,
        "primaryType": plan.primary_type,
        "message": {
            "totp": 17,
            "delegateAddress": Address::repeat_byte(0x33),
            "safeTxHash": B256::repeat_byte(0x44),
            "entries": [
                {"alias": "A", "address": Address::repeat_byte(0x11)},
                {"alias": "B", "address": Address::repeat_byte(0x22)}
            ]
        }
    }))?)
}

fn check_multisig(data: &TypedData, display: &Value) -> Result<()> {
    let message = &data.message;
    let fields = match data.primary_type.as_str() {
        "AddAddressBookEntry" => json!([
            {"label": "Address book alias", "value": "A"},
            {"label": "Address book alias", "value": "B"},
            {"label": "Address book address", "value": message["entries"][0]["address"]},
            {"label": "Address book address", "value": message["entries"][1]["address"]}
        ]),
        "DeleteRequest" => json!([{"label": "Safe TX hash", "value": message["safeTxHash"]}]),
        "AuthentAddressBook" => json!([]),
        "Delegate" | "AddProposer" | "RemoveProposer" => {
            json!([{"label": "Proposer address", "value": message["delegateAddress"]}])
        }
        _ => return Err(eyre!("unknown multisig type")),
    };
    ensure!(
        display["fields"] == fields,
        "expected {fields}, rendered {display}"
    );
    Ok(())
}

#[test]
fn rejects_missing_mapping_and_incorrect_order_expectation() {
    let mut mappings = typed_registry().mappings.clone();
    check_inventory(&mappings).unwrap();
    mappings.pop_first().unwrap();
    assert!(check_inventory(&mappings).is_err());

    let fixture: Fixture = serde_json::from_slice(VECTORS).unwrap();
    let mut case = fixture.tests[0].clone();
    let mut coverage = Coverage::default();
    coverage.case(LOCAL, 0, &case, &fixture.provider).unwrap();
    case["expected"]["fields"][0]["value"] = json!("wrong");
    assert!(coverage.case(LOCAL, 0, &case, &fixture.provider).is_err());
}
