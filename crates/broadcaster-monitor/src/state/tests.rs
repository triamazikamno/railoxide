use super::*;
use alloy::primitives::address;
use alloy::uint;
use std::time::UNIX_EPOCH;

fn sample_row(chain_id: u64, token: Address, fee: u64, fees_id: &str) -> FeeRow {
    sample_row_with_metadata(chain_id, token, fee, fees_id, 1, "8.2.3", Vec::new())
}

fn sample_row_with_metadata(
    chain_id: u64,
    token: Address,
    fee: u64,
    fees_id: &str,
    available_wallets: u32,
    version: &str,
    required_poi_list_keys: Vec<Arc<str>>,
) -> FeeRow {
    FeeRow {
        chain_id,
        railgun_address: Arc::from("0zk-test"),
        token_address: token,
        fee: U256::from(fee),
        fees_id: Arc::from(fees_id),
        fee_expiration: SystemTime::now(),
        available_wallets,
        version: Arc::from(version),
        relay_adapt: Some(address!("0000000000000000000000000000000000000003")),
        relay_adapt_7702: Some(address!("0000000000000000000000000000000000000004")),
        required_poi_list_keys,
        identifier: None,
        last_seen: SystemTime::now(),
        reliability: 1.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn announcement_row(
    chain_id: u64,
    broadcaster: &str,
    token: Address,
    fee: u64,
    fees_id: &str,
    received_at: SystemTime,
    fee_expiration: SystemTime,
) -> FeeRow {
    let mut row = sample_row(chain_id, token, fee, fees_id);
    row.railgun_address = Arc::from(broadcaster);
    row.last_seen = received_at;
    row.fee_expiration = fee_expiration;
    row
}

#[test]
fn upsert_replaces_existing_row_for_same_key() {
    let mut state = MonitorState::new();
    let token = address!("0000000000000000000000000000000000000001");
    state.upsert_fee(sample_row(1, token, 100, "a"));
    state.upsert_fee(sample_row(1, token, 200, "b"));

    let rows = state.fee_rows();
    assert_eq!(
        rows.len(),
        1,
        "same (chain, broadcaster, token) must not duplicate"
    );
    let row = &rows[0];
    assert_eq!(row.fee, uint!(200_U256));
    assert_eq!(row.fees_id.as_ref(), "b");
}

#[test]
fn upsert_replaces_metadata_for_same_key() {
    let mut state = MonitorState::new();
    let token = address!("0000000000000000000000000000000000000001");
    state.upsert_fee(sample_row_with_metadata(
        1,
        token,
        100,
        "a",
        0,
        "7.9.0",
        Vec::new(),
    ));
    state.upsert_fee(sample_row_with_metadata(
        1,
        token,
        200,
        "b",
        2,
        "8.2.3",
        vec![Arc::from("poi-list")],
    ));

    let rows = state.fee_rows();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.available_wallets, 2);
    assert_eq!(row.version.as_ref(), "8.2.3");
    assert_eq!(row.required_poi_list_keys, vec![Arc::from("poi-list")]);
}

#[test]
fn upsert_keeps_separate_rows_per_token() {
    let mut state = MonitorState::new();
    let t1 = address!("0000000000000000000000000000000000000001");
    let t2 = address!("0000000000000000000000000000000000000002");
    state.upsert_fee(sample_row(1, t1, 100, "a"));
    state.upsert_fee(sample_row(1, t2, 200, "b"));
    assert_eq!(state.fee_rows().len(), 2);
}

#[test]
fn upsert_keeps_separate_rows_per_chain() {
    let mut state = MonitorState::new();
    let token = address!("0000000000000000000000000000000000000001");
    state.upsert_fee(sample_row(1, token, 100, "a"));
    state.upsert_fee(sample_row(137, token, 200, "b"));
    assert_eq!(state.fee_rows().len(), 2);
}

fn admit_verified(
    state: &mut MonitorState,
    chain_id: u64,
    broadcaster: &Arc<str>,
    token_fees: &[(Address, u64)],
    fees_id: &str,
    wall_now: SystemTime,
    monotonic_now: Instant,
    expiration: SystemTime,
) -> FeeAnnouncementAdmission {
    let rows = token_fees
        .iter()
        .map(|(token, fee)| {
            announcement_row(
                chain_id,
                broadcaster,
                *token,
                *fee,
                fees_id,
                wall_now,
                expiration,
            )
        })
        .collect();
    state.admit_fee_announcement(
        chain_id,
        broadcaster,
        expiration,
        wall_now,
        monotonic_now,
        rows,
    )
}

fn visible_fees_id(
    state: &MonitorState,
    chain_id: u64,
    broadcaster: &str,
    token: Address,
) -> Option<Arc<str>> {
    state
        .fee_rows()
        .into_iter()
        .find(|row| {
            row.chain_id == chain_id
                && row.railgun_address.as_ref() == broadcaster
                && row.token_address == token
        })
        .map(|row| row.fees_id)
}

#[test]
fn early_verified_update_is_pending_then_promoted_without_another_message() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster: Arc<str> = Arc::from("0zk-a");
    let token = address!("0000000000000000000000000000000000000001");
    let first_expiration = wall + Duration::from_mins(2);
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(token, 100)],
            "first",
            wall,
            monotonic,
            first_expiration,
        ),
        FeeAnnouncementAdmission::Applied {
            revision: Some(1),
            visible_rows: 1,
        }
    );

    let early_wall = wall + Duration::from_secs(10);
    let early_expiration = early_wall + Duration::from_mins(2);
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(token, 200)],
            "early",
            early_wall,
            monotonic + Duration::from_secs(10),
            early_expiration,
        ),
        FeeAnnouncementAdmission::Pending {
            deadline: monotonic + Duration::from_secs(40),
            revision: None,
        }
    );
    assert_eq!(state.rev(), 1);
    assert_eq!(state.fee_rows()[0].fees_id.as_ref(), "first");
    assert_eq!(
        state.promote_due_fee_announcements(
            monotonic + Duration::from_secs(39),
            wall + Duration::from_secs(39),
        ),
        [] as [u64; 0]
    );
    assert_eq!(
        state.promote_due_fee_announcements(
            monotonic + Duration::from_secs(40),
            wall + Duration::from_secs(40),
        ),
        vec![2]
    );
    assert_eq!(state.fee_rows()[0].fees_id.as_ref(), "early");
}

#[test]
fn pending_updates_coalesce_to_greatest_signed_expiration() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster: Arc<str> = Arc::from("0zk-a");
    let token = address!("0000000000000000000000000000000000000001");
    admit_verified(
        &mut state,
        1,
        &broadcaster,
        &[(token, 100)],
        "first",
        wall,
        monotonic,
        wall + Duration::from_mins(5),
    );
    admit_verified(
        &mut state,
        1,
        &broadcaster,
        &[(token, 200)],
        "pending-a",
        wall + Duration::from_secs(10),
        monotonic + Duration::from_secs(10),
        wall + Duration::from_secs(310),
    );
    admit_verified(
        &mut state,
        1,
        &broadcaster,
        &[(token, 300)],
        "pending-b",
        wall + Duration::from_secs(20),
        monotonic + Duration::from_secs(20),
        wall + Duration::from_secs(320),
    );
    for (fees_id, candidate_expiration) in [
        ("out-of-order", wall + Duration::from_secs(315)),
        ("equal-conflict", wall + Duration::from_secs(320)),
    ] {
        assert_eq!(
            admit_verified(
                &mut state,
                1,
                &broadcaster,
                &[(token, 999)],
                fees_id,
                wall + Duration::from_secs(30),
                monotonic + Duration::from_secs(30),
                candidate_expiration,
            ),
            FeeAnnouncementAdmission::Rejected { revision: None }
        );
    }
    // Stale for `token`, fresh for an unseen token: only the fresh row is admitted.
    let other_token = address!("0000000000000000000000000000000000000002");
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(token, 999), (other_token, 400)],
            "mixed",
            wall + Duration::from_secs(30),
            monotonic + Duration::from_secs(30),
            wall + Duration::from_secs(319),
        ),
        FeeAnnouncementAdmission::Pending {
            deadline: monotonic + Duration::from_mins(1),
            revision: None,
        }
    );

    assert_eq!(state.rev(), 1);
    assert_eq!(
        state.promote_due_fee_announcements(
            monotonic + Duration::from_mins(1),
            wall + Duration::from_mins(1),
        ),
        vec![2]
    );
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster, token).as_deref(),
        Some("pending-b")
    );
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster, other_token).as_deref(),
        Some("mixed")
    );
}

#[test]
fn verified_admission_rejects_expired_and_non_increasing_expiration() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster: Arc<str> = Arc::from("0zk-a");
    let token = address!("0000000000000000000000000000000000000001");
    let expiration = wall + Duration::from_mins(2);
    admit_verified(
        &mut state,
        1,
        &broadcaster,
        &[(token, 100)],
        "first",
        wall,
        monotonic,
        expiration,
    );

    for rejected_expiration in [expiration - Duration::from_secs(1), expiration] {
        assert_eq!(
            admit_verified(
                &mut state,
                1,
                &broadcaster,
                &[(token, 200)],
                "replay",
                wall + Duration::from_secs(1),
                monotonic + Duration::from_secs(1),
                rejected_expiration,
            ),
            FeeAnnouncementAdmission::Rejected { revision: None }
        );
    }
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(token, 300)],
            "expired",
            expiration + Duration::from_secs(2),
            monotonic + Duration::from_secs(2),
            expiration + Duration::from_secs(1),
        ),
        FeeAnnouncementAdmission::Rejected { revision: None }
    );
    assert_eq!(state.rev(), 1);
    assert_eq!(state.fee_rows()[0].fees_id.as_ref(), "first");
}

#[test]
fn refresh_deadline_is_ttl_third_capped_at_one_minute() {
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster: Arc<str> = Arc::from("0zk-a");
    let token = address!("0000000000000000000000000000000000000001");

    for (ttl, expected_interval) in [(120, 40), (300, 60)] {
        let mut state = MonitorState::new();
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(token, 100)],
            "first",
            wall,
            monotonic,
            wall + Duration::from_secs(ttl),
        );
        assert_eq!(
            admit_verified(
                &mut state,
                1,
                &broadcaster,
                &[(token, 200)],
                "early",
                wall + Duration::from_secs(1),
                monotonic + Duration::from_secs(1),
                wall + Duration::from_secs(ttl + 1),
            ),
            FeeAnnouncementAdmission::Pending {
                deadline: monotonic + Duration::from_secs(expected_interval),
                revision: None,
            }
        );
    }
}

#[test]
fn short_lived_pending_offer_brings_refresh_forward() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster: Arc<str> = Arc::from("0zk-a");
    let replayed = address!("0000000000000000000000000000000000000001");
    let genuine = address!("0000000000000000000000000000000000000002");
    let replay_expiration = wall + Duration::from_mins(25);
    admit_verified(
        &mut state,
        1,
        &broadcaster,
        &[(replayed, 100)],
        "replay",
        wall,
        monotonic,
        replay_expiration,
    );

    // A 30-second offer is due within 10 seconds, before the replay's one-minute deadline.
    let genuine_wall = wall + Duration::from_secs(10);
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(genuine, 200)],
            "genuine",
            genuine_wall,
            monotonic + Duration::from_secs(10),
            genuine_wall + Duration::from_secs(30),
        ),
        FeeAnnouncementAdmission::Pending {
            deadline: monotonic + Duration::from_secs(20),
            revision: None,
        }
    );
    // A later long-lived offer does not push the deadline back.
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(replayed, 300)],
            "replay-newer",
            wall + Duration::from_secs(15),
            monotonic + Duration::from_secs(15),
            replay_expiration + Duration::from_secs(1),
        ),
        FeeAnnouncementAdmission::Pending {
            deadline: monotonic + Duration::from_secs(20),
            revision: None,
        }
    );
    assert_eq!(
        state.promote_due_fee_announcements(
            monotonic + Duration::from_secs(20),
            wall + Duration::from_secs(20),
        ),
        vec![2]
    );
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster, genuine).as_deref(),
        Some("genuine")
    );
}

#[test]
fn cross_topic_replay_keeps_genuine_rows_of_other_tokens() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster_a: Arc<str> = Arc::from("0zk-a");
    let broadcaster_b: Arc<str> = Arc::from("0zk-b");
    let token_a = address!("0000000000000000000000000000000000000001");
    let token_b = address!("0000000000000000000000000000000000000002");

    for (chain, broadcaster, token) in
        [(137, &broadcaster_a, token_a), (1, &broadcaster_b, token_b)]
    {
        admit_verified(
            &mut state,
            chain,
            broadcaster,
            &[(token, 50)],
            "isolated",
            wall,
            monotonic,
            wall + Duration::from_mins(5),
        );
    }
    // Broadcaster A's chain-137 offer for `token_a`, republished on chain 1's topic.
    let replay_expiration = wall + Duration::from_mins(25);
    assert!(matches!(
        admit_verified(
            &mut state,
            1,
            &broadcaster_a,
            &[(token_a, 100)],
            "replay",
            wall,
            monotonic,
            replay_expiration,
        ),
        FeeAnnouncementAdmission::Applied { .. }
    ));
    // The genuine chain-1 offer for another token expires before the replay.
    let genuine_wall = wall + Duration::from_secs(10);
    assert!(matches!(
        admit_verified(
            &mut state,
            1,
            &broadcaster_a,
            &[(token_b, 200)],
            "genuine",
            genuine_wall,
            monotonic + Duration::from_secs(10),
            genuine_wall + Duration::from_mins(5),
        ),
        FeeAnnouncementAdmission::Pending { .. }
    ));
    assert!(matches!(
        admit_verified(
            &mut state,
            1,
            &broadcaster_a,
            &[(token_a, 300)],
            "replay-newer",
            wall + Duration::from_secs(20),
            monotonic + Duration::from_secs(20),
            replay_expiration + Duration::from_secs(1),
        ),
        FeeAnnouncementAdmission::Pending { .. }
    ));
    assert_eq!(
        state.promote_due_fee_announcements(
            monotonic + Duration::from_mins(1),
            wall + Duration::from_mins(1),
        ),
        vec![4]
    );

    assert_eq!(state.fee_rows().len(), 4);
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster_a, token_a).as_deref(),
        Some("replay-newer")
    );
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster_a, token_b).as_deref(),
        Some("genuine")
    );
    assert_eq!(
        visible_fees_id(&state, 137, &broadcaster_a, token_a).as_deref(),
        Some("isolated")
    );
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster_b, token_b).as_deref(),
        Some("isolated")
    );
}

#[test]
fn direct_upsert_never_changes_verified_publisher() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster: Arc<str> = Arc::from("0zk-a");
    let token = address!("0000000000000000000000000000000000000001");
    let expiration = wall + Duration::from_mins(2);
    admit_verified(
        &mut state,
        1,
        &broadcaster,
        &[(token, 100)],
        "verified",
        wall,
        monotonic,
        expiration,
    );
    admit_verified(
        &mut state,
        1,
        &broadcaster,
        &[(token, 200)],
        "pending",
        wall + Duration::from_secs(10),
        monotonic + Duration::from_secs(10),
        expiration + Duration::from_secs(10),
    );
    let deadline = state.next_pending_fee_announcement_deadline();
    let bypass_row = announcement_row(
        1,
        &broadcaster,
        token,
        999,
        "direct-upsert",
        wall + Duration::from_hours(24 * 365),
        wall + Duration::from_hours(24 * 366),
    );
    assert_eq!(state.upsert_fee(bypass_row), 1);
    assert_eq!(state.next_pending_fee_announcement_deadline(), deadline);
    assert_eq!(state.fee_rows()[0].fees_id.as_ref(), "verified");
    assert_eq!(
        state.promote_due_fee_announcements(
            monotonic + Duration::from_secs(40),
            wall + Duration::from_secs(40),
        ),
        vec![2]
    );
    assert_eq!(state.fee_rows()[0].fees_id.as_ref(), "pending");
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(token, 300)],
            "after-upsert",
            wall + Duration::from_secs(41),
            monotonic + Duration::from_secs(41),
            expiration + Duration::from_secs(20),
        ),
        FeeAnnouncementAdmission::Pending {
            deadline: monotonic + Duration::from_secs(70),
            revision: None,
        }
    );
}

#[test]
fn revisions_only_track_visible_fee_map_changes() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster: Arc<str> = Arc::from("0zk-a");
    let token = address!("0000000000000000000000000000000000000001");

    let expiration = wall + Duration::from_mins(2);
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[],
            "empty",
            wall,
            monotonic,
            expiration,
        ),
        FeeAnnouncementAdmission::Rejected { revision: None }
    );
    assert_eq!(state.rev(), 0);
    // The empty announcement created no publisher entry, so a direct upsert still lands.
    let probe = announcement_row(1, &broadcaster, token, 50, "probe", wall, expiration);
    assert_eq!(state.upsert_fee(probe), 1);

    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(token, 100)],
            "visible",
            wall,
            monotonic,
            expiration,
        ),
        FeeAnnouncementAdmission::Applied {
            revision: Some(2),
            visible_rows: 1,
        }
    );
    assert!(matches!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(token, 200)],
            "pending",
            wall + Duration::from_secs(10),
            monotonic + Duration::from_secs(10),
            expiration + Duration::from_secs(10),
        ),
        FeeAnnouncementAdmission::Pending { revision: None, .. }
    ));
    // An empty announcement from a tracked publisher withdraws nothing.
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[],
            "withdraw",
            wall + Duration::from_secs(20),
            monotonic + Duration::from_secs(20),
            expiration + Duration::from_secs(20),
        ),
        FeeAnnouncementAdmission::Rejected { revision: None }
    );
    assert_eq!(state.rev(), 2);
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster, token).as_deref(),
        Some("visible")
    );
    assert_eq!(
        state.promote_due_fee_announcements(
            monotonic + Duration::from_secs(40),
            wall + Duration::from_secs(40),
        ),
        vec![3]
    );
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster, token).as_deref(),
        Some("pending")
    );
}

#[test]
fn implausible_ttl_does_not_pin_verified_expiration_ordering() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster: Arc<str> = Arc::from("0zk-a");
    let token = address!("0000000000000000000000000000000000000001");

    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(token, 100)],
            "far-future",
            wall,
            monotonic,
            wall + Duration::from_mins(31),
        ),
        FeeAnnouncementAdmission::Rejected { revision: None }
    );
    assert_eq!(state.rev(), 0);
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(token, 200)],
            "normal",
            wall,
            monotonic,
            wall + Duration::from_mins(5),
        ),
        FeeAnnouncementAdmission::Applied {
            revision: Some(1),
            visible_rows: 1,
        }
    );
}

#[test]
fn expired_active_generation_does_not_block_refresh_after_suspend() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster: Arc<str> = Arc::from("0zk-a");
    let token = address!("0000000000000000000000000000000000000001");
    admit_verified(
        &mut state,
        1,
        &broadcaster,
        &[(token, 100)],
        "before-suspend",
        wall,
        monotonic,
        wall + Duration::from_mins(5),
    );

    let resumed_wall = wall + Duration::from_mins(6);
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster,
            &[(token, 200)],
            "after-suspend",
            resumed_wall,
            monotonic + Duration::from_secs(10),
            resumed_wall + Duration::from_mins(5),
        ),
        FeeAnnouncementAdmission::Applied {
            revision: Some(2),
            visible_rows: 1,
        }
    );
    assert_eq!(state.fee_rows()[0].fees_id.as_ref(), "after-suspend");
}

#[test]
fn repeated_clear_does_not_advance_revision() {
    let mut state = MonitorState::new();
    assert_eq!(state.clear(), None);
    let token = address!("0000000000000000000000000000000000000001");
    assert_eq!(state.upsert_fee(sample_row(1, token, 100, "fees")), 1);
    assert_eq!(state.clear(), Some(2));
    assert_eq!(state.clear(), None);
    assert_eq!(state.rev(), 2);
}

#[test]
fn expired_rows_are_evicted_only_after_grace() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster_a: Arc<str> = Arc::from("0zk-a");
    let broadcaster_b: Arc<str> = Arc::from("0zk-b");
    let token = address!("0000000000000000000000000000000000000001");
    let other_token = address!("0000000000000000000000000000000000000002");
    let monotonic_at = |at: SystemTime| monotonic + at.duration_since(wall).expect("after start");
    let a_expiration = wall + Duration::from_mins(2);
    admit_verified(
        &mut state,
        1,
        &broadcaster_a,
        &[(token, 100)],
        "a",
        wall,
        monotonic,
        a_expiration,
    );
    // A later offer for another token outlives the first one.
    let later_wall = wall + Duration::from_secs(90);
    admit_verified(
        &mut state,
        1,
        &broadcaster_a,
        &[(other_token, 150)],
        "a-later",
        later_wall,
        monotonic + Duration::from_secs(90),
        later_wall + Duration::from_mins(25),
    );

    // The last eviction scan before A's first row passes its grace.
    let within_grace = a_expiration + Duration::from_mins(10) - Duration::from_secs(10);
    let b_expiration = within_grace + Duration::from_mins(5);
    admit_verified(
        &mut state,
        1,
        &broadcaster_b,
        &[(token, 200)],
        "b",
        within_grace,
        monotonic_at(within_grace),
        b_expiration,
    );
    assert_eq!(state.fee_rows().len(), 3);

    // The row past its grace stays until the next scan is due.
    let past_grace = a_expiration + Duration::from_mins(10) + Duration::from_secs(1);
    let next_scan = within_grace + FEE_EVICTION_INTERVAL;
    for (received_at, revision, rows) in [(past_grace, None, 3), (next_scan, Some(4), 2)] {
        assert_eq!(
            admit_verified(
                &mut state,
                1,
                &broadcaster_b,
                &[(token, 200)],
                "b",
                received_at,
                monotonic_at(received_at),
                b_expiration,
            ),
            FeeAnnouncementAdmission::Rejected { revision }
        );
        assert_eq!(state.fee_rows().len(), rows);
    }
    assert_eq!(visible_fees_id(&state, 1, &broadcaster_a, token), None);
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster_a, other_token).as_deref(),
        Some("a-later")
    );

    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster_a,
            &[(token, 100)],
            "a",
            past_grace,
            monotonic,
            a_expiration,
        ),
        FeeAnnouncementAdmission::Rejected { revision: None }
    );
    assert_eq!(state.rev(), 4);
    assert_eq!(state.fee_rows().len(), 2);
    // A publisher with a visible row keeps its entry, so direct upserts stay refused.
    let probe = announcement_row(
        1,
        &broadcaster_a,
        token,
        300,
        "probe",
        past_grace,
        past_grace,
    );
    assert_eq!(state.upsert_fee(probe), 4);
}

#[test]
fn pending_rows_survive_eviction_of_older_visible_rows() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster_a: Arc<str> = Arc::from("0zk-a");
    let broadcaster_b: Arc<str> = Arc::from("0zk-b");
    let token = address!("0000000000000000000000000000000000000001");
    let active_expiration = wall + Duration::from_mins(2);
    admit_verified(
        &mut state,
        1,
        &broadcaster_a,
        &[(token, 100)],
        "active",
        wall,
        monotonic,
        active_expiration,
    );
    let pending_wall = wall + Duration::from_secs(10);
    assert!(matches!(
        admit_verified(
            &mut state,
            1,
            &broadcaster_a,
            &[(token, 200)],
            "pending",
            pending_wall,
            monotonic + Duration::from_secs(10),
            pending_wall + Duration::from_mins(25),
        ),
        FeeAnnouncementAdmission::Pending { .. }
    ));

    let past_active_grace = active_expiration + Duration::from_mins(10) + Duration::from_secs(1);
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &broadcaster_b,
            &[(token, 300)],
            "b",
            past_active_grace,
            monotonic + FEE_EVICTION_INTERVAL,
            past_active_grace + Duration::from_mins(5),
        ),
        FeeAnnouncementAdmission::Applied {
            revision: Some(3),
            visible_rows: 1,
        }
    );
    assert_eq!(visible_fees_id(&state, 1, &broadcaster_a, token), None);
    assert_eq!(
        state.next_pending_fee_announcement_deadline(),
        Some(monotonic + Duration::from_secs(40))
    );
    assert_eq!(
        state.promote_due_fee_announcements(
            monotonic + Duration::from_secs(40),
            past_active_grace + Duration::from_secs(1),
        ),
        vec![4]
    );
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster_a, token).as_deref(),
        Some("pending")
    );
}

#[test]
fn full_chain_refuses_only_new_publishers() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let token = address!("0000000000000000000000000000000000000001");
    for i in 0..MAX_FEE_PUBLISHERS_PER_CHAIN {
        admit_verified(
            &mut state,
            1,
            &Arc::from(format!("0zk-{i}")),
            &[(token, 100)],
            "fill",
            wall,
            monotonic,
            wall + Duration::from_mins(5),
        );
    }
    let newcomer: Arc<str> = Arc::from("0zk-new");
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &newcomer,
            &[(token, 100)],
            "new",
            wall,
            monotonic,
            wall + Duration::from_mins(5),
        ),
        FeeAnnouncementAdmission::Rejected { revision: None }
    );
    assert_eq!(state.rev(), 128);
    assert!(
        !state
            .fee_rows()
            .iter()
            .any(|row| row.railgun_address == newcomer)
    );

    let later = wall + Duration::from_mins(2);
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &Arc::from("0zk-0"),
            &[(token, 200)],
            "refresh",
            later,
            monotonic + Duration::from_mins(2),
            later + Duration::from_mins(5),
        ),
        FeeAnnouncementAdmission::Applied {
            revision: Some(129),
            visible_rows: 1,
        }
    );
    assert_eq!(
        admit_verified(
            &mut state,
            137,
            &newcomer,
            &[(token, 100)],
            "other-chain",
            later,
            monotonic + Duration::from_mins(2),
            later + Duration::from_mins(5),
        ),
        FeeAnnouncementAdmission::Applied {
            revision: Some(130),
            visible_rows: 1,
        }
    );
}

#[test]
fn evicted_publisher_frees_chain_slot() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let token = address!("0000000000000000000000000000000000000001");
    let short_expiration = wall + Duration::from_mins(1);
    for i in 0..MAX_FEE_PUBLISHERS_PER_CHAIN {
        let expiration = if i == 0 {
            short_expiration
        } else {
            wall + Duration::from_mins(30)
        };
        admit_verified(
            &mut state,
            1,
            &Arc::from(format!("0zk-{i}")),
            &[(token, 100)],
            "fill",
            wall,
            monotonic,
            expiration,
        );
    }

    let past_grace = short_expiration + Duration::from_mins(10) + Duration::from_secs(1);
    assert_eq!(
        admit_verified(
            &mut state,
            1,
            &Arc::from("0zk-new"),
            &[(token, 100)],
            "new",
            past_grace,
            monotonic + past_grace.duration_since(wall).expect("after start"),
            past_grace + Duration::from_mins(5),
        ),
        FeeAnnouncementAdmission::Applied {
            revision: Some(130),
            visible_rows: 1,
        }
    );
    let rows = state.fee_rows();
    assert_eq!(rows.len(), MAX_FEE_PUBLISHERS_PER_CHAIN);
    assert!(
        !rows
            .iter()
            .any(|row| row.railgun_address.as_ref() == "0zk-0")
    );
}

#[test]
fn full_publisher_refreshes_held_tokens_and_refuses_unseen_ones() {
    let mut state = MonitorState::new();
    let wall = UNIX_EPOCH + Duration::from_secs(1_000);
    let monotonic = Instant::now();
    let broadcaster: Arc<str> = Arc::from("0zk-a");
    let token_at = |i: usize| Address::left_padding_from(&i.to_be_bytes());
    let first: Vec<_> = (0..MAX_FEE_TOKENS_PER_PUBLISHER - 1)
        .map(|i| (token_at(i), 100))
        .collect();
    admit_verified(
        &mut state,
        1,
        &broadcaster,
        &first,
        "first",
        wall,
        monotonic,
        wall + Duration::from_mins(5),
    );
    // A pending row takes the last token slot.
    let last = token_at(MAX_FEE_TOKENS_PER_PUBLISHER - 1);
    let unseen = token_at(MAX_FEE_TOKENS_PER_PUBLISHER);
    for (seconds, token_fees, fees_id) in [
        (10, [(last, 100)].as_slice(), "last"),
        (
            20,
            [(token_at(0), 200), (unseen, 200)].as_slice(),
            "refresh",
        ),
    ] {
        let received_at = wall + Duration::from_secs(seconds);
        assert!(matches!(
            admit_verified(
                &mut state,
                1,
                &broadcaster,
                token_fees,
                fees_id,
                received_at,
                monotonic + Duration::from_secs(seconds),
                received_at + Duration::from_mins(5),
            ),
            FeeAnnouncementAdmission::Pending { .. }
        ));
    }
    assert_eq!(
        state.promote_due_fee_announcements(
            monotonic + Duration::from_mins(1),
            wall + Duration::from_mins(1),
        ),
        vec![2]
    );

    assert_eq!(state.fee_rows().len(), MAX_FEE_TOKENS_PER_PUBLISHER);
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster, token_at(0)).as_deref(),
        Some("refresh")
    );
    assert_eq!(
        visible_fees_id(&state, 1, &broadcaster, last).as_deref(),
        Some("last")
    );
    assert_eq!(visible_fees_id(&state, 1, &broadcaster, unseen), None);
}
