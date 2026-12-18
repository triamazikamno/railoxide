use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use gpui::Context;
use tokio::sync::mpsc::UnboundedSender;
use wallet_ops::{PoiArtifactCacheAttemptId, WalletSession};

use super::super::{ChainUtxoState, WalletRoot};

#[derive(Default)]
pub(in crate::root) struct PoiArtifactCacheRetryAttempts {
    active: BTreeMap<u64, PoiArtifactCacheRetryAttempt>,
    next_request_token: u64,
    // Only the initiating view can show a refusal. Stop watching it on admission,
    // superseding progress or a context change, even if the reply is still pending.
    feedback: Option<(PoiRetryRequest, gpui::Subscription)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) struct PoiRetryRequest {
    chain_id: u64,
    token: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::root) enum PoiArtifactCacheRetryAttempt {
    Pending(PoiRetryRequest),
    Admitted(PoiArtifactCacheAttemptId),
    Refused,
}

enum PoiArtifactCacheRetryTaskEvent {
    AdmissionFailed(String),
    Admitted(PoiArtifactCacheAttemptId),
    Finished {
        attempt_id: PoiArtifactCacheAttemptId,
        result: Result<(), String>,
    },
}

impl PoiArtifactCacheRetryAttempts {
    pub(in crate::root) fn begin(&mut self, chain_id: u64) -> Option<PoiRetryRequest> {
        if self.contains(chain_id) {
            return None;
        }
        let request = PoiRetryRequest {
            chain_id,
            token: self.next_request_token.checked_add(1)?,
        };
        self.next_request_token = request.token;
        self.active
            .insert(chain_id, PoiArtifactCacheRetryAttempt::Pending(request));
        Some(request)
    }

    pub(in crate::root) fn bind(
        &mut self,
        request: PoiRetryRequest,
        attempt_id: PoiArtifactCacheAttemptId,
    ) -> bool {
        if self.attempt(request.chain_id) != Some(PoiArtifactCacheRetryAttempt::Pending(request)) {
            return false;
        }
        self.supersede_feedback(request.chain_id);
        self.active.insert(
            request.chain_id,
            PoiArtifactCacheRetryAttempt::Admitted(attempt_id),
        );
        true
    }

    pub(in crate::root) fn cancel_pending(&mut self, request: PoiRetryRequest) -> bool {
        if self.attempt(request.chain_id) != Some(PoiArtifactCacheRetryAttempt::Pending(request)) {
            return false;
        }
        self.active.remove(&request.chain_id);
        true
    }

    pub(in crate::root) fn finish(
        &mut self,
        chain_id: u64,
        attempt_id: PoiArtifactCacheAttemptId,
    ) -> bool {
        if self.attempt(chain_id) != Some(PoiArtifactCacheRetryAttempt::Admitted(attempt_id)) {
            return false;
        }
        self.active.remove(&chain_id);
        true
    }

    pub(in crate::root) fn supersede_feedback(&mut self, chain_id: u64) {
        self.feedback
            .take_if(|(request, _)| request.chain_id == chain_id);
    }

    pub(in crate::root) fn attempt(&self, chain_id: u64) -> Option<PoiArtifactCacheRetryAttempt> {
        self.active.get(&chain_id).copied().or_else(|| {
            let (request, _) = self.feedback.as_ref()?;
            (request.chain_id == chain_id).then_some(PoiArtifactCacheRetryAttempt::Refused)
        })
    }

    pub(in crate::root) fn contains(&self, chain_id: u64) -> bool {
        self.active.contains_key(&chain_id)
    }

    pub(in crate::root) fn clear(&mut self) {
        self.active.clear();
        self.feedback = None;
    }
}

impl WalletRoot {
    pub(in crate::root) fn retry_selected_poi_artifact_cache_refresh(
        &mut self,
        cx: &mut Context<'_, Self>,
    ) {
        let chain_id = self.last_evm_chain;
        let Some(request) = self.poi_artifact_cache_retry_attempts.begin(chain_id) else {
            return;
        };
        let context = self.poi_retry_scope();
        let watch = cx.observe_self(move |root, _| {
            if context != root.poi_retry_scope() {
                root.poi_artifact_cache_retry_attempts
                    .supersede_feedback(chain_id);
            }
        });
        self.poi_artifact_cache_retry_attempts.feedback = Some((request, watch));
        cx.notify();

        let Some(session) = self
            .chain_states
            .get(&chain_id)
            .and_then(ChainUtxoState::poi_refresh_session)
        else {
            self.poi_artifact_cache_retry_attempts
                .cancel_pending(request);
            return;
        };
        let scope = PoiRetryScope {
            request,
            wallet_generation: self.active_wallet_generation,
            session: Arc::downgrade(&session),
        };
        let (event_tx, mut event_rx) = tokio::sync::mpsc::unbounded_channel();
        let task = self
            .runtime
            .spawn(run_poi_artifact_cache_retry(session, event_tx));
        self.wallet_sync_lifecycle.track_wallet_task(task);
        cx.spawn(async move |root, cx| {
            while let Some(event) = event_rx.recv().await {
                let _ = root.update(cx, |root, cx| root.apply_poi_retry_event(&scope, event, cx));
            }
        })
        .detach();
    }

    fn poi_retry_is_current(&self, scope: &PoiRetryScope) -> bool {
        let session_is_current = self
            .chain_states
            .get(&scope.request.chain_id)
            .and_then(ChainUtxoState::poi_refresh_session)
            .is_some_and(|current| Weak::ptr_eq(&Arc::downgrade(&current), &scope.session));
        ppoi_retry_completion_is_current(
            self.active_wallet_generation,
            scope.wallet_generation,
            session_is_current,
        )
    }

    fn apply_poi_retry_event(
        &mut self,
        scope: &PoiRetryScope,
        event: PoiArtifactCacheRetryTaskEvent,
        cx: &mut Context<'_, Self>,
    ) {
        let chain_id = scope.request.chain_id;
        match event {
            PoiArtifactCacheRetryTaskEvent::AdmissionFailed(error) => {
                if !self
                    .poi_artifact_cache_retry_attempts
                    .cancel_pending(scope.request)
                {
                    return;
                }
                cx.notify();
                if self.poi_retry_is_current(scope) {
                    tracing::warn!(
                        chain_id,
                        %error,
                        "failed to admit PPOI corpus refresh retry"
                    );
                } else {
                    self.poi_artifact_cache_retry_attempts
                        .supersede_feedback(chain_id);
                }
            }
            PoiArtifactCacheRetryTaskEvent::Admitted(attempt_id) => {
                if self
                    .poi_artifact_cache_retry_attempts
                    .bind(scope.request, attempt_id)
                {
                    cx.notify();
                }
            }
            PoiArtifactCacheRetryTaskEvent::Finished { attempt_id, result } => {
                let attempt_released = self
                    .poi_artifact_cache_retry_attempts
                    .finish(chain_id, attempt_id);
                if attempt_released {
                    cx.notify();
                }
                if !attempt_released || !self.poi_retry_is_current(scope) {
                    return;
                }
                if let Err(error) = result {
                    tracing::warn!(
                        chain_id,
                        %error,
                        "failed to retry PPOI corpus refresh"
                    );
                }
            }
        }
    }
}

struct PoiRetryScope {
    request: PoiRetryRequest,
    wallet_generation: u64,
    session: Weak<WalletSession>,
}

async fn run_poi_artifact_cache_retry(
    session: Arc<WalletSession>,
    event_tx: UnboundedSender<PoiArtifactCacheRetryTaskEvent>,
) {
    let retry = match session.retry_poi_artifact_cache().await {
        Ok(retry) => retry,
        Err(error) => {
            let _ = event_tx.send(PoiArtifactCacheRetryTaskEvent::AdmissionFailed(format!(
                "{error:#}"
            )));
            return;
        }
    };
    let attempt_id = retry.attempt_id();
    if event_tx
        .send(PoiArtifactCacheRetryTaskEvent::Admitted(attempt_id))
        .is_err()
    {
        return;
    }
    let result = retry
        .wait()
        .await
        .map(|_| ())
        .map_err(|error| format!("{error:#}"));
    let _ = event_tx.send(PoiArtifactCacheRetryTaskEvent::Finished { attempt_id, result });
}

pub(in crate::root) const fn ppoi_retry_completion_is_current(
    current_wallet_generation: u64,
    retry_wallet_generation: u64,
    session_is_current: bool,
) -> bool {
    current_wallet_generation == retry_wallet_generation && session_is_current
}
