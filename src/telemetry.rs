use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    future::Future,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const SAMPLE_LIMIT: usize = 256;
const BUCKETS_MS: [f64; 12] = [
    1., 2., 5., 10., 25., 50., 100., 250., 500., 1000., 5000., 60000.,
];

#[derive(Default)]
struct Stats {
    in_flight: u64,
    completed: u64,
    errors: u64,
    cancelled: u64,
    total_ms: f64,
    queue_ms: f64,
    max_ms: f64,
    result_bytes: u64,
    samples: VecDeque<f64>,
    histogram: [u64; 13],
}

pub struct Metrics {
    started: Instant,
    next_id: AtomicU64,
    tools: Mutex<BTreeMap<String, Stats>>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            next_id: AtomicU64::new(1),
            tools: Mutex::new(BTreeMap::new()),
        }
    }
}

#[derive(Default)]
pub struct Timing {
    queue_ns: AtomicU64,
}

impl Timing {
    pub fn add_queue(&self, elapsed: Duration) {
        self.queue_ns.fetch_add(
            elapsed.as_nanos().min(u64::MAX as u128) as u64,
            Ordering::Relaxed,
        );
    }
}

tokio::task_local! { static TIMING: Arc<Timing>; }

pub fn current() -> Option<Arc<Timing>> {
    TIMING.try_with(Arc::clone).ok()
}

pub struct QueueTimer {
    timing: Option<Arc<Timing>>,
    started: Instant,
}

impl QueueTimer {
    pub fn new() -> Self {
        Self {
            timing: current(),
            started: Instant::now(),
        }
    }
}

impl Drop for QueueTimer {
    fn drop(&mut self) {
        if let Some(timing) = &self.timing {
            timing.add_queue(self.started.elapsed());
        }
    }
}

pub async fn scope<F: Future>(timing: Arc<Timing>, future: F) -> F::Output {
    TIMING.scope(timing, future).await
}

impl Metrics {
    pub fn begin(self: &Arc<Self>, tool: String, request_id: String) -> Call {
        self.tools
            .lock()
            .unwrap()
            .entry(tool.clone())
            .or_default()
            .in_flight += 1;
        Call {
            metrics: self.clone(),
            tool,
            request_id,
            call_id: self.next_id.fetch_add(1, Ordering::Relaxed),
            timing: Arc::new(Timing::default()),
            started: Instant::now(),
            finished: false,
        }
    }

    pub fn snapshot(&self) -> Value {
        let tools = self.tools.lock().unwrap();
        let mut rows = BTreeMap::new();
        for (name, stats) in tools.iter() {
            let mut samples: Vec<_> = stats.samples.iter().copied().collect();
            samples.sort_by(f64::total_cmp);
            let percentile = |q: f64| {
                samples
                    .get(((samples.len().saturating_sub(1)) as f64 * q) as usize)
                    .copied()
            };
            rows.insert(name, json!({
                "in_flight":stats.in_flight,"completed":stats.completed,"errors":stats.errors,"cancelled":stats.cancelled,
                "mean_ms":if stats.completed == 0 {0.} else {stats.total_ms / stats.completed as f64},
                "max_ms":stats.max_ms,"queue_ms_total":stats.queue_ms,"result_json_bytes_total":stats.result_bytes,
                "recent_samples":samples.len(),"p50_ms":percentile(0.50),"p95_ms":percentile(0.95),"p99_ms":percentile(0.99),
                "latency_bucket_counts":stats.histogram,
            }));
        }
        json!({"uptime_seconds":self.started.elapsed().as_secs_f64(),"recent_sample_limit":SAMPLE_LIMIT,
            "latency_bucket_upper_ms":BUCKETS_MS,"histogram_overflow_last":true,
            "timing_scope":"local tool dispatch and result conversion; excludes transport serialization and tunnel",
            "tools":rows})
    }
}

pub struct Call {
    metrics: Arc<Metrics>,
    tool: String,
    request_id: String,
    call_id: u64,
    pub timing: Arc<Timing>,
    started: Instant,
    finished: bool,
}

impl Call {
    pub fn finish(&mut self, outcome: &'static str, result_bytes: usize) {
        let duration_ms = self.started.elapsed().as_secs_f64() * 1000.;
        let queue_ms =
            (self.timing.queue_ns.load(Ordering::Relaxed) as f64 / 1_000_000.).min(duration_ms);
        {
            let mut rows = self.metrics.tools.lock().unwrap();
            let stats = rows.get_mut(&self.tool).unwrap();
            stats.in_flight -= 1;
            stats.completed += 1;
            stats.errors += u64::from(outcome == "error");
            stats.cancelled += u64::from(outcome == "cancelled");
            stats.total_ms += duration_ms;
            stats.queue_ms += queue_ms;
            stats.max_ms = stats.max_ms.max(duration_ms);
            stats.result_bytes += result_bytes as u64;
            if stats.samples.len() == SAMPLE_LIMIT {
                stats.samples.pop_front();
            }
            stats.samples.push_back(duration_ms);
            let bucket = BUCKETS_MS
                .iter()
                .position(|upper| duration_ms <= *upper)
                .unwrap_or(BUCKETS_MS.len());
            stats.histogram[bucket] += 1;
        }
        self.finished = true;
        tracing::info!(target: "chat_devkit::performance", tool = %self.tool, request_id = %self.request_id,
            call_id = self.call_id, outcome, duration_ms, queue_ms,
            execution_ms = duration_ms - queue_ms, result_json_bytes = result_bytes, "tool_call");
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        if !self.finished {
            self.finish("cancelled", 0);
        }
    }
}

pub fn json_bytes(value: &impl Serialize) -> usize {
    struct Counter(usize);
    impl io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    let _ = serde_json::to_writer(&mut counter, value);
    counter.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_outcomes_and_bounds_latency_samples() {
        let metrics = Arc::new(Metrics::default());
        for _ in 0..300 {
            metrics
                .begin("read_file".into(), "1".into())
                .finish("ok", 10);
        }
        metrics
            .begin("read_file".into(), "2".into())
            .finish("error", 0);
        drop(metrics.begin("read_file".into(), "3".into()));
        let snapshot = metrics.snapshot();
        let row = &snapshot["tools"]["read_file"];
        assert_eq!(row["completed"], 302);
        assert_eq!(row["in_flight"], 0);
        assert_eq!(row["errors"], 1);
        assert_eq!(row["cancelled"], 1);
        assert_eq!(row["recent_samples"], SAMPLE_LIMIT);
        assert_eq!(row["result_json_bytes_total"], 3000);
        assert_eq!(
            json_bytes(&json!({"a":"\n\u{1f680}"})),
            serde_json::to_vec(&json!({"a":"\n\u{1f680}"}))
                .unwrap()
                .len()
        );
    }
}
