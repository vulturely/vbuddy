//! Cooperative retirement lets an accepted terminal command finish its acknowledgement.
use std::future::Future;
use tokio::{sync::watch, task::JoinHandle};

pub(super) struct Worker {
    stop: watch::Sender<()>,
    _task: JoinHandle<()>,
}
impl Worker {
    pub(super) fn start<F, Fut>(run: F) -> Self
    where
        F: FnOnce(watch::Receiver<()>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (stop, receiver) = watch::channel(());
        Self {
            stop,
            _task: tokio::spawn(run(receiver)),
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        // Do not abort: the worker observes retirement between commands. An
        // in-flight command still checks local authority and has bounded I/O.
        self.stop.send_replace(());
    }
}

#[cfg(test)]
mod tests;
