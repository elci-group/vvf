//! Optional shared compute execution for the encoder and decoder.
#![forbid(unsafe_code)]

/// Local adaptive frame request scheduling; no codec changes.
pub mod afro;

/// Durable asset/result caching for distributed execution; default off.
#[cfg(feature = "distributed")]
pub mod cache;
#[cfg(feature = "distributed")]
pub mod capacity;
/// Durable job checkpoints for coordinator recovery; default off.
#[cfg(feature = "distributed")]
pub mod checkpoint;
mod delegation;
/// Dynamic memory envelope: host observation, leases, pressure (VVF-DME-001).
pub mod dme;
/// Distributed execution primitives; this feature opens no sockets and grants no trust.
#[cfg(feature = "distributed")]
pub mod digest;
/// Distributed execution primitives; this feature opens no sockets and grants no trust.
#[cfg(feature = "distributed")]
pub mod distributed;
mod governor;
/// Bounded append-only durability primitive; default off.
#[cfg(feature = "distributed")]
pub mod journal;
#[cfg(feature = "distributed")]
pub mod leases;
#[cfg(feature = "distributed")]
pub mod playback;
#[cfg(feature = "distributed")]
pub mod protocol;
/// Coordinator recovery from durable checkpoints; default off.
#[cfg(feature = "distributed")]
pub mod recovery;
mod residency;
#[cfg(feature = "distributed")]
pub mod result_store;
/// Retention and purge policy for durable state; default off.
#[cfg(feature = "distributed")]
pub mod retention;
#[cfg(feature = "distributed")]
pub mod thermal;
#[cfg(feature = "distributed")]
pub mod trust;
#[cfg(feature = "distributed")]
pub mod worker;
pub use delegation::{
    evaluate, ideal_speedup_ppm, optimal_delegated_ppm, sweep, IndependentWork, Outcome, Sweep, PPM,
};
pub use governor::{MemoryBudget, Reservation, ResourceEstimate};
pub use residency::{scene_bytes, schedule_bytes};

#[cfg(feature = "mesut")]
mod backend {
    use mesut::prelude::{MesuT, RayonExecutor, Work, WorkKind};
    pub use mesut::{CancellationToken, RuntimeState, TaskTiming};
    use mesut::{Executor, ResourceHint, RuntimeConfig, SchedulingMode, TaskError, TaskScope};
    use mesut_rayon::RayonExecutorConfig;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{mpsc, Arc, Mutex, OnceLock};
    use vvf_core::Error;

    /// One process-wide pool, shared by encoding and decoding. Its coordinator
    /// runs independently of any Tokio runtime owned by the application.
    pub struct ComputePool {
        coordinator: tokio::runtime::Runtime,
        scheduler: MesuT,
        workers: usize,
        memory: crate::MemoryBudget,
        resident_frames: usize,
        timings: Arc<Mutex<Vec<(String, Arc<TaskTiming>)>>>,
        compute: Arc<RayonExecutor>,
        direct_compute: bool,
    }

    impl ComputePool {
        fn new() -> Result<Self, Error> {
            let available = std::thread::available_parallelism().map_or(1, usize::from);
            let workers = match std::env::var("VVF_MESUT_THREADS") {
                Ok(value) => value
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=64).contains(n))
                    .ok_or(Error::Invalid("VVF_MESUT_THREADS must be 1..64"))?,
                Err(std::env::VarError::NotPresent) => available.min(8),
                Err(_) => return Err(Error::Invalid("VVF_MESUT_THREADS must be 1..64")),
            };
            let setting = |name, default| match std::env::var(name) {
                Ok(value) => value
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or(Error::Invalid("invalid Mesut resource setting")),
                Err(std::env::VarError::NotPresent) => Ok(default),
                Err(_) => Err(Error::Invalid("invalid Mesut resource setting")),
            };
            let memory =
                crate::MemoryBudget::new(setting("VVF_MESUT_MEMORY_BYTES", 512 * 1024 * 1024)?);
            let resident_frames = setting("VVF_MESUT_RESIDENT_FRAMES", 2)?.min(workers);
            let executor = RayonExecutor::new(RayonExecutorConfig::new().with_num_threads(workers))
                .map_err(|_| Error::Limit("Mesut compute workers"))?;
            let coordinator = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_time()
                .thread_name("vvf-mesut")
                .build()
                .map_err(|_| Error::Limit("Mesut coordinator"))?;
            let direct_compute =
                std::env::var("VVF_MESUT_SCHEDULING").as_deref() == Ok("direct-rayon");
            let scheduling = match std::env::var("VVF_MESUT_SCHEDULING").as_deref() {
                Ok("fifo") => SchedulingMode::Fifo,
                Ok("direct-rayon") => SchedulingMode::Fifo,
                Ok("load-aware") => SchedulingMode::LoadAware,
                Ok("adaptive") | Err(std::env::VarError::NotPresent) => SchedulingMode::Adaptive,
                _ => return Err(Error::Invalid("invalid Mesut scheduling policy")),
            };
            let executor = Arc::new(executor);
            let scheduler = MesuT::new(
                RuntimeConfig::new()
                    .with_max_in_flight(workers)
                    .with_max_queue_size(workers * 2)
                    .with_backpressure(mesut::BackpressurePolicy::Delay)
                    .with_scheduling(scheduling)
                    .with_animations(false)
                    .with_telemetry(true),
            )
            .with_compute_executor(executor.clone())
            .with_async_executor(Arc::new(mesut::TokioExecutor::new(Default::default())))
            .with_blocking_executor(Arc::new(mesut::BlockingExecutor::new(
                mesut_blocking::BlockingExecutorConfig::new()
                    .with_num_threads(1)
                    .with_max_queue_size(workers),
            )));
            Ok(Self {
                coordinator,
                scheduler,
                workers,
                memory,
                resident_frames,
                timings: Arc::new(Mutex::new(Vec::new())),
                compute: executor,
                direct_compute,
            })
        }

        pub fn workers(&self) -> usize {
            self.workers
        }
        pub fn resident_frames(&self) -> usize {
            self.resident_frames
        }
        pub fn memory(&self) -> &crate::MemoryBudget {
            &self.memory
        }

        /// Bounded source ingestion on Mesut's Tokio lane. Recheck length after
        /// reading so a growing file cannot silently escape its reservation.
        pub fn read_file(
            &self,
            path: &std::path::Path,
            max_bytes: usize,
        ) -> Result<Vec<u8>, Error> {
            use tokio::io::AsyncReadExt;
            let path = path.to_owned();
            let size = std::fs::metadata(&path)
                .map_err(|e| Error::Io(e.to_string()))?
                .len();
            let size = usize::try_from(size).map_err(|_| Error::Limit("input bytes"))?;
            if size > max_bytes {
                return Err(Error::Limit("input bytes"));
            }
            let estimate = crate::ResourceEstimate {
                bytes: size.checked_add(8192).ok_or(Error::Limit("input bytes"))?,
                work: size,
            };
            let reservation = self.memory.reserve(estimate.bytes)?;
            let mut result = self.run_reserved(
                vec![ReadyJob::asynchronous(
                    "vvf.source-read",
                    estimate,
                    async move {
                        let mut file = tokio::fs::File::open(path)
                            .await
                            .map_err(|e| Error::Io(e.to_string()))?;
                        file.set_max_buf_size(8192);
                        let mut bytes = Vec::new();
                        bytes
                            .try_reserve_exact(size)
                            .map_err(|_| Error::Limit("input allocation"))?;
                        bytes.resize(size, 0);
                        file.read_exact(&mut bytes)
                            .await
                            .map_err(|e| Error::Io(e.to_string()))?;
                        let mut extra = [0];
                        if file
                            .read(&mut extra)
                            .await
                            .map_err(|e| Error::Io(e.to_string()))?
                            != 0
                        {
                            return Err(Error::Limit("input changed during read"));
                        }
                        Ok(bytes)
                    },
                )],
                &reservation,
            )?;
            result.pop().ok_or(Error::Invalid("missing input bytes"))
        }

        pub fn runtime_state(&self) -> RuntimeState {
            self.scheduler.runtime_state()
        }

        /// Bounded telemetry history. Callers may drain it between measurements.
        pub fn take_timings(&self) -> Vec<(String, Arc<TaskTiming>)> {
            std::mem::take(&mut *self.timings.lock().unwrap_or_else(|e| e.into_inner()))
        }

        /// Execute a dependency-resolved wave. The caller reserves buffer bytes
        /// before constructing jobs and keeps that reservation through consumption.
        /// Every task is scoped; failures cancel siblings, and all are drained.
        pub fn run<T: Send + 'static>(&self, jobs: Vec<ReadyJob<T>>) -> Result<Vec<T>, Error> {
            let bytes = jobs.iter().try_fold(0usize, |sum, job| {
                sum.checked_add(job.estimate.bytes)
                    .ok_or(Error::Limit("Mesut task memory estimate"))
            })?;
            let reservation = self.memory.reserve(bytes)?;
            self.run_reserved(jobs, &reservation)
        }

        pub fn run_reserved<T: Send + 'static>(
            &self,
            jobs: Vec<ReadyJob<T>>,
            reservation: &crate::Reservation,
        ) -> Result<Vec<T>, Error> {
            if !reservation.belongs_to(&self.memory) {
                return Err(Error::Invalid(
                    "Mesut reservation belongs to another budget",
                ));
            }
            if jobs.len() > self.workers {
                return Err(Error::Invalid("Mesut batch exceeds worker count"));
            }
            let needed = jobs.iter().try_fold(0usize, |sum, job| {
                sum.checked_add(job.estimate.bytes)
                    .ok_or(Error::Limit("Mesut task memory estimate"))
            })?;
            if needed > reservation.bytes() {
                return Err(Error::Limit("Mesut unreserved work"));
            }
            let scope = TaskScope::new(Default::default());
            let mut receivers = Vec::with_capacity(jobs.len());
            for job in jobs {
                let (sender, receiver) = mpsc::channel();
                receivers.push(receiver);
                let result = Arc::new(Mutex::new(None));
                let output = result.clone();
                let timing = TaskTiming::new().shared();
                let hint = ResourceHint {
                    estimated_cpu_cycles: None,
                    estimated_memory_bytes: Some(job.estimate.bytes),
                    estimated_io_operations: Some(usize::from(job.kind != WorkKind::Compute)),
                    parallelism_hint: Some(1),
                };
                let direct = self.direct_compute && job.kind == WorkKind::Compute;
                let direct_timing = timing.clone();
                let mut work = Work::new(job.kind)
                    .with_label(job.label)
                    .with_resource_hint(hint)
                    .with_scope(&scope)
                    .with_timing(timing.clone());
                let token = work.cancellation.clone();
                let store = move |value: Result<T, Error>| {
                    let status = if value.is_err() {
                        Err(TaskError::ExecutionFailed("VVF task failed".into()))
                    } else {
                        Ok(Vec::new())
                    };
                    *output.lock().unwrap_or_else(|e| e.into_inner()) = Some(value);
                    status
                };
                work = match job.body {
                    Body::Sync(body) => work.with_job(move |token| store(body(token))),
                    Body::Async(body) => work.with_future(async move {
                        if token.is_cancelled() {
                            return Err(TaskError::Cancelled);
                        }
                        store(body.await)
                    }),
                };
                let history = self.timings.clone();
                work = work.on_complete(move |status| {
                    if direct {
                        timing.mark_completed();
                    }
                    let value = result.lock().unwrap_or_else(|e| e.into_inner()).take();
                    let value = match value {
                        Some(Err(error)) => Err(error),
                        Some(Ok(value)) if status.is_ok() => Ok(value),
                        _ => Err(Error::Limit("Mesut compute task cancelled or failed")),
                    };
                    let mut history = history.lock().unwrap_or_else(|e| e.into_inner());
                    if history.len() < 4096 {
                        history.push((job.label.to_string(), timing));
                    }
                    drop(history);
                    let _ = sender.send(value);
                });
                let scheduler = self.scheduler.clone();
                let compute = self.compute.clone();
                self.coordinator.spawn(async move {
                    if direct {
                        direct_timing.mark_submitted();
                        direct_timing.mark_dispatched();
                        let _ = compute.submit(work).await;
                    } else {
                        let _ = scheduler.submit(work).await;
                    }
                });
            }
            let results: Vec<_> = receivers
                .into_iter()
                .map(|receiver| {
                    receiver
                        .recv()
                        .unwrap_or(Err(Error::Limit("Mesut completion channel")))
                })
                .collect();
            let (done, joined) = mpsc::channel();
            let scheduler = self.scheduler.clone();
            self.coordinator.spawn(async move {
                let _ = done.send(scheduler.join_scope(&scope).await);
            });
            let _ = joined.recv();
            // Prefer the original typed failure over a sibling's cancellation.
            if let Some(error) = results
                .iter()
                .filter_map(|r| r.as_ref().err())
                .find(|e| **e != Error::Limit("Mesut compute task cancelled or failed"))
            {
                return Err(error.clone());
            }
            results.into_iter().collect()
        }
    }

    enum Body<T> {
        Sync(Box<dyn FnOnce(CancellationToken) -> Result<T, Error> + Send>),
        Async(Pin<Box<dyn Future<Output = Result<T, Error>> + Send>>),
    }

    /// Work whose structural prerequisites have already been resolved by the
    /// codec planner. Labels are static, preventing unbounded profile growth.
    pub struct ReadyJob<T> {
        label: &'static str,
        estimate: crate::ResourceEstimate,
        kind: WorkKind,
        body: Body<T>,
    }

    impl<T: Send + 'static> ReadyJob<T> {
        pub fn inline(self) -> Result<T, Error> {
            match self.body {
                Body::Sync(body) => body(CancellationToken::new()),
                Body::Async(_) => Err(Error::Invalid("async work requires Mesut runtime")),
            }
        }
        pub fn compute(
            label: &'static str,
            estimate: crate::ResourceEstimate,
            body: impl FnOnce(CancellationToken) -> Result<T, Error> + Send + 'static,
        ) -> Self {
            Self {
                label,
                estimate,
                kind: WorkKind::Compute,
                body: Body::Sync(Box::new(body)),
            }
        }
        pub fn blocking(
            label: &'static str,
            estimate: crate::ResourceEstimate,
            body: impl FnOnce(CancellationToken) -> Result<T, Error> + Send + 'static,
        ) -> Self {
            Self {
                label,
                estimate,
                kind: WorkKind::Blocking,
                body: Body::Sync(Box::new(body)),
            }
        }
        pub fn asynchronous(
            label: &'static str,
            estimate: crate::ResourceEstimate,
            body: impl Future<Output = Result<T, Error>> + Send + 'static,
        ) -> Self {
            Self {
                label,
                estimate,
                kind: WorkKind::Io,
                body: Body::Async(Box::pin(body)),
            }
        }
    }

    pub fn pool() -> Result<&'static ComputePool, Error> {
        static POOL: OnceLock<Result<ComputePool, Error>> = OnceLock::new();
        POOL.get_or_init(ComputePool::new)
            .as_ref()
            .map_err(Clone::clone)
    }
}

#[cfg(feature = "mesut")]
pub use backend::{pool, CancellationToken, ComputePool, ReadyJob, RuntimeState, TaskTiming};
