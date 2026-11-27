use serde_json::Value;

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

pub(super) fn select_public_mode(input: &mut Value, kind: &str, mimic_railway: bool) {
    if input["kind"] != kind || input.get("mimic_railway").is_none() {
        input["mimic_railway"] = mimic_railway.into();
    }
    input["kind"] = kind.into();
}
