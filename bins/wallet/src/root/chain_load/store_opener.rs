use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::{OnceCell, oneshot};
use wallet_ops::{HttpContext, PoiReadSource, SiteListSource, WalletDbStore, WalletSessionStore};

use super::lifecycle::{WalletSyncLifecycleCleanupTask, wait_for_wallet_sync_cleanups};

/// What opening the session store needs. Every store opens through [`Self::get_or_open`], which
/// starts its site-list refresh.
pub(super) struct WalletSessionStoreOpener {
    pub(super) db_path: PathBuf,
    pub(super) vault_db: Option<Arc<WalletDbStore>>,
    pub(super) poi_read_source: PoiReadSource,
    pub(super) site_list_source: Option<SiteListSource>,
    pub(super) http: HttpContext,
    pub(super) pending_cleanups: Vec<WalletSyncLifecycleCleanupTask>,
    /// Told once the cell holds a store, so the root watches its site lists.
    pub(super) opened: oneshot::Sender<()>,
}

impl WalletSessionStoreOpener {
    /// The cell's store, opened once earlier cleanups release the database.
    pub(super) async fn get_or_open(
        self,
        cell: &OnceCell<Arc<WalletSessionStore>>,
    ) -> eyre::Result<Arc<WalletSessionStore>> {
        let Self {
            db_path,
            vault_db,
            poi_read_source,
            site_list_source,
            http,
            pending_cleanups,
            opened,
        } = self;
        let store = cell
            .get_or_try_init(|| async move {
                // A store from before the last lock may still own the database.
                wait_for_wallet_sync_cleanups(pending_cleanups).await;
                let store = match vault_db {
                    Some(db) => WalletSessionStore::from_db(db, poi_read_source)?,
                    None => WalletSessionStore::open(db_path, poi_read_source)?,
                };
                // Started before the cell holds the store, so the cleanup that shuts the store
                // down also stops its refresh.
                store.start_site_list_refresh(site_list_source, &http);
                Ok::<_, eyre::Report>(Arc::new(store))
            })
            .await?;
        let _ = opened.send(());
        Ok(Arc::clone(store))
    }
}
