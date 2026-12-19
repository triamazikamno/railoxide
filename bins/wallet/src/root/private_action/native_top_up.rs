use super::{
    Address, EffectiveTokenRegistry, FeeHandlingMode, U256,
    format_token_amount_ceiling_for_display, native_token_display_label,
    native_top_up_required_wrapped_native_amount_for_fee_mode,
};

/// Why a top-up can't be planned on a chain that offers one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::root) enum NativeTopUpUnavailable {
    NativeOutput,
    MissingRecipientOrAmount,
    /// The private balance holds less than `required` wrapped native; `with_amount` when that
    /// includes the entered amount, the unshield token being the wrapped native token.
    Balance {
        required: U256,
        with_amount: bool,
    },
}

/// In the order `unshield_native_top_up_state_from_inputs` checks. `amount` is `None` when the
/// recipient or the amount is missing or invalid.
pub(in crate::root) fn native_top_up_unavailable(
    token: Address,
    wrapped_native_token: Address,
    unwrap: bool,
    amount: Option<U256>,
    fee_mode: FeeHandlingMode,
    top_up_amount: U256,
) -> NativeTopUpUnavailable {
    if unwrap {
        return NativeTopUpUnavailable::NativeOutput;
    }
    let Some(amount) = amount else {
        return NativeTopUpUnavailable::MissingRecipientOrAmount;
    };
    NativeTopUpUnavailable::Balance {
        required: native_top_up_required_wrapped_native_amount_for_fee_mode(
            token,
            wrapped_native_token,
            amount,
            fee_mode,
            top_up_amount,
        ),
        with_amount: token == wrapped_native_token,
    }
}

pub(in crate::root) fn native_top_up_unavailable_text(
    reason: NativeTopUpUnavailable,
    chain_id: u64,
    wrapped_native_token: Address,
    registry: Option<&EffectiveTokenRegistry>,
) -> String {
    // Required amounts round up so the hint never names less than is needed.
    let format_required = |required| {
        format_token_amount_ceiling_for_display(chain_id, wrapped_native_token, required, registry)
    };
    match reason {
        NativeTopUpUnavailable::NativeOutput => format!(
            "Not available when the output is {}.",
            native_token_display_label(chain_id)
        ),
        NativeTopUpUnavailable::MissingRecipientOrAmount => {
            "Enter a recipient and an amount first.".to_owned()
        }
        NativeTopUpUnavailable::Balance {
            required,
            with_amount: false,
        } => format!(
            "The private balance can't fund the top-up, which needs {}.",
            format_required(required)
        ),
        NativeTopUpUnavailable::Balance {
            required,
            with_amount: true,
        } => format!(
            "The private balance can't fund the amount and the top-up together, which need {}.",
            format_required(required)
        ),
    }
}
