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

#[cfg(test)]
mod tests {
    use super::{handle, runtime, spawn_db, spawn_db_abortable};

    #[test]
    fn runtime_singleton_and_handle_execute_tasks() {
        let rt_a = runtime() as *const _;
        let rt_b = runtime() as *const _;
        assert_eq!(rt_a, rt_b);

        let val = handle().block_on(async { 40 + 2 });
        assert_eq!(val, 42);
    }

    #[test]
    fn spawn_db_resolves_future_value() {
        let rx = spawn_db(async { "hello-opengrip".to_string() });
        let out = runtime().block_on(rx).expect("oneshot result");
        assert_eq!(out, "hello-opengrip");
    }

    #[test]
    fn spawn_db_abortable_completes_and_cancels() {
        let (rx_ok, _abort_ok) = spawn_db_abortable(async { 99usize });
        assert_eq!(runtime().block_on(rx_ok).expect("completed value"), 99);

        let (rx_cancel, abort_handle) =
            spawn_db_abortable(async { std::future::pending::<usize>().await });
        abort_handle.abort();
        let err = runtime().block_on(rx_cancel);
        assert!(err.is_err(), "aborted task should drop oneshot sender");
    }
}
