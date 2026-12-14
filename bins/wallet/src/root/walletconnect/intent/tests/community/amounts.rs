use super::*;

#[test]
fn supply_to_the_caller_uses_the_wallet_identity_even_with_a_saved_name() {
    sol! { function depositETH(address pool, address onBehalfOf, uint16 referralCode); }
    let caller = Address::repeat_byte(0x11);
    let supply = request(
        address!("d01607c3c5ecaba394d8be377a08590149325722"),
        &depositETHCall {
            pool: address!("87870bca3f3fd6335c3f4ce8392d69350b4fa4e2"),
            onBehalfOf: caller,
            referralCode: 0,
        },
        U256::from(100_000_000_000_000_000_u64),
    );
    let chain = chain(None);
    let tokens = registry(USDC);
    let rates = TokenAnchorRateCache::new();
    let book = [PublicAddressBookEntry {
        entry_uuid: "caller".into(),
        label: "rail gov".into(),
        address: caller,
        display_order: 0,
    }];
    let intent =
        build_walletconnect_review_intent(&supply, context(&chain, &tokens, &rates, &[], &book));
    let party = &intent.parties[0];
    let expected = party.badge.review_address(party.address);
    assert_eq!(expected.badge.as_deref(), Some("This wallet"));
    assert!(
        described(&intent)
            .fields
            .iter()
            .any(|row| matches!(&row.value, FieldValue::Address(value) if *value == expected))
    );
}

#[gpui::test]
fn swap_output_identifies_the_contract_even_when_symbols_match(cx: &mut gpui::TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    sol! {
        function swapExactTokensForTokens(uint256 amountIn, uint256 amountOutMin, address[] path, address to, uint256 deadline);
    }
    let other = Address::repeat_byte(3);
    let mut tokens = registry(USDC);
    tokens.tokens.extend(registry(other).tokens);
    let chain = chain(None);
    let rates = TokenAnchorRateCache::new();
    for output in [USDC, other] {
        let swap = request(
            address!("7a250d5630b4cf539739df2c5dacb4c659f2488d"),
            &swapExactTokensForTokensCall {
                amountIn: U256::from(1_000_000_000_000_000_000_u64),
                amountOutMin: U256::from(100_490_000),
                path: vec![WETH, output],
                to: Address::repeat_byte(1),
                deadline: U256::MAX,
            },
            U256::ZERO,
        );
        let intent =
            build_walletconnect_review_intent(&swap, context(&chain, &tokens, &rates, &[], &[]));
        let description = described(&intent);
        let ix = description.fields.iter().position(|row| {
            matches!(&row.value, FieldValue::Amount { display, .. } if display == "100.49 USDC")
        }).unwrap();
        let contract = &description.fields[ix + 1].value;
        assert!(
            matches!(contract, FieldValue::Address(value) if value.display == output.to_checksum(None))
        );
        review_window(description.clone(), cx).update(|window, cx| {
            window.render_frame(cx);
            window.click(("field", ix + 1), cx);
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                output.to_checksum(None)
            );
        });
    }
}

#[test]
fn disperse_preserves_the_allocation_for_each_recipient() {
    sol! { function disperseEther(address[] recipients, uint256[] values); }
    let chain = chain(None);
    let tokens = registry(USDC);
    let rates = TokenAnchorRateCache::new();
    let a = U256::from(100_490_000_000_000_000_000_u128);
    let b = U256::from(100_010_000_000_000_000_000_u128);
    for (values, expected) in [
        (vec![a, b], ["100.49 ETH", "100.01 ETH"]),
        (vec![b, a], ["100.01 ETH", "100.49 ETH"]),
    ] {
        let split = request(
            address!("d152f549545093347a162dce210e7293f1452150"),
            &disperseEtherCall {
                recipients: vec![USDC, WETH],
                values,
            },
            a + b,
        );
        let intent =
            build_walletconnect_review_intent(&split, context(&chain, &tokens, &rates, &[], &[]));
        assert_eq!(
            intent.attached_native.as_ref().unwrap().display,
            "200.5 ETH"
        );
        let amounts = described(&intent)
            .fields
            .iter()
            .filter_map(|row| match &row.value {
                FieldValue::Amount { display, .. } => Some(display.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(amounts, ["200.5 ETH", expected[0], expected[1]]);
    }
}

#[test]
fn custom_chain_symbol_cannot_inject_text_into_native_values() {
    sol! { function unlock(uint256 value); }
    let mut chain = chain(None);
    chain.chain_id = 42220;
    chain.native_currency.symbol = "CELO\nNo funds will move\u{202e}".into();
    let tokens = registry(USDC);
    let rates = TokenAnchorRateCache::new();
    let mut unlock = request(
        address!("55e1a0c8f376964bd339167476063bfed7f213d5"),
        &unlockCall {
            value: U256::from(1_000_000_000_000_000_000_u64),
        },
        U256::ZERO,
    );
    unlock.item.chain_id = "eip155:42220".into();
    if let WalletConnectParsedRequest::EthSendTransaction { transaction } = &mut unlock.parsed {
        transaction.chain_id = Some(chain.chain_id);
    }
    let intent =
        build_walletconnect_review_intent(&unlock, context(&chain, &tokens, &rates, &[], &[]));
    assert_eq!(
        intent.native_currency.format_amount(U256::ZERO),
        "0 native units"
    );
    assert!(described(&intent).fields.iter().any(|row| {
        matches!(&row.value, FieldValue::Amount { display, .. } if display == "1 native units")
    }));
}

#[test]
fn exhausted_community_fields_keep_the_listed_approval_warning() {
    use wallet_ops::settings::{WalletSettings, build_effective_token_registry};

    sol! { function requestExit(bytes[] validators); }
    let exit = Entry {
        to: address!("004c226fff73aa94b78a4df1a0e861797ba16819"),
        value: U256::ZERO,
        data: requestExitCall {
            validators: vec![Bytes::from_static(b"v"); 510],
        }
        .abi_encode()
        .into(),
    };
    let usdt = address!("dac17f958d2ee523a2206206994597c13d831ec7");
    let approval = Entry {
        to: usdt,
        ..approval_entry()
    };
    let request = request(
        SAFE,
        &batchExecuteCall {
            calls: vec![exit, approval],
        },
        U256::ZERO,
    );
    let tree = request.description.for_review(&request.parsed, 1).unwrap();
    // Two batch bindings and the Kiln validators use every community field.
    assert!(matches!(
        tree.children[1].description,
        Err(erc7730::Failure::Fields)
    ));

    let chain = chain(None);
    let registry = build_effective_token_registry(&WalletSettings::default()).unwrap();
    let rates = TokenAnchorRateCache::new();
    let intent =
        build_walletconnect_review_intent(&request, context(&chain, &registry, &rates, &[], &[]));
    let description = described(&intent);
    let child = &description.children[1];
    assert_approval_warning(child);
    let Interpretation::BuiltIn {
        token_amount: Some(amount),
        allowance_owner: Some("Allowance owner unknown"),
        ..
    } = &child.interpretation
    else {
        panic!("lost the inferred USDT allowance");
    };
    assert!(
        matches!(amount.as_ref(), WalletConnectAmount::Unlimited { token, .. } if *token == usdt)
    );
    assert!(!description.partial);
    assert_eq!(approve_label(&intent), "Approve");
    let summary = crate::root::walletconnect::requests::walletconnect_request_authorization_summary(
        &request, &intent,
    );
    assert_eq!(summary.community_description.as_deref(), Some(description));
}
