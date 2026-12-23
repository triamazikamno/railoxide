//! The locked wallet's mixed approval previews. Neither credential reaches a worker.

use gpui::{Context, Window};
use wallet_ops::{BlockedShieldRescueUtxoId, SelfBroadcastGasFeeSelection, SponsoredIncentive};

use super::{
    ReviewStart, SpendAuthorizationCard, SpendAuthorizationHint, SpendAuthorizationIntent,
    SpendAuthorizationLabel, SpendAuthorizationSummary, SpendAuthorizationSummaryRow as Row,
    WalletRoot,
};
use crate::root::private_action::{
    SelfBroadcastFundingMode, SponsoredAuthorizationDisplay, append_sponsorship_authorization_rows,
    maximum_gas_fee_authorization_row,
};

#[derive(Clone, Copy, Debug)]
pub(in crate::root) enum ReviewExample {
    Payer,
    Executor,
    Source,
}

pub(super) struct Fixture {
    pub(super) role: &'static str,
    pub(super) reusable: bool,
}

impl WalletRoot {
    pub(in crate::root) fn open_fixture_review(
        &self,
        example: ReviewExample,
        stand_in: BlockedShieldRescueUtxoId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let (role, summary) = match example {
            ReviewExample::Payer => ("gas payer", send(SelfBroadcastFundingMode::PublicBalance)),
            ReviewExample::Executor => (
                "gas payer",
                send(SelfBroadcastFundingMode::PrivateSponsorship),
            ),
            ReviewExample::Source => ("swap source", swap()),
        };
        // This UTXO can't exist. The preview has no real operation to release on dismissal.
        self.open_review_dialog(
            SpendAuthorizationIntent::BlockedShieldRefund(stand_in),
            summary.with_context("Debug preview · Use “fixture” as the password."),
            ReviewStart::Fixture(Fixture {
                role,
                reusable: !matches!(example, ReviewExample::Executor),
            }),
            window,
            cx,
        );
    }
}

fn send(funding: SelfBroadcastFundingMode) -> SpendAuthorizationSummary {
    let mut rows = vec![
        Row::new("Amount", "0.5 WETH"),
        Row::new("Recipient", "0zk1exampleprivateaddressforpreviewonly").with_shortened_copyable(),
        Row::new("Delivery", "Self-broadcast"),
    ];
    append_sponsorship_authorization_rows(
        &mut rows,
        funding,
        SponsoredIncentive::Standard,
        Some(&SponsoredAuthorizationDisplay {
            gross_wrapped_native_spend: "0.002 WETH".into(),
            max_fee_per_gas: "3 gwei".into(),
            max_priority_fee_per_gas: "0.1 gwei".into(),
        }),
        Some("Savings · 0x1111…1111"),
    );
    if funding == SelfBroadcastFundingMode::PublicBalance {
        rows.push(maximum_gas_fee_authorization_row(
            SelfBroadcastGasFeeSelection::Auto,
            10_000_000_000,
        ));
    }
    SpendAuthorizationSummary::new(
        "Private send",
        "Review this private send before authorizing it.",
        rows,
    )
    .with_title_network(1)
}

fn swap() -> SpendAuthorizationSummary {
    SpendAuthorizationSummary::new(
        "Set up account and swap",
        "",
        vec![Row::new("Minimum received", "100 USDC")],
    )
    .with_steps(
        1,
        [
            SpendAuthorizationLabel::on_network("Set up account on", 42_161, ""),
            "Place order".into(),
        ],
        SpendAuthorizationHint::new(
            "Two steps",
            ["Set up a stealth account on Arbitrum One, then place the order on Ethereum."],
        ),
    )
    .with_cards(
        SpendAuthorizationCard::new("Sell", "0.05 WETH", None)
            .with_account("Savings", "0x1111111111111111111111111111111111111111"),
        SpendAuthorizationCard::new("Receive", "100.46 USDC", None)
            .with_line("Private balance on Arbitrum One"),
    )
    .with_compact_rows()
    .with_row_group(
        "Costs",
        "Up to 0.52 USDC",
        vec![
            Row::new("Setup fee", "0.45 USDC"),
            Row::new("Maximum setup fee", "0.52 USDC"),
        ],
    )
    .with_details(
        "Order terms",
        "0.5% price · 20 min",
        vec![
            ("Price tolerance", "0.5%"),
            ("Order valid for", "20 minutes after setup"),
        ],
        None,
    )
    .with_warnings(vec![
        "A blocked Shield can't be spent privately. A refund to the stealth account requires gas."
            .into(),
    ])
}
