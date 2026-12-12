use anyhow::{Context, Result, bail};
use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

pub const ADMISSION_MULTIPLIER: usize = 8;

#[derive(Clone)]
pub struct WorkControl {
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
}

impl WorkControl {
    pub fn new(timeout: Duration) -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            deadline: Instant::now() + timeout,
        }
    }

    pub fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            bail!("operation cancelled");
        }
        if Instant::now() >= self.deadline {
            bail!("operation deadline exceeded");
        }
        Ok(())
    }
}

struct CancelOnDrop(WorkControl);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone)]
pub struct WorkPool {
    slots: Arc<Semaphore>,
    admission: Arc<Semaphore>,
    timeout: Duration,
}

impl WorkPool {
    pub fn new(concurrency: usize, timeout_seconds: u64) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(concurrency)),
            admission: Arc::new(Semaphore::new(concurrency * ADMISSION_MULTIPLIER)),
            timeout: Duration::from_secs(timeout_seconds),
        }
    }

    pub async fn run_async<F, T>(&self, task: F) -> Result<T>
    where
        F: Future<Output = Result<T>> + Send,
    {
        let queued = crate::telemetry::QueueTimer::new();
        let _admitted = self
            .admission
            .clone()
            .try_acquire_owned()
            .context("work queue is full; retry after an active request completes")?;
        let _slot = tokio::time::timeout(self.timeout, self.slots.clone().acquire_owned())
            .await
            .context("timed out waiting for a worker")??;
        drop(queued);
        task.await
    }

    pub async fn run<F, T>(&self, task: F) -> Result<T>
    where
        F: FnOnce(&WorkControl) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let queued = crate::telemetry::QueueTimer::new();
        let admitted = self
            .admission
            .clone()
            .try_acquire_owned()
            .context("work queue is full; retry after an active request completes")?;
        let slot = tokio::time::timeout(self.timeout, self.slots.clone().acquire_owned())
            .await
            .context("timed out waiting for a worker")??;
        let control = WorkControl::new(self.timeout);
        let _cancel = CancelOnDrop(control.clone());
        drop(queued);
        let dispatched = crate::telemetry::QueueTimer::new();
        tokio::task::spawn_blocking(move || {
            // Running blocking tasks keep their permits even if the HTTP future is dropped.
            let (_admitted, _slot) = (admitted, slot);
            drop(dispatched);
            control.check()?;
            task(&control)
        })
        .await
        .context("blocking worker failed")?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_keeps_running_work_accounted_until_it_exits() {
        let pool = WorkPool::new(1, 5);
        let other = pool.clone();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let request = tokio::spawn(async move {
            other
                .run(move |control| {
                    started_tx.send(()).unwrap();
                    finish_rx.recv().unwrap();
                    assert!(control.check().is_err());
                    Ok(())
                })
                .await
        });
        started_rx.await.unwrap();
        request.abort();
        assert!(request.await.unwrap_err().is_cancelled());
        assert_eq!(pool.slots.available_permits(), 0);
        finish_tx.send(()).unwrap();
        assert_eq!(pool.run(|_| Ok(42)).await.unwrap(), 42);
        assert_eq!(pool.slots.available_permits(), 1);
    }
}
