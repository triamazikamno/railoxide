use super::*;

/// The delegated account the External order test signs on, with its pricing and what each of
/// its orders signs with besides its review and swap use.
pub(super) struct ExternalOrders<'a> {
    pub(super) owner: &'a ExecutorOwner,
    pub(super) store: &'a ExecutorStore,
    pub(super) delegated: crate::DelegatedSwapExecutor,
    pub(super) executor: Address,
    pub(super) swap_profile: &'a crate::settings::SwapProfile,
    pub(super) quote: &'a CowQuote,
    pub(super) isolation: OperationNetworkIsolation,
    pub(super) transaction: &'a Transaction,
    pub(super) input: &'a Utxo,
    pub(super) output_pois: &'a OutputPois,
    pub(super) authorization: &'a crate::DesktopPrivateSpendAuthorization,
    pub(super) orderbook: &'a CowOrderbookClient,
    pub(super) anchors: &'a crate::TokenAnchorRateCache,
    pub(super) tokens: &'a crate::settings::EffectiveTokenRegistry,
    pub(super) submissions: &'a Submissions,
}

/// The account's record.
fn account_record(orders: &ExternalOrders<'_>) -> ExecutorRecord {
    orders
        .store
        .records()
        .unwrap()
        .into_iter()
        .find(|record| record.operation() == orders.delegated.operation())
        .unwrap()
}

/// The receiver of the order the orderbook received last.
fn last_submitted_receiver(orders: &ExternalOrders<'_>) -> Address {
    let body = orders.submissions.lock().unwrap().last().unwrap().1.clone();
    submitted_order(&body).receiver
}

/// Records that the order `uid` expired, then waits out the deadline the fixture advances.
async fn end_order(orders: &ExternalOrders<'_>, uid: OrderUid, expired: &SwapOrderObservations) {
    orders
        .store
        .record_swap_observations(orders.delegated.operation(), uid, expired.clone())
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1_100)).await;
}

/// Signs `review` at its suggested minimum for `swap_use` of the account, without a bridge.
async fn issue_for_use(
    orders: &ExternalOrders<'_>,
    review: &crate::SwapReview,
    swap_use: crate::vault::SwapUseId,
) -> SwapOrderOutcome {
    orders
        .owner
        .issue_swap_order(crate::SwapOrderSigning {
            review,
            swap_use,
            private_minimum: review.suggested_private_minimum(),
            price_acknowledged: true,
            transactions: vec![orders.transaction.clone()],
            inputs: std::slice::from_ref(orders.input),
            change_output_pois: Vec::new(),
            output_pois: orders.output_pois,
            authorization: orders.authorization,
            orderbook: orders.orderbook,
            anchor_cache: orders.anchors,
            token_registry: orders.tokens,
            bridge: None,
            destination_minimum: None,
            destination: None,
            continuing_minimum: None,
        })
        .await
        .unwrap()
}

/// Signs `review` for `swap_use`, checks that the submitted order pays the account itself, and
/// returns its uid.
async fn issue_to_itself(
    orders: &ExternalOrders<'_>,
    review: &crate::SwapReview,
    swap_use: crate::vault::SwapUseId,
) -> OrderUid {
    let SwapOrderOutcome::Submitted { uid } = issue_for_use(orders, review, swap_use).await else {
        panic!("a reused account's order to itself is signed");
    };
    assert_eq!(last_submitted_receiver(orders), orders.executor);
    uid
}

/// After the account's last order ends, claims the account for a new use that delivers
/// `self_receiving` to the account itself, signs that use's first order and, after it ends,
/// the retry. Then speeds up the open retry at `gas_price_wei`.
pub(super) async fn self_receiving_orders(
    orders: &ExternalOrders<'_>,
    self_receiving: &crate::SwapReview,
    expired: &SwapOrderObservations,
    gas_price_wei: u128,
) {
    let reuse = crate::vault::SwapUseId::random().unwrap();
    let last = account_record(orders)
        .swap()
        .unwrap()
        .orders()
        .last()
        .unwrap()
        .uid();
    end_order(orders, last, expired).await;
    orders
        .store
        .claim_swap_pair(crate::vault::SwapPairClaim {
            id: reuse,
            source: crate::vault::SwapAccountChoice::Existing(orders.delegated.operation()),
            delegate: account_record(orders).delegate(),
            purpose_summary: None,
            assets: Vec::new(),
            approval: self_receiving
                .approval(self_receiving.suggested_private_minimum(), true)
                .unwrap(),
            destination: None,
        })
        .unwrap();
    let first = issue_to_itself(orders, self_receiving, reuse).await;
    end_order(orders, first, expired).await;
    let retry = issue_to_itself(orders, self_receiving, reuse).await;
    speed_up_to_itself(orders, reuse, retry, gas_price_wei).await;
}

/// Speeds up the open order `open` of the use `reuse` at `gas_price_wei`, and checks that the
/// speed-up pays the account itself and invalidates `open`.
async fn speed_up_to_itself(
    orders: &ExternalOrders<'_>,
    reuse: crate::vault::SwapUseId,
    open: OrderUid,
    gas_price_wei: u128,
) {
    // A speed-up of that open order keeps the use, so it may deliver to the account as well.
    // A higher gas price lowers its minimum below the open order's.
    let plan = speed_up_plan(
        orders.store,
        orders.swap_profile,
        orders.delegated,
        std::slice::from_ref(orders.input),
        open,
    )
    .unwrap();
    assert_eq!(
        plan.speed_up().map(|speed_up| speed_up.swap_use),
        Some(reuse)
    );
    let sped_up = crate::price_swap_review(
        plan,
        orders.quote.clone(),
        SwapPrice::Unverified,
        U256::from(25),
        U256::from(25),
        50,
        GAS_SHARE_BALANCED_BPS,
        Duration::from_mins(10),
        gas_price_wei,
        U256::ZERO,
        orders.isolation,
    )
    .unwrap();
    assert!(matches!(
        issue_for_use(orders, &sped_up, reuse).await,
        SwapOrderOutcome::Submitted { .. }
    ));
    assert_eq!(last_submitted_receiver(orders), orders.executor);
    assert_eq!(
        account_record(orders)
            .swap()
            .unwrap()
            .orders()
            .last()
            .unwrap()
            .invalidates(),
        Some(open)
    );
}
