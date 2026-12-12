//! Fixture-only envelope decoding and corrections for registry 39ec5423.

use alloy::{
    consensus::{SignableTransaction, Transaction, TxEnvelope, TypedTransaction},
    eips::{Decodable2718, eip2718::Eip2718Error},
    hex,
    primitives::U256,
    rlp,
};
use erc7730::Call;
use eyre::{OptionExt, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

// Bound to the runner's verified fixture digest as well as each descriptor
// and case. A new pin needs a fresh investigation before reusing a correction.
const REVIEWED: &str = "afc4541ee61afdd00b0f49c3ac680f960bee488f38f4596b0e18c0ef349eaa72";

pub(super) fn prepare(source: &str, case: &Value) -> Result<(Call, Option<Value>)> {
    let name = case["description"]
        .as_str()
        .ok_or_eyre("missing description")?;
    let raw = hex::decode(case["rawTx"].as_str().ok_or_eyre("missing rawTx")?)?;
    let expected = &case["expected"];
    let (tx, correction) = match (super::FIXTURES, source, name) {
        (
            REVIEWED,
            "registry/wormhole/calldata-CircleIntegration.json",
            "CircleIntegration upgradeContract"
            | "CircleIntegration updateWormholeFinality"
            | "CircleIntegration registerEmitterAndDomain"
            | "CircleIntegration initialize",
        )
        | (
            REVIEWED,
            "registry/wormhole/calldata-TokenBridge.json",
            "TokenBridge completeTransferAndUnwrapETH"
            | "TokenBridge createWrapped"
            | "TokenBridge updateWrapped"
            | "TokenBridge initialize"
            | "TokenBridge registerChain"
            | "TokenBridge upgrade"
            | "TokenBridge submitRecoverChainId",
        ) => {
            let tx = wormhole(&raw)?;
            eprintln!("{source} / {name}: RLP value 0x00 rejected, checking canonical zero 0x80");
            (tx, Some(expected.clone()))
        }
        (
            REVIEWED,
            "registry/kiln/calldata-kiln-fee-splitter-factory.json",
            "Create and Stake - chain 1",
        ) => {
            let tx = transaction(&raw)?;
            let corrected = kiln(&tx, expected)?;
            eprintln!("{source} / {name}: missing first nested field 'Total ETH sent' (33.2 ETH)");
            (tx, Some(corrected))
        }
        _ => (transaction(&raw)?, None),
    };
    let call = Call {
        chain_id: tx.chain_id().ok_or_eyre("missing chain id")?,
        to: tx.to(),
        from: Option::deserialize(&case["from"])?,
        value: Some(tx.value()),
        data: tx.input().clone(),
    };
    Ok((call, correction))
}

fn transaction(raw: &[u8]) -> Result<TypedTransaction> {
    // Both signing payloads and signed envelopes occur in rawTx. Alloy's
    // unsigned legacy decoder also accepts signatures, treating v as chain id.
    // Only use its result if it reproduces the signing payload. Signed decoding
    // gives Bedrock chain 4200 and WETH chains 8453 and 10 without corrections.
    let mut unsigned = raw;
    if let Ok(tx) = TypedTransaction::decode_unsigned(&mut unsigned)
        && tx.encoded_for_signing() == raw
    {
        return Ok(tx);
    }
    Ok(TxEnvelope::decode_2718_exact(raw)?.into_typed_transaction())
}

fn wormhole(raw: &[u8]) -> Result<TypedTransaction> {
    // Reproduce Alloy's rejection first. The seventh EIP-1559 element is
    // exactly one zero byte. RLP integer zero is the empty string. Both
    // occupy one byte on the wire, so every other byte stays unchanged.
    let mut unsigned = raw;
    ensure!(matches!(
        TypedTransaction::decode_unsigned(&mut unsigned),
        Err(Eip2718Error::RlpError(rlp::Error::LeadingZero))
    ));
    let mut list = raw.strip_prefix(&[2]).ok_or_eyre("expected EIP-1559")?;
    let rlp::PayloadView::List(fields) = rlp::Header::decode_raw(&mut list)? else {
        bail!("expected transaction list");
    };
    ensure!(list.is_empty() && fields.len() == 9 && fields[6] == [0]);
    let offset = raw.len() - fields[6..].iter().map(|field| field.len()).sum::<usize>();
    let mut corrected = raw.to_vec();
    corrected[offset] = rlp::EMPTY_STRING_CODE;
    let tx = TypedTransaction::decode_unsigned(&mut corrected.as_slice())?;
    ensure!(tx.value().is_zero() && tx.encoded_for_signing() == corrected);
    Ok(tx)
}

fn kiln(tx: &TypedTransaction, expected: &Value) -> Result<Value> {
    // createSplitterAndCall (608c54d4) binds amountPath to @.value. At
    // 0x576834cB068e677db4aFF6ca245c7bde16C3867e, batchDepositCustom
    // (fe37d829) starts with an always-visible amount at @.value. The final
    // Amount Per Validator instead reads a separate argument of equal value.
    ensure!(tx.value() == U256::from(33_200_000_000_000_000_000_u128));
    let mut corrected = expected.clone();
    let fields = corrected["fields"][3]["value"]["fields"]
        .as_array_mut()
        .ok_or_eyre("missing nested Kiln fields")?;
    ensure!(fields.len() == 7 && fields[0]["label"] == "Validators");
    fields.insert(0, json!({"label":"Total ETH sent", "value":"33.2 ETH"}));
    Ok(corrected)
}
