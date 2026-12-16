mod typed;

use alloy::{
    primitives::{Address, B256, Bytes, U256, address},
    sol,
    sol_types::SolCall,
};

use crate::{Call, Failure, Operation, TextBudget, Value, evaluate};

const SAFE: Address = address!("2cc8475177918e8C4d840150b68815A4b6f0f5f3");
const UMA: Address = address!("004395edb43EFca9885CEdad51EC9fAf93Bd34ac");

sol! {
    function sendMessage(address target, bytes message, uint32 gasLimit);
    function renouncePositionManagerRole(address user);
    struct Entry { address to; uint256 value; bytes data; }
    function batchExecute(Entry[] calls);
    function multicall(bytes[] data);
    function stake(uint128 amount);
    function commitVote(bytes32 identifier, uint256 time, bytes ancillaryData, bytes32 hash);
    function requestExit(bytes[] validators);
}

fn review(target: Address, data: Bytes) -> Operation {
    evaluate(Call {
        chain_id: 1,
        to: Some(target),
        from: Some(Address::repeat_byte(1)),
        value: Some(U256::from(17)),
        data,
    })
}

fn batch(data: Vec<Bytes>) -> Bytes {
    multicallCall { data }.abi_encode().into()
}

fn stake_data() -> Bytes {
    stakeCall { amount: 123 }.abi_encode().into()
}

fn children(op: &Operation) -> &[Operation] {
    &op.description.as_ref().unwrap().children
}

#[test]
fn messenger_looks_up_the_destination_and_binds_its_spender_as_child_from() {
    let messenger = address!("866E82a600A1414e583f7F13623F1aC5d58b0Afa");
    let spender = address!("4200000000000000000000000000000000000007");
    let target = address!("A238Dd80C259a72e81d7e4664a9801593F98d1c5");
    let message = renouncePositionManagerRoleCall {
        user: Address::repeat_byte(2),
    }
    .abi_encode()
    .into();
    let send = sendMessageCall {
        target,
        message,
        gasLimit: 200_000,
    };
    let outer = review(messenger, send.abi_encode().into());
    assert!(!outer.is_partial());
    assert_eq!(outer.call.chain_id, 1);
    assert_eq!(outer.call.to, Some(messenger));
    let child = &children(&outer)[0];
    assert_eq!(child.call.chain_id, 8453);
    assert_eq!(child.call.to, Some(target));
    assert_eq!(child.call.from, Some(spender));
    assert_eq!(child.call.value, Some(U256::from(17)));
    let fields = &child.description.as_ref().unwrap().fields;
    assert_eq!(fields[0].value, Value::Address(spender));
}

#[test]
fn mixed_batch_keeps_tuple_bindings_and_discloses_the_entire_suffixed_child() {
    let mut suffixed = stake_data().to_vec();
    suffixed.extend([0xab; 8]);
    let nested = batch(vec![suffixed.clone().into(), stake_data()]);
    let first = Entry {
        to: UMA,
        value: U256::from(9),
        data: nested.clone(),
    };
    let second = Entry {
        to: Address::ZERO,
        value: U256::from(8),
        data: Bytes::from_static(&[1, 2]),
    };
    let outer = batchExecuteCall {
        calls: vec![first, second],
    };
    let result = review(SAFE, outer.abi_encode().into());
    assert!(result.is_partial());
    let [multi, unknown] = children(&result) else {
        panic!("lost batch entry");
    };
    assert_eq!(multi.position, Some(0));
    assert_eq!(multi.call.to, Some(UMA));
    assert_eq!(multi.call.value, Some(U256::from(9)));
    assert_eq!(multi.call.data, nested);
    assert_eq!(unknown.position, Some(1));
    assert_eq!(unknown.call.to, Some(Address::ZERO));
    assert_eq!(unknown.call.value, Some(U256::from(8)));
    assert_eq!(unknown.call.data.as_ref(), &[1, 2]);
    assert_eq!(unknown.call.selector(), None);
    assert!(unknown.description.is_err());

    assert!(multi.is_partial());
    let [opaque, stake] = children(multi) else {
        panic!("lost multicall entry");
    };
    assert_eq!(opaque.call.to, Some(UMA));
    assert_eq!(opaque.call.data.as_ref(), suffixed);
    assert_eq!(opaque.call.selector(), Some(stakeCall::SELECTOR.into()));
    assert!(matches!(opaque.description, Err(Failure::Abi)));
    assert_eq!(stake.call.to, Some(UMA));
    assert_eq!(stake.call.value, None);
    assert_eq!(stake.call.from, None);
    let fields = &stake.description.as_ref().unwrap().fields;
    assert_eq!(fields[0].value, Value::Uint(U256::from(123), 128));
}

#[test]
fn call_limit_falls_back_at_the_batch_whose_children_would_be_truncated() {
    let full = review(UMA, batch(vec![stake_data(); 63]));
    assert_eq!(children(&full).len(), 63);
    assert!(!full.is_partial());
    let over = review(UMA, batch(vec![stake_data(); 64]));
    assert!(matches!(over.description, Err(Failure::Calls)));

    // A wide branch cannot claim the last slot needed to disclose its sibling.
    let wide = batch(vec![stake_data(); 62]);
    let mixed = review(UMA, batch(vec![wide.clone(), stake_data()]));
    let [opaque, sibling] = children(&mixed) else {
        panic!("lost sibling");
    };
    assert!(matches!(opaque.description, Err(Failure::Calls)));
    assert_eq!(opaque.call.data, wide);
    assert!(sibling.description.is_ok());
}

#[test]
fn depth_limit_preserves_the_last_complete_level() {
    let mut data = batch(vec![stake_data()]);
    for _ in 0..4 {
        data = batch(vec![data]);
    }
    let root = review(UMA, data);
    assert!(root.is_partial());
    let mut current = &root;
    for _ in 0..5 {
        current = &children(current)[0];
    }
    assert!(matches!(current.description, Err(Failure::Depth)));
    assert_eq!(current.call.data, stake_data());
}

#[test]
fn expanded_fields_share_one_allowance_across_siblings() {
    let exit = |count| Entry {
        to: address!("004c226fff73aa94b78a4df1a0e861797ba16819"),
        value: U256::ZERO,
        data: requestExitCall {
            validators: vec![Bytes::from_static(b"validator"); count],
        }
        .abi_encode()
        .into(),
    };
    // Two batch fields plus the two expanded validator lists.
    for count in [255, 256] {
        let safe = batchExecuteCall {
            calls: vec![exit(255), exit(count)],
        };
        let root = review(SAFE, safe.abi_encode().into());
        let [first, second] = children(&root) else {
            panic!("lost validator list");
        };
        assert_eq!(first.description.as_ref().unwrap().fields.len(), 255);
        if count == 255 {
            assert_eq!(second.description.as_ref().unwrap().fields.len(), count);
            assert!(!root.is_partial());
        } else {
            assert!(matches!(second.description, Err(Failure::Fields)));
            assert!(root.is_partial());
        }
    }
}

#[test]
fn nested_bytes_are_charged_at_each_level_and_across_siblings() {
    let vote = |len| {
        commitVoteCall {
            identifier: B256::ZERO,
            time: U256::ZERO,
            ancillaryData: vec![0x42; len].into(),
            hash: B256::ZERO,
        }
        .abi_encode()
        .into()
    };
    // Eight calls including three small siblings put the total on a word
    // boundary. Charge the two large payloads at all three levels.
    for extra in [0, 32] {
        let a: Bytes = vote(174_368);
        let b: Bytes = vote(174_368 + extra);
        let left = batch(vec![a.clone()]);
        let right = batch(vec![b.clone()]);
        let mut calls = vec![stake_data(); 3];
        calls.extend([left, right]);
        let nested = calls.iter().map(|call| call.len()).sum::<usize>() + a.len() + b.len();
        let data = batch(calls);
        assert_eq!(data.len() + nested, 1024 * 1024 + extra * 3);
        let signed = crate::evaluate_typed(1, Address::ZERO, &typed::safe(&data, 0)).unwrap();
        for root in [&review(UMA, data), &children(&signed)[0]] {
            assert!(children(&children(root)[3])[0].description.is_ok());
            let last = &children(&children(root)[4])[0];
            if extra == 0 {
                assert!(!root.is_partial());
            } else {
                assert!(root.is_partial());
                assert!(matches!(last.description, Err(Failure::Bytes)));
                assert_eq!(last.call.data, b);
            }
        }
    }
}

#[test]
fn rendered_text_counts_utf8_bytes_across_fields_without_truncating() {
    let mut budget = TextBudget::default();
    let value = "é".repeat(32 * 1024 - 1);
    budget.write(format_args!("{value}")).unwrap();
    assert_eq!(budget.write(format_args!("é")).unwrap(), "é");
    assert!(matches!(
        budget.write(format_args!("x")),
        Err(Failure::Text)
    ));
}

#[test]
fn inherited_vault_requires_exact_dispatch_and_canonical_input() {
    sol! { function deposit(uint256 assets, address receiver); }
    let vault = address!("95EeF579155cd2C5510F312c8fA39208c3Be01a8");
    let receiver = Address::repeat_byte(3);
    let data = depositCall {
        assets: U256::MAX,
        receiver,
    }
    .abi_encode();
    let result = review(vault, data.clone().into());
    let fields = result.description.unwrap().fields;
    assert_eq!(fields[0].value, Value::Uint(U256::MAX, 256));
    assert_eq!(
        fields[0].asset.unwrap().address,
        Some(address!("dAC17F958D2ee523a2206206994597C13D831ec7"))
    );
    assert_eq!(fields[1].value, Value::String("Re7USDT".into()));
    assert_eq!(fields[2].value, Value::Address(receiver));

    let mut wrong_chain = result.call;
    wrong_chain.chain_id = 8453;
    assert!(matches!(
        evaluate(wrong_chain).description,
        Err(Failure::Deployment)
    ));
    assert!(matches!(
        review(Address::ZERO, data.clone().into()).description,
        Err(Failure::Deployment)
    ));
    let mut wrong_selector = data.clone();
    wrong_selector[0] ^= 1;
    assert!(matches!(
        review(vault, wrong_selector.into()).description,
        Err(Failure::Selector)
    ));
    let mut dirty = data.clone();
    dirty[36] = 1;
    assert!(matches!(
        review(vault, dirty.into()).description,
        Err(Failure::Abi)
    ));
    let mut suffixed = data;
    suffixed.extend([0xab; 8]);
    let opaque = review(vault, suffixed.clone().into());
    assert!(matches!(opaque.description, Err(Failure::Abi)));
    assert_eq!(opaque.call.data.as_ref(), suffixed);
}

#[test]
fn failed_hidden_condition_invalidates_only_the_affected_call() {
    // The position manager's refundETH description requires @.value == 0.
    sol! { function refundETH(); }
    let refund = |value| Entry {
        to: address!("C36442b4a4522E871399CD717aBDD847Ab11FE88"),
        data: refundETHCall {}.abi_encode().into(),
        value,
    };
    let outer = batchExecuteCall {
        calls: vec![refund(U256::from(1)), refund(U256::ZERO)],
    };
    let result = review(SAFE, outer.abi_encode().into());
    let [paid, free] = children(&result) else {
        panic!("lost refund")
    };
    assert!(matches!(paid.description, Err(Failure::Condition)));
    assert!(free.description.is_ok());
}
