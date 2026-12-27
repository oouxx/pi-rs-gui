//! Backend bridge: owns the tokio runtime + [`Store`] and exposes an async
//! call helper that the GPUI foreground executor can await.
//!
//! GPUI's foreground executor has no Tokio reactor, so every backend call runs
//! on the dedicated runtime; results travel back over a oneshot channel.

use std::future::Future;
use std::sync::Arc;

use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};

use crate::state::events::UiEvent;
use crate::state::Store;

pub struct Backend {
    store: Arc<Store>,
    rt: Handle,
}

impl Backend {
    /// Build the runtime + store. The returned runtime must be kept alive for
    /// the lifetime of the process.
    pub fn start() -> std::io::Result<(
        Arc<Self>,
        tokio::runtime::Runtime,
        mpsc::UnboundedReceiver<UiEvent>,
    )> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("pi-rs")
            .build()?;
        let store = Store::new_with_runtime();
        crate::state::config_watch::spawn(store.clone(), runtime.handle().clone());
        let rx = store
            .take_ui_events()
            .expect("UI event receiver already taken");
        let rt = runtime.handle().clone();
        Ok((Arc::new(Self { store, rt }), runtime, rx))
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    pub fn handle(&self) -> &Handle {
        &self.rt
    }

    /// Run a backend future on the tokio runtime and await its result from the
    /// GPUI executor.
    pub fn run<F, T>(&self, fut: F) -> impl Future<Output = T>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        self.rt.spawn(async move {
            let _ = tx.send(fut.await);
        });
        async move {
            rx.await
                .expect("backend task panicked or was cancelled before replying")
        }
    }
}
