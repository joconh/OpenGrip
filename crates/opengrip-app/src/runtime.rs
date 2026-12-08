use std::future::Future;
use std::sync::OnceLock;
use tokio::runtime::{Builder, Handle, Runtime};
use tokio::sync::oneshot;

static TOKIO_RT: OnceLock<Runtime> = OnceLock::new();

pub fn runtime() -> &'static Runtime {
    TOKIO_RT.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(4)
            .thread_name("opengrip-db")
            .enable_all()
            .build()
            .expect("Failed to create OpenGrip Tokio runtime")
    })
}

pub fn handle() -> Handle {
    runtime().handle().clone()
}

/// Spawn a Tokio future from GPUI and await its result via a runtime-agnostic oneshot channel.
pub fn spawn_db<T, F>(fut: F) -> oneshot::Receiver<T>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let (tx, rx) = oneshot::channel();
    handle().spawn(async move {
        let output = fut.await;
        let _ = tx.send(output);
    });
    rx
}

/// Spawn a cancellable Tokio future from GPUI, returning both the result receiver and an `AbortHandle`.
pub fn spawn_db_abortable<T, F>(fut: F) -> (oneshot::Receiver<T>, tokio::task::AbortHandle)
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let (tx, rx) = oneshot::channel();
    let join = handle().spawn(async move {
        let output = fut.await;
        let _ = tx.send(output);
    });
    (rx, join.abort_handle())
}
