use alloy::{
    primitives::{B256, Bytes, address},
    sol,
    sol_types::SolCall,
};

use super::super::community::{Description, FieldValue, InferredCall, Interpretation};
use super::*;

const SAFE: Address = address!("2cc8475177918e8C4d840150b68815A4b6f0f5f3");
const POSITIONS: Address = address!("c36442b4a4522e871399cd717abdd847ab11fe88");
const WETH: Address = address!("c02aaa39b223fe8d0a0e5c4f27ead9083c756cc2");
const USDC: Address = address!("a0b86991c6218b36c1d19d4a2e9eb0ce3606eb48");

sol! {
    function requestWithdrawals(uint256[] amounts, address owner);
    function setLimits(address adapter, uint256 assets, uint256 share);
    function confidentialTransfer(address to, bytes32 amount);
    function burn(uint256 tokenId);
    function sendMessage(address target, bytes message, uint32 gasLimit);
    function transfer(address to, uint256 amount);
    function approve(address spender, uint256 amount);
    function deposit();
    struct PoolKey { address token0; address token1; bytes32 config; }
    struct Node { PoolKey poolKey; uint96 sqrtRatioLimit; uint256 skipAhead; }
    struct TokenAmount { address token; int128 amount; }
    function swapAllowPartialFill(Node node, TokenAmount tokenAmount);
    function commitVote(bytes32 identifier, uint256 time, bytes ancillaryData, bytes32 hash);
    struct Entry { address to; uint256 value; bytes data; }
    function batchExecute(Entry[] calls);
    struct Route { uint8 swapType; address extRouter; bytes extCalldata; bool needScale; }
    struct Swap { address tokenIn; address tokenOut; uint256 minOut; Route swapData; }
    function swapTokensToTokens(address pendleSwap, Swap[] swaps, uint256[] netSwaps);
}

fn request(target: Address, call: &impl SolCall, value: U256) -> WalletConnectRequestUi {
    let mut tx = transaction(Address::repeat_byte(0x11), Some(target), value);
    tx.data = Some(alloy::hex::encode_prefixed(call.abi_encode()));
    let parsed = WalletConnectParsedRequest::EthSendTransaction { transaction: tx };
    let item = parsed.desktop_approval(7, "topic", "dapp", "eip155:1", None, None);
    let mut request = request_with(parsed, item.decoded_transaction);
    request.item.expiry_timestamp = None;
    request
}

fn decode(request: &WalletConnectRequestUi) -> erc7730::Description {
    let WalletConnectParsedRequest::EthSendTransaction { transaction } = &request.parsed else {
        unreachable!()
    };
    transaction.community_description(1).unwrap()
}

fn described<'a>(intent: &'a WalletConnectIntentView<'_>) -> &'a Description {
    let WalletConnectHeroSummary::ContractCall {
        description: Some(description),
        ..
    } = &intent.hero.summary
    else {
        panic!("missing community description");
    };
    description
}

#[test]
fn plain_intent_uses_local_names_and_units_without_adopting_descriptor_thresholds() {
    let adapter = Address::repeat_byte(3);
    let request = request(
        address!("073db5f29d670e66bde5c520c12d4f4faeaac39d"),
        &setLimitsCall {
            adapter,
            assets: U256::MAX,
            share: U256::from(125_000_000_000_000_000_u64),
        },
        U256::ZERO,
    );
    let chain = chain(None);
    let registry = registry(USDC);
    let rates = TokenAnchorRateCache::new();
    let book = [PublicAddressBookEntry {
        entry_uuid: "adapter".into(),
        label: "Saved adapter".into(),
        address: adapter,
        display_order: 0,
    }];
    let empty = EffectiveTokenRegistry {
        tokens: BTreeMap::new(),
    };
    let initial =
        build_walletconnect_review_intent(&request, context(&chain, &empty, &rates, &[], &[]));
    let initial_fields = &described(&initial).fields;
    assert_eq!(
        initial_fields[1].value,
        FieldValue::Text(adapter.to_checksum(None))
    );
    assert!(
        matches!(&initial_fields[2].value, FieldValue::Amount { display, .. } if display.contains("decimals unknown"))
    );
    let cached = request.description.cached_for_test().unwrap();
    let authorization = request.clone();
    let intent = build_walletconnect_review_intent(
        &authorization,
        context(&chain, &registry, &rates, &[], &book),
    );
    assert!(std::ptr::eq(
        cached,
        authorization.description.cached_for_test().unwrap()
    ));
    let description = described(&intent);
    assert_eq!(description.intent, "Set adapter allocation limits");
    assert_undecoded_warning(&authorization, &intent);
    let fields = &description.fields;
    assert_eq!(
        fields[1].value,
        FieldValue::Text(format!("Saved adapter ({adapter})"))
    );
    let expected = format_token_amount_for_display(1, USDC, U256::MAX, Some(&registry));
    assert!(
        matches!(&fields[2].value, FieldValue::Amount { raw, display, .. }
        if raw.uint() == Some(U256::MAX) && display == &expected)
    );
    assert_eq!(fields[3].value, FieldValue::Text("12.5%".into()));
}

fn assert_undecoded_warning(
    request: &WalletConnectRequestUi,
    intent: &WalletConnectIntentView<'_>,
) {
    // Until the community disclosure is rendered, both surfaces still warn.
    assert!(
        intent
            .risks
            .iter()
            .any(|risk| matches!(risk, WalletConnectRisk::UndecodedContractCall { .. }))
    );
    let summary =
        super::super::super::requests::walletconnect_request_authorization_summary(request, intent);
    assert!(
        summary
            .warnings_for_test()
            .iter()
            .any(|warning| warning.contains("Undecoded contract call"))
    );
}

#[test]
fn lido_beneficiary_distinguishes_encoded_owner_and_call_sender() {
    // WithdrawalQueueERC721 v2 cases 0 and 12.
    let queue = address!("889edc2edab5f40e902b864ad4d7ade8e412f9b1");
    let explicit = address!("ba782baf2ee66f6fc76a711b6554975afb2805e4");
    let withdrawal = |owner| requestWithdrawalsCall {
        amounts: vec![U256::from(1_101_279_150_423_731_u64)],
        owner,
    };
    let chain = chain(None);
    let registry = registry(USDC);
    let rates = TokenAnchorRateCache::new();
    let beneficiary = |request: WalletConnectRequestUi| {
        let tree = decode(&request);
        let mut context = context(&chain, &registry, &rates, &[], &[]);
        context.description = Some(&tree);
        let intent = build_walletconnect_intent(&request, context);
        let root = described(&intent);
        let description = match root.children.as_slice() {
            [] => root,
            [
                InferredCall {
                    interpretation: Interpretation::Community(child),
                    ..
                },
            ] => child,
            _ => panic!("missing nested withdrawal"),
        };
        description.fields[1].value.clone()
    };
    let zero = Address::ZERO;
    let sender = Address::repeat_byte(0x11);
    assert_eq!(
        beneficiary(request(queue, &withdrawal(explicit), U256::ZERO)),
        FieldValue::Text(explicit.to_checksum(None))
    );
    assert_eq!(
        beneficiary(request(queue, &withdrawal(zero), U256::ZERO)),
        FieldValue::Text(format!("Sender {sender} (encoded as {zero})"))
    );
    let data = Bytes::from(withdrawal(zero).abi_encode());
    let bound = swap_batch(queue, vec![data.clone()]);
    assert_eq!(
        beneficiary(bound),
        FieldValue::Text(format!(
            "Inferred sender {} (encoded as {zero})",
            Address::repeat_byte(6)
        ))
    );
    let unknown = batchExecuteCall {
        calls: vec![Entry {
            to: queue,
            value: U256::ZERO,
            data,
        }],
    };
    assert_eq!(
        beneficiary(request(SAFE, &unknown, U256::ZERO)),
        FieldValue::Text(format!("Sender unknown (encoded as {zero})"))
    );
}

#[test]
fn nft_and_encrypted_fields_do_not_invent_asset_names_or_amounts() {
    let receiver = Address::repeat_byte(3);
    let chain = chain(None);
    let registry = registry(POSITIONS);
    let rates = TokenAnchorRateCache::new();
    let book = [PublicAddressBookEntry {
        entry_uuid: "receiver".into(),
        label: "Private label".into(),
        address: receiver,
        display_order: 0,
    }];
    let mut context = context(&chain, &registry, &rates, &[], &book);
    let burn = request(POSITIONS, &burnCall { tokenId: U256::MAX }, U256::ZERO);
    let nft = decode(&burn);
    context.description = Some(&nft);
    let intent = build_walletconnect_intent(&burn, context);
    assert_eq!(
        described(&intent).fields[0].value,
        FieldValue::Text(format!("{POSITIONS} #{}", U256::MAX))
    );

    let encrypted = request(
        address!("1f6a937119c0c34db0a2c4f000386a3bfd4a9e73"),
        &confidentialTransferCall {
            to: receiver,
            amount: B256::repeat_byte(0xff),
        },
        U256::ZERO,
    );
    let tree = decode(&encrypted);
    context.description = Some(&tree);
    let intent = build_walletconnect_intent(&encrypted, context);
    let fields = &described(&intent).fields;
    assert_eq!(
        fields[0].value,
        FieldValue::Text("[Encrypted Amount]".into())
    );
    assert_eq!(
        fields[1].value,
        FieldValue::Text(receiver.to_checksum(None))
    );
}

#[test]
fn unlisted_child_uses_destination_metadata_and_never_borrows_outer_units() {
    let token = Address::repeat_byte(4);
    let raw = U256::MAX - U256::ONE;
    let message = transferCall {
        to: Address::repeat_byte(5),
        amount: raw,
    }
    .abi_encode()
    .into();
    let request = request(
        address!("866E82a600A1414e583f7F13623F1aC5d58b0Afa"),
        &sendMessageCall {
            target: token,
            message,
            gasLimit: 200_000,
        },
        U256::from(1234),
    );
    let tree = decode(&request);
    let mut chain = chain(None);
    chain.native_currency.symbol = "COIN".into();
    chain.native_currency.decimals = 3;
    let registry = registry(token);
    let rates = TokenAnchorRateCache::new();
    let mut context = context(&chain, &registry, &rates, &[], &[]);
    context.description = Some(&tree);
    let intent = build_walletconnect_intent(&request, context);
    let description = described(&intent);
    assert!(!description.partial);
    assert!(
        matches!(&description.fields[0].value, FieldValue::Amount { raw, display, .. } if raw.uint() == Some(U256::from(1234)) && display == "1.23 COIN")
    );
    assert_eq!(
        intent.attached_native.as_ref().unwrap().display,
        "1.23 COIN"
    );
    let child = &description.children[0];
    assert_eq!(child.call.chain_id, 8453);
    assert!(
        child
            .native_display
            .as_ref()
            .unwrap()
            .contains("decimals unknown")
    );
    let Interpretation::BuiltIn {
        token_amount: Some(amount),
        ..
    } = &child.interpretation
    else {
        panic!("unlisted ERC-20 transfer should be recognized");
    };
    assert!(
        matches!(amount.as_ref(), WalletConnectAmount::RawToken { token: contract, raw: units, decimals_unknown: true, .. }
        if *contract == token && *units == raw)
    );

    let mut destination = chain.clone();
    destination.chain_id = 8453;
    destination.native_currency.symbol = "BASE".into();
    destination.native_currency.decimals = 2;
    let chains = std::iter::once(destination).collect();
    context.chains = &chains;
    let updated = build_walletconnect_intent(&request, context);
    assert_eq!(
        described(&updated).children[0].native_display.as_deref(),
        Some("12.34 BASE")
    );
}

#[test]
fn expired_request_cannot_start_a_description_during_redraw() {
    let mut expired = request(WETH, &depositCall {}, U256::ONE);
    expired.item.expiry_timestamp = Some(0);
    let chain = chain(None);
    let registry = registry(WETH);
    let rates = TokenAnchorRateCache::new();
    let intent =
        build_walletconnect_review_intent(&expired, context(&chain, &registry, &rates, &[], &[]));
    assert!(expired.description.cached_for_test().is_none());
    assert_undecoded_warning(&expired, &intent);
}

#[test]
fn configured_wrap_wins_at_the_root_and_inside_a_batch() {
    let deposit = depositCall {};
    let direct = request(WETH, &deposit, U256::ONE);
    let batch = request(
        address!("2cc8475177918e8C4d840150b68815A4b6f0f5f3"),
        &batchExecuteCall {
            calls: vec![Entry {
                to: WETH,
                value: U256::ONE,
                data: deposit.abi_encode().into(),
            }],
        },
        U256::ZERO,
    );
    let registry = registry(WETH);
    let rates = TokenAnchorRateCache::new();
    let mut chain = chain(None);
    for wrapped in [Some(WETH), None, Some(USDC)] {
        chain.wrapped_native_token = wrapped;
        let context = context(&chain, &registry, &rates, &[], &[]);
        let intent = build_walletconnect_review_intent(&direct, context);
        let nested = build_walletconnect_review_intent(&batch, context);
        let child = &described(&nested).children[0].interpretation;
        if wrapped == Some(WETH) {
            assert!(matches!(
                direct.description.cached_for_test(),
                Some(Some(_))
            ));
            assert_eq!(intent.action, WalletConnectIntentAction::Wrap);
            assert!(matches!(
                child,
                Interpretation::BuiltIn {
                    kind: WalletConnectDecodedCallKind::WrappedDeposit,
                    ..
                }
            ));
        } else {
            assert_eq!(described(&intent).intent, "Wrap");
            assert!(matches!(child, Interpretation::Community(_)));
        }
    }
}

fn swap_batch(router: Address, calls: Vec<Bytes>) -> WalletConnectRequestUi {
    let swaps = calls
        .into_iter()
        .map(|data| Swap {
            tokenIn: Address::ZERO,
            tokenOut: USDC,
            minOut: U256::ONE,
            swapData: Route {
                swapType: 1,
                extRouter: router,
                extCalldata: data,
                needScale: false,
            },
        })
        .collect::<Vec<_>>();
    request(
        address!("888888888889758f76e7103c6cbf23abbf58f946"),
        &swapTokensToTokensCall {
            pendleSwap: Address::repeat_byte(6),
            netSwaps: vec![U256::ONE; swaps.len()],
            swaps,
        },
        U256::ONE,
    )
}

fn approve_label(intent: &WalletConnectIntentView<'_>) -> &'static str {
    crate::root::walletconnect::walletconnect_request_approve_label(
        false,
        false,
        false,
        walletconnect_risks_grant_unlimited_allowance(&intent.risks),
    )
}

#[test]
fn hidden_approvals_keep_unknown_ownership_and_do_not_change_the_batch_action() {
    let spender = Address::repeat_byte(4);
    let approve = |amount| approveCall { spender, amount }.abi_encode();
    let mut suffixed = approve(U256::MAX);
    suffixed.push(0xaa);
    let finite = U256::MAX - U256::ONE;
    let request = swap_batch(
        POSITIONS,
        vec![
            approve(U256::MAX).into(),
            suffixed.clone().into(),
            approve(finite).into(),
        ],
    );
    let tree = decode(&request);
    let chain = chain(None);
    let registry = registry(USDC);
    let rates = TokenAnchorRateCache::new();
    let mut context = context(&chain, &registry, &rates, &[], &[]);
    context.description = Some(&tree);
    let intent = build_walletconnect_intent(&request, context);
    let description = described(&intent);
    assert_eq!(description.intent, "Swap tokens");
    assert_eq!(intent.action, WalletConnectIntentAction::ContractCall);
    assert_eq!(approve_label(&intent), "Approve");
    assert!(description.partial);
    assert!(
        description
            .fields
            .iter()
            .all(|row| !matches!(row.value, FieldValue::Child(_)))
    );
    let [first, opaque, last] = description.children.as_slice() else {
        panic!("lost a route");
    };
    assert!(matches!(opaque.interpretation, Interpretation::Opaque(_)));
    assert_eq!(opaque.call.data.as_ref(), suffixed);
    assert_inferred_approval(first, spender, U256::MAX);
    assert_inferred_approval(last, spender, finite);
}

fn assert_inferred_approval(child: &InferredCall, spender: Address, cap: U256) {
    assert_eq!(child.call.from, Some(Address::repeat_byte(6)));
    let Interpretation::BuiltIn {
        kind:
            WalletConnectDecodedCallKind::Erc20Approve {
                spender: actual,
                amount,
            },
        token_amount: Some(token),
        allowance_owner: Some("Allowance owner unknown"),
        warnings,
    } = &child.interpretation
    else {
        panic!("inferred approval lost its qualification");
    };
    assert_eq!((*actual, *amount), (spender, cap));
    assert!(warnings.iter().any(|text| text.contains("unrecognised")));
    let conditional = warnings.iter().any(|text| {
        text.contains("If executed")
            && text.contains("approving account")
            && text.contains(&spender.to_checksum(None))
    });
    if cap == U256::MAX {
        assert!(conditional);
        assert!(
            matches!(token.as_ref(), WalletConnectAmount::Unlimited { token: POSITIONS, raw, unrecognised_contract: true, .. } if *raw == cap)
        );
    } else {
        assert!(!conditional);
        assert!(
            matches!(token.as_ref(), WalletConnectAmount::RawToken { token: POSITIONS, raw, .. } if *raw == cap)
        );
    }
}

#[test]
fn direct_approval_overrides_the_listed_operator_description_and_retains_its_action() {
    let spender = Address::repeat_byte(4);
    let direct = request(
        POSITIONS,
        &approveCall {
            spender,
            amount: U256::MAX,
        },
        U256::ZERO,
    );
    let tree = decode(&direct);
    let chain = chain(None);
    let registry = registry(POSITIONS);
    let rates = TokenAnchorRateCache::new();
    let mut context = context(&chain, &registry, &rates, &[], &[]);
    context.description = Some(&tree);
    let intent = build_walletconnect_intent(&direct, context);
    assert_eq!(intent.action, WalletConnectIntentAction::Approve);
    assert_eq!(intent.hero.summary, WalletConnectHeroSummary::Amount);
    assert_eq!(
        intent.risks,
        [WalletConnectRisk::UnlimitedAllowance { spender }]
    );
    assert_eq!(approve_label(&intent), "Approve unlimited");
}

fn vote_entry(size: usize) -> Entry {
    Entry {
        to: address!("004395edb43EFca9885CEdad51EC9fAf93Bd34ac"),
        value: U256::ZERO,
        data: commitVoteCall {
            identifier: B256::ZERO,
            time: U256::ZERO,
            ancillaryData: vec![0x42; size].into(),
            hash: B256::ZERO,
        }
        .abi_encode()
        .into(),
    }
}

fn approval_entry() -> Entry {
    Entry {
        to: USDC,
        value: U256::ZERO,
        data: approveCall {
            spender: WETH,
            amount: U256::MAX,
        }
        .abi_encode()
        .into(),
    }
}

fn assert_approval_warning(child: &InferredCall) {
    assert!(matches!(&child.interpretation, Interpretation::BuiltIn {
        kind: WalletConnectDecodedCallKind::Erc20Approve { spender: WETH, amount: U256::MAX },
        warnings, ..
    } if warnings.iter().any(|warning| warning.contains("approving account"))));
}

fn batch_description(calls: Vec<Entry>) -> Description {
    let request = request(SAFE, &batchExecuteCall { calls }, U256::ZERO);
    let tree = decode(&request);
    let chain = chain(None);
    let registry = registry(USDC);
    let rates = TokenAnchorRateCache::new();
    let mut context = context(&chain, &registry, &rates, &[], &[]);
    context.description = Some(&tree);
    let intent = build_walletconnect_intent(&request, context);
    let WalletConnectHeroSummary::ContractCall {
        description: Some(batch),
        ..
    } = intent.hero.summary
    else {
        panic!("lost batch description");
    };
    *batch
}

#[test]
fn nested_text_budget_keeps_the_first_vote_and_discloses_the_second() {
    let vote = vote_entry(16 * 1024);
    let description = batch_description(vec![vote.clone(), vote.clone(), approval_entry()]);
    assert!(description.partial);
    assert!(matches!(
        description.children[0].interpretation,
        Interpretation::Community(_)
    ));
    assert!(matches!(
        description.children[1].interpretation,
        Interpretation::Opaque(erc7730::Failure::Text)
    ));
    assert_eq!(description.children[1].call.data, vote.data);
    assert_approval_warning(&description.children[2]);
}

#[test]
fn oversized_vote_cannot_hide_a_nested_approval_in_either_order() {
    let vote = vote_entry(32 * 1024);
    let nested = Entry {
        to: SAFE,
        value: U256::ZERO,
        data: batchExecuteCall {
            calls: vec![approval_entry()],
        }
        .abi_encode()
        .into(),
    };
    for vote_index in [0, 1] {
        let mut calls = vec![nested.clone()];
        calls.insert(vote_index, vote.clone());
        let description = batch_description(calls);
        assert!(description.partial);
        let opaque = &description.children[vote_index];
        assert!(matches!(
            opaque.interpretation,
            Interpretation::Opaque(erc7730::Failure::Text)
        ));
        assert_eq!(opaque.call.data, vote.data);
        let Interpretation::Community(batch) = &description.children[1 - vote_index].interpretation
        else {
            panic!("lost nested approval batch");
        };
        assert!(!batch.partial);
        assert_approval_warning(&batch.children[0]);
    }
}

#[test]
fn over_budget_messenger_rows_leave_the_approval_inspectable() {
    let messenger = Entry {
        to: address!("866E82a600A1414e583f7F13623F1aC5d58b0Afa"),
        value: U256::ZERO,
        data: sendMessageCall {
            target: USDC,
            message: approval_entry().data,
            gasLimit: 200_000,
        }
        .abi_encode()
        .into(),
    };
    let description = batch_description(vec![vote_entry(32 * 1024), messenger]);
    let Interpretation::Community(message) = &description.children[1].interpretation else {
        panic!("lost messenger's child");
    };
    assert!(message.partial);
    assert_eq!(message.field_failure, Some(erc7730::Failure::Text));
    assert_approval_warning(&message.children[0]);
}

#[test]
fn signed_swap_amount_keeps_the_sign_with_local_token_units() {
    let request = request(
        address!("d26f20001a72a18c002b00e6710000d68700ce00"),
        &swapAllowPartialFillCall {
            node: Node {
                poolKey: PoolKey {
                    token0: USDC,
                    token1: WETH,
                    config: B256::ZERO,
                },
                sqrtRatioLimit: alloy::primitives::aliases::U96::ZERO,
                skipAhead: U256::ZERO,
            },
            tokenAmount: TokenAmount {
                token: USDC,
                amount: -1_500_000,
            },
        },
        U256::ZERO,
    );
    let tree = decode(&request);
    let chain = chain(None);
    let rates = TokenAnchorRateCache::new();
    for token in [USDC, WETH] {
        let registry = registry(token);
        let mut context = context(&chain, &registry, &rates, &[], &[]);
        context.description = Some(&tree);
        let intent = build_walletconnect_intent(&request, context);
        let FieldValue::Amount {
            raw,
            display,
            asset,
        } = &described(&intent).fields[0].value
        else {
            panic!("lost signed amount");
        };
        assert_eq!(asset.unwrap().address, Some(USDC));
        assert!(matches!(raw, erc7730::Value::Int(n, _) if n.to_string() == "-1500000"));
        if token == USDC {
            assert_eq!(display, "-1.5 USDC");
        } else {
            assert!(display.starts_with("-1500000 raw token units"));
            assert!(display.contains("decimals unknown"));
        }
    }
}
