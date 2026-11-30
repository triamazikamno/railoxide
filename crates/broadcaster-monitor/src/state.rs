use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use alloy::primitives::Address;
use parking_lot::RwLock;
use ruint::aliases::U256;
use tokio::sync::watch;

pub const DEFAULT_EVENT_CAPACITY: usize = 1_024;
const MAX_FEE_ANNOUNCEMENT_REFRESH_INTERVAL: Duration = Duration::from_mins(1);
const MAX_FEE_ANNOUNCEMENT_TTL: Duration = Duration::from_mins(30);
const FEE_PUBLISHER_EVICTION_GRACE: Duration = Duration::from_mins(10);
/// Bounds per-message work under stale floods; expired rows already linger for the grace.
const FEE_EVICTION_INTERVAL: Duration = Duration::from_secs(30);
const MAX_FEE_PUBLISHERS_PER_CHAIN: usize = 128;
/// Distinct tokens one publisher may hold on one chain, visible and pending together.
const MAX_FEE_TOKENS_PER_PUBLISHER: usize = 256;

/// Identifier for a single fee row, keyed by chain, broadcaster, and token.
#[derive(Debug, Clone, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub struct FeeRowKey {
    pub chain_id: u64,
    pub railgun_address: Arc<str>,
    pub token_address: Address,
}

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
struct FeePublisherKey {
    chain_id: u64,
    railgun_address: Arc<str>,
}

impl FeePublisherKey {
    const fn new(chain_id: u64, railgun_address: Arc<str>) -> Self {
        Self {
            chain_id,
            railgun_address,
        }
    }
}

#[derive(Debug, Clone)]
struct FeePublisherState {
    refresh_at: Instant,
    /// Signed expiration of the announcement that set `refresh_at`.
    refresh_expiration: SystemTime,
    /// Greatest expiration this publisher has made visible. The row carrying it is evicted last,
    /// so the publisher has visible rows while this is within the eviction grace.
    newest_visible_expiration: SystemTime,
    /// Newest admitted row per token, waiting for the refresh throttle.
    pending: HashMap<Address, FeeRow>,
}

impl FeePublisherState {
    /// The monotonic clock stops while the machine is suspended, so the throttle also ends once
    /// the announcement that set it has expired.
    fn throttle_elapsed(&self, wall_now: SystemTime, monotonic_now: Instant) -> bool {
        monotonic_now >= self.refresh_at || wall_now >= self.refresh_expiration
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum FeeAnnouncementAdmission {
    Rejected {
        revision: Option<u64>,
    },
    Pending {
        deadline: Instant,
        revision: Option<u64>,
    },
    Applied {
        revision: Option<u64>,
        visible_rows: usize,
    },
}

impl FeeAnnouncementAdmission {
    #[must_use]
    pub const fn revision(self) -> Option<u64> {
        match self {
            Self::Rejected { revision }
            | Self::Pending { revision, .. }
            | Self::Applied { revision, .. } => revision,
        }
    }

    #[must_use]
    pub const fn visible_rows(self) -> usize {
        match self {
            Self::Applied { visible_rows, .. } => visible_rows,
            Self::Rejected { .. } | Self::Pending { .. } => 0,
        }
    }
}

/// Snapshot of the latest fee entry for a single `(chain, broadcaster, token)` tuple.
#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub struct FeeRow {
    pub chain_id: u64,
    pub railgun_address: Arc<str>,
    pub token_address: Address,
    pub fee: U256,
    pub fees_id: Arc<str>,
    pub fee_expiration: SystemTime,
    pub available_wallets: u32,
    pub version: Arc<str>,
    pub relay_adapt: Option<Address>,
    pub relay_adapt_7702: Option<Address>,
    pub required_poi_list_keys: Vec<Arc<str>>,
    pub identifier: Option<Arc<str>>,
    pub last_seen: SystemTime,
    pub reliability: f64,
}

/// Aggregate peer statistics mirrored from the Waku node for the UI header.
#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub struct PeerSummary {
    pub connected: usize,
    pub known: usize,
    pub dialing: usize,
    pub lightpush_capable: usize,
    pub peer_exchange_capable: usize,
    pub network_label: Arc<str>,
    pub network_degraded: bool,
}

/// Read-only per-peer row derived from Waku peer state for the peers pane.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct PeerRow {
    pub peer_id: Arc<str>,
    pub addrs: Vec<Arc<str>>,
    pub connected: bool,
    pub dialing: bool,
    pub supports_lightpush_v3: bool,
    pub supports_peer_exchange: bool,
    pub supports_filter: bool,
    pub dial_failures: u32,
}

/// Mutable broadcaster monitor state read by the UI and mutated by background events.
pub struct MonitorState {
    /// Ordered so a publisher's rows on a chain form one range.
    fees: BTreeMap<FeeRowKey, FeeRow>,
    fee_publishers: HashMap<FeePublisherKey, FeePublisherState>,
    peer_summary: PeerSummary,
    peer_rows: Vec<PeerRow>,
    rev: AtomicU64,
    fee_subscription_started: Option<Instant>,
    /// Earliest time the next fee-row eviction scan may run.
    next_fee_eviction: Option<Instant>,
}

impl MonitorState {
    fn fee_refresh_deadline(
        signed_expiration: SystemTime,
        wall_now: SystemTime,
        monotonic_now: Instant,
    ) -> Option<Instant> {
        let ttl = signed_expiration.duration_since(wall_now).ok()?;
        if ttl > MAX_FEE_ANNOUNCEMENT_TTL {
            return None;
        }
        let refresh_interval = (ttl / 3).min(MAX_FEE_ANNOUNCEMENT_REFRESH_INTERVAL);
        Some(monotonic_now + refresh_interval)
    }

    #[must_use]
    pub fn new() -> Self {
        Self {
            fees: BTreeMap::new(),
            fee_publishers: HashMap::new(),
            peer_summary: PeerSummary::default(),
            peer_rows: Vec::new(),
            rev: AtomicU64::new(0),
            fee_subscription_started: None,
            next_fee_eviction: None,
        }
    }

    /// Marks the fee subscription live. Broadcasters' offers arrive over the following
    /// announcements, so an offer missing soon after may still come.
    pub fn start_fee_subscription(&mut self) {
        self.fee_subscription_started = Some(Instant::now());
    }

    /// When the latest fee subscription went live, or `None` before the first one.
    #[must_use]
    pub const fn fee_subscription_started(&self) -> Option<Instant> {
        self.fee_subscription_started
    }

    /// Current user-visible state revision. Increases on changes that should redraw the UI.
    #[must_use]
    pub fn rev(&self) -> u64 {
        self.rev.load(Ordering::Acquire)
    }

    fn bump_rev(&self) -> u64 {
        self.rev.fetch_add(1, Ordering::Release) + 1
    }

    pub fn upsert_fee(&mut self, row: FeeRow) -> u64 {
        // Direct row updates must not bypass verified publisher generation ownership.
        if self.fee_publishers.contains_key(&FeePublisherKey::new(
            row.chain_id,
            row.railgun_address.clone(),
        )) {
            return self.rev();
        }
        let key = FeeRowKey {
            chain_id: row.chain_id,
            railgun_address: row.railgun_address.clone(),
            token_address: row.token_address,
        };
        if self.fees.get(&key) == Some(&row) {
            return self.rev();
        }
        self.fees.insert(key, row);
        self.bump_rev()
    }

    pub fn admit_fee_announcement(
        &mut self,
        chain_id: u64,
        railgun_address: &Arc<str>,
        signed_expiration: SystemTime,
        wall_now: SystemTime,
        monotonic_now: Instant,
        rows: Vec<FeeRow>,
    ) -> FeeAnnouncementAdmission {
        let evicted_revision = self.evict_expired_fee_rows(wall_now, monotonic_now);
        let mut admission = self.admit_unevicted_fee_announcement(
            chain_id,
            railgun_address,
            signed_expiration,
            wall_now,
            monotonic_now,
            rows,
        );
        let (FeeAnnouncementAdmission::Rejected { revision }
        | FeeAnnouncementAdmission::Pending { revision, .. }
        | FeeAnnouncementAdmission::Applied { revision, .. }) = &mut admission;
        *revision = revision.or(evicted_revision);
        admission
    }

    fn evict_expired_fee_rows(
        &mut self,
        wall_now: SystemTime,
        monotonic_now: Instant,
    ) -> Option<u64> {
        if self
            .next_fee_eviction
            .is_some_and(|next_eviction| monotonic_now < next_eviction)
        {
            return None;
        }
        self.next_fee_eviction = Some(monotonic_now + FEE_EVICTION_INTERVAL);
        let past_grace = |expiration: SystemTime| {
            wall_now
                .duration_since(expiration)
                .is_ok_and(|elapsed| elapsed > FEE_PUBLISHER_EVICTION_GRACE)
        };
        let rows_before = self.fees.len();
        self.fees
            .retain(|_key, row| !past_grace(row.fee_expiration));
        self.fee_publishers.retain(|_key, publisher| {
            publisher
                .pending
                .retain(|_token, row| row.fee_expiration > wall_now);
            !publisher.pending.is_empty() || !past_grace(publisher.newest_visible_expiration)
        });
        (self.fees.len() != rows_before).then(|| self.bump_rev())
    }

    fn admit_unevicted_fee_announcement(
        &mut self,
        chain_id: u64,
        railgun_address: &Arc<str>,
        signed_expiration: SystemTime,
        wall_now: SystemTime,
        monotonic_now: Instant,
        mut rows: Vec<FeeRow>,
    ) -> FeeAnnouncementAdmission {
        const REJECTED: FeeAnnouncementAdmission =
            FeeAnnouncementAdmission::Rejected { revision: None };
        if rows.is_empty()
            || !Self::candidate_rows_are_consistent(
                chain_id,
                railgun_address,
                signed_expiration,
                &rows,
            )
        {
            return REJECTED;
        }

        let publisher_key = FeePublisherKey::new(chain_id, railgun_address.clone());
        if signed_expiration <= wall_now {
            return REJECTED;
        }
        let Some(refresh_at) =
            Self::fee_refresh_deadline(signed_expiration, wall_now, monotonic_now)
        else {
            return REJECTED;
        };

        if let Some(publisher) = self.fee_publishers.get_mut(&publisher_key) {
            Self::retain_admissible_fee_rows(
                &self.fees,
                &publisher_key,
                publisher,
                signed_expiration,
                &mut rows,
            );
            if rows.is_empty() {
                return REJECTED;
            }
            if !publisher.throttle_elapsed(wall_now, monotonic_now) {
                // An offer may expire before the current deadline, so it can only move earlier.
                publisher.refresh_at = publisher.refresh_at.min(refresh_at);
                publisher
                    .pending
                    .extend(rows.into_iter().map(|row| (row.token_address, row)));
                return FeeAnnouncementAdmission::Pending {
                    deadline: publisher.refresh_at,
                    revision: None,
                };
            }
        } else if self.insert_fee_publisher(&publisher_key, signed_expiration, refresh_at) {
            rows.truncate(MAX_FEE_TOKENS_PER_PUBLISHER);
        } else {
            return REJECTED;
        }

        let (visible_rows, changed) =
            self.flush_fee_rows(&publisher_key, rows, wall_now, monotonic_now);
        FeeAnnouncementAdmission::Applied {
            revision: changed.then(|| self.bump_rev()),
            visible_rows,
        }
    }

    /// Tracks a new publisher unless its chain is full. The first verified announcement takes the
    /// publisher over from direct upserts.
    fn insert_fee_publisher(
        &mut self,
        publisher_key: &FeePublisherKey,
        signed_expiration: SystemTime,
        refresh_at: Instant,
    ) -> bool {
        let chain_publishers = self
            .fee_publishers
            .keys()
            .filter(|key| key.chain_id == publisher_key.chain_id)
            .count();
        if chain_publishers >= MAX_FEE_PUBLISHERS_PER_CHAIN {
            return false;
        }
        self.fees.retain(|key, _row| {
            key.chain_id != publisher_key.chain_id
                || key.railgun_address != publisher_key.railgun_address
        });
        self.fee_publishers.insert(
            publisher_key.clone(),
            FeePublisherState {
                refresh_at,
                refresh_expiration: signed_expiration,
                newest_visible_expiration: signed_expiration,
                pending: HashMap::new(),
            },
        );
        true
    }

    /// Keeps the rows newer than everything the publisher holds for their token, and rows for
    /// unseen tokens only while the publisher holds fewer than its token limit.
    fn retain_admissible_fee_rows(
        fees: &BTreeMap<FeeRowKey, FeeRow>,
        publisher_key: &FeePublisherKey,
        publisher: &FeePublisherState,
        signed_expiration: SystemTime,
        rows: &mut Vec<FeeRow>,
    ) {
        let row_key = |token_address| FeeRowKey {
            chain_id: publisher_key.chain_id,
            railgun_address: publisher_key.railgun_address.clone(),
            token_address,
        };
        let mut held_tokens = None;
        rows.retain(|row| {
            let visible = fees
                .get(&row_key(row.token_address))
                .map(|visible| visible.fee_expiration);
            let pending = publisher
                .pending
                .get(&row.token_address)
                .map(|pending| pending.fee_expiration);
            if let Some(held_expiration) = visible.max(pending) {
                return signed_expiration > held_expiration;
            }
            let held = held_tokens.get_or_insert_with(|| {
                let visible_tokens = fees
                    .range(row_key(Address::ZERO)..=row_key(Address::repeat_byte(0xff)))
                    .count();
                let pending_only_tokens = publisher
                    .pending
                    .keys()
                    .filter(|token| !fees.contains_key(&row_key(**token)))
                    .count();
                visible_tokens + pending_only_tokens
            });
            if *held >= MAX_FEE_TOKENS_PER_PUBLISHER {
                return false;
            }
            *held += 1;
            true
        });
    }

    /// Makes `incoming` and the publisher's unexpired pending rows visible over older rows for
    /// their tokens, and restarts the refresh throttle. Returns how many `incoming` rows became
    /// visible and whether the visible map changed.
    fn flush_fee_rows(
        &mut self,
        publisher_key: &FeePublisherKey,
        incoming: Vec<FeeRow>,
        wall_now: SystemTime,
        monotonic_now: Instant,
    ) -> (usize, bool) {
        let Some(publisher) = self.fee_publishers.get_mut(publisher_key) else {
            return (0, false);
        };
        let pending: Vec<FeeRow> = publisher
            .pending
            .drain()
            .map(|(_token, row)| row)
            .filter(|row| row.fee_expiration > wall_now)
            .collect();
        let Some(newest_expiration) = incoming
            .iter()
            .chain(&pending)
            .map(|row| row.fee_expiration)
            .max()
        else {
            return (0, false);
        };
        // Past the TTL limit only after a wall clock step back; the interval cap applies.
        publisher.refresh_at =
            Self::fee_refresh_deadline(newest_expiration, wall_now, monotonic_now)
                .unwrap_or(monotonic_now + MAX_FEE_ANNOUNCEMENT_REFRESH_INTERVAL);
        publisher.refresh_expiration = newest_expiration;
        publisher.newest_visible_expiration =
            publisher.newest_visible_expiration.max(newest_expiration);

        let mut visible_rows = 0;
        for row in incoming {
            visible_rows += usize::from(Self::insert_newer_fee_row(&mut self.fees, row));
        }
        let mut changed = visible_rows > 0;
        for row in pending {
            changed |= Self::insert_newer_fee_row(&mut self.fees, row);
        }
        (visible_rows, changed)
    }

    /// Inserts `row` unless the visible row for its token expires no earlier.
    fn insert_newer_fee_row(fees: &mut BTreeMap<FeeRowKey, FeeRow>, row: FeeRow) -> bool {
        let key = FeeRowKey {
            chain_id: row.chain_id,
            railgun_address: row.railgun_address.clone(),
            token_address: row.token_address,
        };
        if fees
            .get(&key)
            .is_some_and(|visible| visible.fee_expiration >= row.fee_expiration)
        {
            return false;
        }
        fees.insert(key, row);
        true
    }

    #[must_use]
    pub fn next_pending_fee_announcement_deadline(&self) -> Option<Instant> {
        self.fee_publishers
            .values()
            .filter(|publisher| !publisher.pending.is_empty())
            .map(|publisher| publisher.refresh_at)
            .min()
    }

    pub fn promote_due_fee_announcements(
        &mut self,
        monotonic_now: Instant,
        wall_now: SystemTime,
    ) -> Vec<u64> {
        let due_publishers: Vec<_> = self
            .fee_publishers
            .iter()
            .filter(|(_key, publisher)| {
                !publisher.pending.is_empty() && publisher.throttle_elapsed(wall_now, monotonic_now)
            })
            .map(|(key, _publisher)| key.clone())
            .collect();
        due_publishers
            .into_iter()
            .filter_map(|publisher_key| {
                let (_visible_rows, changed) =
                    self.flush_fee_rows(&publisher_key, Vec::new(), wall_now, monotonic_now);
                changed.then(|| self.bump_rev())
            })
            .collect()
    }

    fn candidate_rows_are_consistent(
        chain_id: u64,
        railgun_address: &Arc<str>,
        signed_expiration: SystemTime,
        rows: &[FeeRow],
    ) -> bool {
        let mut tokens = HashSet::with_capacity(rows.len());
        rows.iter().all(|row| {
            row.chain_id == chain_id
                && &row.railgun_address == railgun_address
                && row.fee_expiration == signed_expiration
                && tokens.insert(row.token_address)
        })
    }

    pub fn set_peers(&mut self, summary: PeerSummary, rows: Vec<PeerRow>) -> Option<u64> {
        if self.peer_summary == summary && self.peer_rows == rows {
            return None;
        }
        self.peer_summary = summary;
        self.peer_rows = rows;
        Some(self.bump_rev())
    }

    pub fn clear(&mut self) -> Option<u64> {
        let visible_state_changed = !self.fees.is_empty()
            || self.peer_summary != PeerSummary::default()
            || !self.peer_rows.is_empty();
        if !visible_state_changed && self.fee_publishers.is_empty() {
            return None;
        }
        self.fees.clear();
        self.fee_publishers.clear();
        self.peer_summary = PeerSummary::default();
        self.peer_rows.clear();
        visible_state_changed.then(|| self.bump_rev())
    }

    #[must_use]
    pub fn fee_rows(&self) -> Vec<FeeRow> {
        self.fees.values().cloned().collect()
    }

    #[must_use]
    pub fn peer_summary(&self) -> PeerSummary {
        self.peer_summary.clone()
    }

    #[must_use]
    pub fn peer_rows(&self) -> Vec<PeerRow> {
        self.peer_rows.clone()
    }
}

impl Default for MonitorState {
    fn default() -> Self {
        Self::new()
    }
}

/// Shared handle for the broadcaster monitor's mutable state.
pub type Shared = Arc<RwLock<MonitorState>>;

/// Build a fresh shared state container.
#[must_use]
pub fn shared() -> Shared {
    Arc::new(RwLock::new(MonitorState::new()))
}

/// Revision signal used between background tasks and the UI polling path.
pub type EventTx = watch::Sender<u64>;
pub type EventRx = watch::Receiver<u64>;

#[must_use]
pub fn event_channel(_capacity: usize) -> (EventTx, EventRx) {
    watch::channel(0)
}

pub fn publish_revision(events: &EventTx, revision: u64) {
    events.send_if_modified(|current| {
        if revision <= *current {
            return false;
        }
        *current = revision;
        true
    });
}

#[cfg(test)]
mod tests;
