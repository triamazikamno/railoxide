//! Run all indexed v2 calldata and typed-data fixtures and check each remaining effective format.
//! cargo run --locked --offline -p erc7730 --example conformance -- REGISTRY REPORT

use std::{collections::BTreeMap, env, fmt::Write, fs, path::Path};

use alloy::{hex, primitives::Selector};
use erc7730::{
    Call, Failure, Operation, decode, evaluate,
    plan::{Descriptor, Format},
    registry,
};
use eyre::{OptionExt, Result, WrapErr, ensure, eyre};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

mod input;
mod presentation;
#[path = "../compile/signature.rs"]
mod signature;
mod supplemental;
mod typed;

const FIXTURES: &str = "afc4541ee61afdd00b0f49c3ac680f960bee488f38f4596b0e18c0ef349eaa72";

fn main() -> Result<()> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let [root, report] = args.as_slice() else {
        return Err(eyre!("usage: conformance REGISTRY REPORT"));
    };
    let report = Path::new(report);
    let typed_report = report.with_file_name("typed-coverage.tsv");
    ensure!(
        report != typed_report,
        "choose a separate calldata report path"
    );
    let coverage = fixtures(Path::new(root))?;
    let calldata = complete(&coverage)?;
    let typed = typed::run(Path::new(root))?;
    fs::write(report, calldata)?;
    fs::write(typed_report, typed)?;
    Ok(())
}

#[derive(Deserialize)]
struct Fixture {
    descriptor: String,
    #[serde(default, rename = "dataProvider")]
    provider: presentation::Provider,
    tests: Vec<Value>,
}

type Files = BTreeMap<String, (&'static Descriptor, Vec<u8>)>;

// Use the compiler's path + NUL + big-endian size + content framing. Verify the
// entire set before allowing case-specific corrections on the same input bytes.
fn load(
    root: &Path,
    descriptors: impl Iterator<Item = &'static Descriptor>,
    pin: &str,
    count: usize,
) -> Result<Files> {
    let mut files = BTreeMap::new();
    for descriptor in descriptors {
        let (dir, filename) = descriptor
            .source
            .rsplit_once('/')
            .ok_or_eyre("bad source")?;
        let stem = filename
            .strip_suffix(".json")
            .ok_or_eyre("bad descriptor")?;
        let path = format!("{dir}/testsv2/{stem}.tests.json");
        match fs::read(root.join(&path)) {
            Ok(bytes) => {
                files.insert(path, (descriptor, bytes));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).wrap_err(path),
        }
    }
    let mut hash = Sha256::new();
    for (path, (_, bytes)) in &files {
        hash.update(path);
        hash.update([0]);
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    let digest = hex::encode(hash.finalize());
    ensure!(
        digest == pin && files.len() == count,
        "expected the pinned {count} indexed v2 files, got {} with digest {digest}",
        files.len()
    );
    Ok(files)
}

#[derive(Clone, Copy, Default)]
struct Counts {
    ordinary: usize,
    paired: usize,
    nested: usize,
    corrected: usize,
}

#[derive(Clone, Copy)]
enum Pass {
    Ordinary,
    Paired,
    Nested,
    Corrected,
}

impl Counts {
    const fn record(&mut self, pass: Pass) {
        match pass {
            Pass::Ordinary => self.ordinary += 1,
            Pass::Paired => self.paired += 1,
            Pass::Nested => self.nested += 1,
            Pass::Corrected => self.corrected += 1,
        }
    }
}

// A shared plan can be reached through many different descriptors. Never
// credit a fixture on one deployment to another descriptor using that plan.
type Coverage = BTreeMap<(&'static str, Selector), Counts>;

fn fixtures(root: &Path) -> Result<Coverage> {
    let mut coverage = Coverage::new();
    let mut totals = Counts::default();
    let mut failed = 0;
    for (path, (descriptor, bytes)) in load(root, registry().descriptors.iter(), FIXTURES, 604)? {
        let fixture: Fixture = serde_json::from_slice(&bytes).wrap_err_with(|| path.clone())?;
        let filename = descriptor.source.rsplit('/').next().unwrap();
        ensure!(
            fixture.descriptor == format!("../{filename}"),
            "{path}: wrong descriptor"
        );
        for (index, case) in fixture.tests.iter().enumerate() {
            match check_case(descriptor, case, &fixture.provider) {
                Ok((selector, pass)) => {
                    let key = (descriptor.source.as_str(), selector);
                    coverage.entry(key).or_default().record(pass);
                    totals.record(pass);
                }
                Err(error) => {
                    failed += 1;
                    eprintln!("{path} tests[{index}] {}: {error:#}", case["description"]);
                }
            }
        }
    }
    let Counts {
        ordinary,
        paired,
        nested,
        corrected,
    } = totals;
    let attempted = ordinary + paired + nested + corrected + failed;
    let skipped = 3320_usize.saturating_sub(attempted);
    println!(
        "Fixtures: {ordinary} ordinary, {paired} paired suffix, {nested} paired nested suffix, {corrected} corrected, {failed} failed, {skipped} skipped"
    );
    ensure!(
        (ordinary, paired, nested, corrected, failed, skipped) == (2996, 311, 1, 12, 0, 0),
        "fixture conformance failed"
    );
    Ok(coverage)
}

fn check_case(
    descriptor: &Descriptor,
    case: &Value,
    provider: &presentation::Provider,
) -> Result<(Selector, Pass)> {
    let (call, correction) = input::prepare(&descriptor.source, case)?;
    let selector = call.selector().ok_or_eyre("missing selector")?;
    let id = descriptor
        .formats
        .get(&selector)
        .ok_or_eyre("unknown selector")?;
    let format = &registry().formats[usize::from(*id)];
    let mut original = evaluate(call.clone());
    ensure!(original.call == call, "original call changed");
    let (operation, pass) = match (&original.description, &correction) {
        (Err(Failure::Abi), None) => (evaluate(prefix(call, format)?), Pass::Paired),
        (_, Some(_)) => (original, Pass::Corrected),
        (_, None)
            if descriptor.source == "registry/across/calldata-Ethereum_SpokePool.json"
                && case["description"] == "multicall, two deposits (encoded) - chain 1" =>
        {
            pair_nested(&mut original)?;
            (original, Pass::Nested)
        }
        (_, None) => (original, Pass::Ordinary),
    };
    let description = operation
        .description
        .as_ref()
        .map_err(|why| eyre!("opaque: {why:?}"))?;
    ensure!(
        description.descriptor.source == descriptor.source
            && description.format.signature == format.signature,
        "wrong dispatch for {selector}"
    );
    let rendered = presentation::render(&operation, provider)?;
    let original = &case["expected"];
    let expected = correction.as_ref().unwrap_or(original);
    if original != expected {
        ensure!(rendered != *original, "obsolete fixture correction");
    }
    ensure!(
        rendered == *expected,
        "expected {expected}, rendered {rendered}"
    );
    Ok((selector, pass))
}

// The canonical Across multicall contains a copy of a suffixed deposit as
// its second child. Check the original partial tree before substituting the
// strictly decoded child prefix for comparison in this runner alone.
fn pair_nested(operation: &mut Operation) -> Result<()> {
    ensure!(operation.is_partial());
    let outer = operation.description.as_mut().map_err(|why| *why)?;
    let [first, second] = outer.children.as_mut_slice() else {
        return Err(eyre!("expected two deposits"));
    };
    ensure!(first.description.is_ok() && matches!(second.description, Err(Failure::Abi)));
    ensure!(outer.fields[1].value == erc7730::Value::Bytes(second.call.data.clone()));
    let selector = second
        .call
        .selector()
        .ok_or_eyre("missing child selector")?;
    let id = outer
        .descriptor
        .formats
        .get(&selector)
        .ok_or_eyre("missing deposit")?;
    let canonical = prefix(second.call.clone(), &registry().formats[usize::from(*id)])?;
    ensure!(hex::encode(&second.call.data[canonical.data.len()..]) == "1dc0de006473c0de");
    second.description = evaluate(canonical).description;
    ensure!(second.description.is_ok());
    Ok(())
}

// Only for a pinned fixture rejected by the production ABI decoder. A canonical
// argument list is word-aligned, even if the suffix is itself one or more full
// words. Try strictly shorter slices of the original bytes with the same shape.
// Strict Alloy decoding checks full consumption of that prefix. Never alter its context.
fn prefix(mut call: Call, format: &Format) -> Result<Call> {
    let boundary = (4..call.data.len())
        .step_by(32)
        .rev()
        .find(|&len| decode(format.shape, &call.data[..len]).is_some())
        .ok_or_eyre("no strict canonical prefix")?;
    call.data = call.data.slice(..boundary);
    Ok(call)
}

fn complete(coverage: &Coverage) -> Result<String> {
    let mut report = format!("# fixtures-sha256\t{FIXTURES}\n");
    report.push_str("descriptor\tselector\tsignature\tordinary\tpaired_suffix\tnested_suffix\tcorrected\tsupplemental\n");
    let mut gaps = Vec::new();
    let mut suffix_only = 0;
    for descriptor in &registry().descriptors {
        let source = descriptor.source.as_str();
        for (&selector, &id) in &descriptor.formats {
            let format = &registry().formats[usize::from(id)];
            let signature = &format.signature;
            let counts = coverage.get(&(source, selector));
            if counts.is_none() {
                gaps.push((descriptor, selector, format));
            }
            let Counts {
                ordinary,
                paired,
                nested,
                corrected,
            } = counts.copied().unwrap_or_default();
            if (ordinary, nested, corrected) == (0, 0, 0) && paired > 0 {
                suffix_only += 1;
            }
            writeln!(
                report,
                "{source}\t{selector}\t{signature}\t{ordinary}\t{paired}\t{nested}\t{corrected}\t{}",
                u8::from(counts.is_none())
            )?;
        }
    }
    let failed = check_gaps(&gaps);
    let supplemental = gaps.len() - failed;
    let tested = coverage.len();
    println!(
        "Formats: {tested} fixture-backed ({suffix_only} suffix-only), {supplemental} supplemental, {failed} failed"
    );
    ensure!(
        (tested, suffix_only, supplemental, failed) == (2617, 257, 684, 0),
        "incomplete format coverage"
    );
    Ok(report)
}

fn check_gaps(gaps: &[(&Descriptor, Selector, &Format)]) -> usize {
    let mut failed = 0;
    for &(descriptor, selector, format) in gaps {
        if let Err(error) = supplemental::check(descriptor, selector, format) {
            failed += 1;
            eprintln!("{} {}: {error:#}", descriptor.source, format.signature);
        }
    }
    failed
}
