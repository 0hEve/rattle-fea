//! The dispatcher registers jobs serially. Only the core solve runs in the
//! background. No mesh/solution is cloned to service a query or a retry.
use std::{
    collections::{HashMap, VecDeque},
    sync::{atomic::Ordering, Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use rattle_core::{
    self as core, boundary::PreparedBoundary, solve::PreparedOperator, Cancel, Solution,
};
use serde::Serialize;
use serde_json::{json, Value};

use crate::{
    protocol::Call,
    results,
    studies::{handle, Snapshot},
    Failure, Result,
};

const MAX_JOBS: usize = 16;
const MAX_JOB_NODES: usize = 2 * core::MAX_NODES;
const MAX_KEYS: usize = 256;
// Even full-width numbers fit well inside the 24 KiB row budget.
pub const MAX_TRACE_SAMPLES: usize = 128;

type OperatorSlot = Arc<Mutex<Option<PreparedOperator>>>;

pub struct Jobs {
    records: VecDeque<Arc<Job>>,
    keys: HashMap<String, Binding>,
    operator_cache_bytes: usize,
    // Only the most recently started worker may return its setup here.
    operator: OperatorSlot,
}

struct Binding {
    input: String,
    job_id: String,
    study_id: String,
}

// wait_ms only controls this RPC, not the underlying computation. A new
// study_open has no study_id, so its key cannot collide with a solve retry.
fn input(args: &Value) -> String {
    let mut args = args.clone();
    args.as_object_mut().unwrap().remove("wait_ms");
    args.as_object_mut().unwrap().remove("request_key");
    args.to_string()
}

impl Jobs {
    pub fn new(operator_cache_mib: Option<u16>) -> Self {
        Self {
            records: VecDeque::new(),
            keys: HashMap::new(),
            operator_cache_bytes: usize::from(operator_cache_mib.unwrap_or(96)) * 1024 * 1024,
            operator: OperatorSlot::default(),
        }
    }

    fn lookup(&self, id: &str) -> Result<&Arc<Job>> {
        self.records.iter().find(|job| job.id == id).ok_or_else(|| {
            Failure::new(
                "unknown_job",
                "Unknown, closed or evicted job",
                "Use a recent job_id in this process or solve again with a new key.",
            )
        })
    }

    pub fn retry(&self, args: &Value) -> Result<Option<&Job>> {
        let Some(key) = args["request_key"].as_str() else {
            return Ok(None);
        };
        if let Some(binding) = self.keys.get(key) {
            if binding.input != input(args) {
                return Err(Failure::new(
                    "key_conflict",
                    "request_key already identifies different inputs",
                    "Poll job by request_key or choose a fresh key for changed inputs.",
                )
                .with("job_id", binding.job_id.as_str()));
            }
            return self.lookup(&binding.job_id).map(|job| Some(job.as_ref()));
        }
        if self.keys.len() >= MAX_KEYS {
            return Err(Failure::new(
                "key_limit",
                "Too many retained request keys",
                "Close an unused study or reuse its existing key.",
            ));
        }
        Ok(None)
    }

    pub fn get(&self, args: &Value) -> Result<&Job> {
        let id = match (args["job_id"].as_str(), args["request_key"].as_str()) {
            (Some(id), None) => id,
            (None, Some(key)) => {
                &self
                    .keys
                    .get(key)
                    .ok_or_else(|| {
                        Failure::new(
                            "unknown_key",
                            "No retained job for this request_key",
                            "Check the key or use job_id.",
                        )
                    })?
                    .job_id
            }
            _ => {
                return Err(Failure::invalid(
                    "Provide exactly one of job_id and request_key",
                ))
            }
        };
        Ok(self.lookup(id)?)
    }

    pub fn require_idle(&self) -> Result<()> {
        if let Some(active) = self.records.iter().find(|job| job.active()) {
            return Err(busy(active));
        }
        Ok(())
    }

    pub fn start(&mut self, snapshot: Arc<Snapshot>, args: &Value) -> Result<Arc<Job>> {
        if snapshot.boundary.is_none() {
            return Err(Failure::new(
                "incomplete_study",
                "No supports or loads",
                "Use faces and study_edit to add constraints and loads before solving.",
            ));
        }
        let cached = self
            .records
            .iter()
            .find(|job| Arc::ptr_eq(&snapshot, &job.snapshot) && job.reusable());
        let job = if let Some(job) = cached {
            job.clone()
        } else {
            self.require_idle()?;
            let nodes = snapshot.model.mesh.nodes.len();
            while self.records.len() >= MAX_JOBS
                || self
                    .records
                    .iter()
                    .map(|job| job.snapshot.model.mesh.nodes.len())
                    .sum::<usize>()
                    + nodes
                    > MAX_JOB_NODES
            {
                self.records.pop_front();
            }
            let job = Job::spawn(snapshot, self.operator.clone(), self.operator_cache_bytes)?;
            self.records.push_back(job.clone());
            job
        };
        if let Some(key) = args["request_key"].as_str() {
            self.keys.insert(
                key.to_owned(),
                Binding {
                    input: input(args),
                    job_id: job.id.clone(),
                    study_id: job.snapshot.id.clone(),
                },
            );
        }
        Ok(job)
    }

    #[cfg(test)]
    pub(super) fn operator_slot(&self) -> &OperatorSlot {
        &self.operator
    }

    pub fn invalidate_operator(&mut self, id: &str, next: Option<&PreparedBoundary>) {
        let Some(last) = self.records.back().filter(|job| job.snapshot.id == id) else {
            return;
        };
        let source = last.snapshot.boundary.as_deref();
        if !matches!((source, next), (Some(a), Some(b)) if a.same_operator(b)) {
            // Detach even a still-running worker. A late success can return
            // its old solution, but cannot repopulate the new slot.
            self.operator = OperatorSlot::default();
        }
    }

    pub fn close(&mut self, id: &str) -> Result<()> {
        if let Some(active) = self
            .records
            .iter()
            .find(|job| job.snapshot.id == id && job.active())
        {
            return Err(busy(active));
        }
        self.invalidate_operator(id, None);
        self.records.retain(|job| job.snapshot.id != id);
        self.keys.retain(|_, binding| binding.study_id != id);
        Ok(())
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        for job in &self.records {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

fn busy(job: &Job) -> Failure {
    Failure::new(
        "solver_busy",
        "A solve is already active",
        "Poll this job, or cancel it and wait for cancellation before retrying.",
    )
    .with("job_id", job.id.as_str())
}

pub struct Job {
    id: String,
    pub snapshot: Arc<Snapshot>,
    cancel: Cancel,
    state: Mutex<State>,
    complete: Condvar,
}

struct State {
    phase: Phase,
    trace: Trace,
}

#[derive(Clone)]
enum Phase {
    Running,
    Cancelled,
    Failed(String),
    Succeeded(Arc<Solution>),
}

#[derive(Clone, Copy, Serialize)]
struct Sample {
    iteration: usize,
    elapsed_ms: f64,
    relative_residual: f64,
}

#[derive(Clone, Default)]
struct Trace {
    samples: Vec<Sample>,
    stride: usize,
}

impl Trace {
    fn record(&mut self, iteration: usize, elapsed: Duration, relative_residual: f64) {
        let sample = Sample {
            iteration,
            elapsed_ms: elapsed.as_nanos() as f64 / 1_000_000.0,
            relative_residual,
        };
        let n = self.samples.len();
        if let Some(last) = self.samples.last() {
            if iteration < last.iteration {
                return;
            }
            // Replace the provisional endpoint until it spans a full stride.
            // A final equilibrium check can also correct the same iteration.
            if iteration == last.iteration
                || (n > 1 && last.iteration - self.samples[n - 2].iteration < self.stride)
            {
                self.samples[n - 1] = sample;
                return;
            }
        }
        if n == MAX_TRACE_SAMPLES {
            // Keep every other sample, starting with the first, in place.
            for i in 1..n / 2 {
                self.samples[i] = self.samples[2 * i];
            }
            self.samples.truncate(n / 2);
            self.stride = 2 * self.stride.max(1);
        }
        self.samples.push(sample);
    }

    fn attach(&self, data: &mut Value) {
        data["trace"] = json!(self.samples);
        data["trace_downsampled"] = json!(self.stride > 1);
    }
}

impl Job {
    fn spawn(
        snapshot: Arc<Snapshot>,
        operator: OperatorSlot,
        operator_cache_bytes: usize,
    ) -> Result<Arc<Self>> {
        let job = Arc::new(Self {
            id: handle("job"),
            snapshot,
            cancel: Cancel::new(false),
            state: Mutex::new(State {
                phase: Phase::Running,
                trace: Trace::default(),
            }),
            complete: Condvar::new(),
        });
        let worker = job.clone();
        thread::Builder::new()
            .name("rattle-solve".into())
            .spawn(move || {
                let start = Instant::now();
                let input = &worker.snapshot;
                let progress = |iteration, relative_residual| {
                    let elapsed = start.elapsed();
                    worker.state.lock().unwrap().trace.record(
                        iteration,
                        elapsed,
                        relative_residual,
                    );
                };
                let previous = operator.lock().unwrap().take();
                let outcome = std::panic::catch_unwind(|| {
                    input.boundary.as_ref().unwrap().solve(
                        previous,
                        operator_cache_bytes,
                        &worker.cancel,
                        &progress,
                    )
                });
                let elapsed = start.elapsed();
                let mut state = worker.state.lock().unwrap();
                state.phase = if worker.cancel.load(Ordering::Relaxed) {
                    drop(outcome);
                    Phase::Cancelled
                } else {
                    match outcome {
                        Ok(Ok((solution, prepared))) => {
                            *operator.lock().unwrap() = prepared;
                            let s = &solution.summary;
                            state
                                .trace
                                .record(s.iterations, elapsed, s.relative_residual);
                            Phase::Succeeded(Arc::new(solution))
                        }
                        Ok(Err(error)) => Phase::Failed(format!("{error:#}")),
                        Err(_) => {
                            Phase::Failed("Solver worker panicked. See stderr for details.".into())
                        }
                    }
                };
                drop(operator);
                worker.complete.notify_all();
            })
            .map_err(|error| {
                Failure::new(
                    "worker_error",
                    error.to_string(),
                    "Free resources and retry.",
                )
            })?;
        Ok(job)
    }

    fn active(&self) -> bool {
        matches!(self.state.lock().unwrap().phase, Phase::Running)
    }

    fn reusable(&self) -> bool {
        !self.cancel.load(Ordering::Relaxed)
            && matches!(
                self.state.lock().unwrap().phase,
                Phase::Running | Phase::Succeeded(_)
            )
    }

    pub fn identify(&self, data: &mut Value) {
        self.snapshot.identify(data);
        data["job_id"] = json!(self.id);
    }

    pub fn solution(&self) -> Result<Arc<Solution>> {
        match &self.state.lock().unwrap().phase {
            Phase::Succeeded(solution) => Ok(solution.clone()),
            Phase::Failed(message) => Err(self.failed(message)),
            _ => Err(Failure::new(
                "result_unavailable",
                "Job has no completed solution",
                "Poll job until succeeded. Start a new solve after cancellation.",
            )
            .with("job_id", self.id.as_str())),
        }
    }

    fn failed(&self, message: &str) -> Failure {
        let mut failure = Failure::new(
            "solve_failed",
            message,
            "Check supports, mesh quality and solver settings. Retry with a new request_key.",
        )
        .with("state", "failed");
        self.identify(&mut failure.0);
        failure
    }

    pub fn open_status(&self, args: &Value, call: &Call) -> Result<Value> {
        let mut data = self.snapshot.preview(args);
        let mut status = self.status(args, call, true).map_err(|mut failure| {
            if let Some(resolved) = data.get_mut("resolved_faces") {
                failure.0["resolved_faces"] = resolved.take();
            }
            failure
        })?;
        data.as_object_mut()
            .unwrap()
            .append(status.as_object_mut().unwrap());
        if data.to_string().len() > 4096 {
            fn omit_samples(value: &mut Value) {
                if value["warning_count"].as_u64().unwrap_or(0) > 0 {
                    value["warnings"] = json!([]);
                    value["warnings_truncated"] = true.into();
                }
            }
            omit_samples(&mut data);
            if let Some(summary) = data.get_mut("summary") {
                omit_samples(summary);
            }
        }
        Ok(data)
    }

    pub fn status(&self, args: &Value, call: &Call, starting: bool) -> Result<Value> {
        let wait_ms = args["wait_ms"]
            .as_u64()
            .unwrap_or(if starting { 250 } else { 0 });
        let deadline = Instant::now() + Duration::from_millis(wait_ms);
        let mut last = 0;
        let mut next_progress = Instant::now();
        let mut state = self.state.lock().unwrap();
        if args["cancel"] == true && matches!(state.phase, Phase::Running) {
            self.cancel.store(true, Ordering::Relaxed);
        }
        while matches!(state.phase, Phase::Running) {
            call.check()?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            if let Some(point) = state
                .trace
                .samples
                .last()
                .copied()
                .filter(|p| p.iteration > last && Instant::now() >= next_progress)
            {
                next_progress = Instant::now() + Duration::from_millis(100);
                last = point.iteration;
                drop(state);
                call.progress(last, point.relative_residual);
                state = self.state.lock().unwrap();
                continue;
            }
            state = self
                .complete
                .wait_timeout(state, remaining.min(Duration::from_millis(100)))
                .unwrap()
                .0;
        }
        // Take one consistent snapshot. Never serialize or write stdout under the lock.
        let phase = state.phase.clone();
        let latest = state.trace.samples.last().copied();
        let trace = (args["trace"] == true).then(|| state.trace.clone());
        drop(state);
        let mut data = match phase {
            Phase::Running => json!({
                "state":if self.cancel.load(Ordering::Relaxed) {"cancelling"} else {"running"},
                "iteration":latest.map_or(0, |p| p.iteration),
                "relative_residual":latest.map(|p| p.relative_residual)
            }),
            Phase::Cancelled => json!({"state":"cancelled"}),
            Phase::Failed(message) => {
                let mut failure = self.failed(&message);
                if let Some(trace) = trace {
                    trace.attach(&mut failure.0);
                }
                return Err(failure);
            }
            Phase::Succeeded(solution) => {
                let s = &solution.summary;
                if wait_ms > 0 && s.iterations > last {
                    call.progress(s.iterations, s.relative_residual);
                }
                let mesh = &self.snapshot.model.mesh;
                let mut summary = json!(s);
                crate::add_warnings(&mut summary, s.warnings.iter());
                summary["nodes"] = json!(mesh.nodes.len());
                summary["elements"] = json!(mesh.tets.len());
                summary["relative_tolerance"] =
                    json!(self.snapshot.study.solver.relative_tolerance);
                summary["max_displacement_position_mm"] =
                    json!(mesh.nodes[s.max_displacement_node]);
                summary["max_displacement_vector_mm"] =
                    json!(solution.displacement[s.max_displacement_node]);
                summary["stress_at_max_von_mises_mpa"] =
                    results::tensor(solution.stress[s.max_von_mises_element]);
                summary["max_von_mises_centroid_mm"] =
                    json!(results::centroid(mesh, s.max_von_mises_element));
                summary["stress_location"] = json!("constant per tetrahedron, unaveraged");
                json!({"state":"succeeded","summary":summary})
            }
        };
        if let Some(trace) = trace {
            trace.attach(&mut data);
        }
        self.identify(&mut data);
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operator_cache_counts_binary_megabytes() {
        assert_eq!(Jobs::new(None).operator_cache_bytes, 96 * 1024 * 1024);
        assert_eq!(Jobs::new(Some(0)).operator_cache_bytes, 0);
        assert_eq!(Jobs::new(Some(2048)).operator_cache_bytes, 2_147_483_648);
    }

    #[test]
    fn long_trace_preserves_samples_across_the_whole_run() {
        let mut trace = Trace::default();
        for i in 0..50_000 {
            trace.record(i, Duration::from_micros(i as u64), 1.0 / (i + 1) as f64);
            assert!(trace.samples.len() <= MAX_TRACE_SAMPLES);
            assert_eq!(trace.samples[0].iteration, 0);
            assert_eq!(trace.samples.last().unwrap().iteration, i);
        }
        assert!(trace.samples.len() >= MAX_TRACE_SAMPLES / 2);
        for (index, point) in trace.samples.iter().enumerate() {
            assert_eq!(point.iteration, (index * trace.stride).min(49_999));
            assert_eq!(point.elapsed_ms, point.iteration as f64 / 1000.0);
            assert_eq!(point.relative_residual, 1.0 / (point.iteration + 1) as f64);
        }
        // A corrected final residual replaces the endpoint, even off stride.
        let n = trace.samples.len();
        trace.record(49_999, Duration::from_millis(55), 1e-9);
        trace.record(49_998, Duration::from_millis(56), 0.1);
        assert_eq!(trace.samples.len(), n);
        let mut data = json!({});
        trace.attach(&mut data);
        assert_eq!(data["trace_downsampled"], true);
        assert_eq!(
            data["trace"][n - 1],
            json!({
                "iteration":49_999, "elapsed_ms":55.0, "relative_residual":1e-9
            })
        );
    }

    #[test]
    fn full_trace_leaves_room_for_the_summary_even_with_wide_numbers() {
        let mut trace = Trace::default();
        for i in (0..MAX_TRACE_SAMPLES).rev() {
            trace.record(usize::MAX - i, Duration::MAX, f64::MAX);
        }
        let mut data = json!({});
        trace.attach(&mut data);
        assert_eq!(data["trace_downsampled"], false);
        assert_eq!(data["trace"].as_array().unwrap().len(), MAX_TRACE_SAMPLES);
        assert!(data.to_string().len() < 24 * 1024);
    }
}
