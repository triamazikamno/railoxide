use serde_json::{Value, json};

pub(super) fn select_private_output(
    input: &mut Value,
    kind: &str,
    asset: &str,
    default_unwrap_asset: Option<&str>,
) {
    // Reopening the same selection must preserve an explicit output choice.
    let reset_defaults =
        input["kind"] != kind || input["asset"] != asset || input.get("unwrap").is_none();
    if reset_defaults {
        input["unwrap"] = (kind == "unshield" && default_unwrap_asset == Some(asset)).into();
        input["native_top_up"] = false.into();
    }
    input["kind"] = kind.into();
    input["asset"] = asset.into();
}

pub(super) fn select_default_signer(input: &mut Value, options: &Value) -> bool {
    // Fill only a blank signer; the desktop refuses an explicit choice that became ineligible.
    let Some(signer) = options["default_signer"].as_str() else {
        return false;
    };
    if input["delivery"]["mode"] != "self_broadcast" || !input["delivery"]["signer"].is_null() {
        return false;
    }
    input["delivery"]["signer"] = signer.into();
    true
}

/// Must list every field of the desktop's draft input: an estimate counts as current only while the
/// desktop's echo equals this input.
pub(super) fn public_input(account: &str, chain_id: &Value, kind: &str) -> Value {
    json!({"account":account, "chain_id":chain_id, "kind":kind,
        "asset":"native", "amount":"", "recipient":"", "address_book_entry":null,
        "fee":{"mode":"normal"}, "approval":"exact", "max":false})
}

pub(super) fn select_public_mode(input: &mut Value, kind: &str, mimic_railway: bool) {
    if input["kind"] != kind || input.get("mimic_railway").is_none() {
        input["mimic_railway"] = mimic_railway.into();
    }
    input["kind"] = kind.into();
}
