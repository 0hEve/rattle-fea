//! The dispatcher registers jobs serially. Only the core solve runs in the
//! background. No mesh/solution is cloned to service a query or a retry.
use std::{
    collections::{HashMap, VecDeque},
    sync::{atomic::Ordering, Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use rattle_core::{self as core, Cancel, Solution};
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

#[derive(Default)]
pub struct Jobs {
    records: VecDeque<Arc<Job>>,
    keys: HashMap<String, Binding>,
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
            let job = Job::spawn(snapshot)?;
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

    pub fn close(&mut self, id: &str) -> Result<()> {
        if let Some(active) = self
            .records
            .iter()
            .find(|job| job.snapshot.id == id && job.active())
        {
            return Err(busy(active));
        }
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

enum State {
    Running {
        iteration: usize,
        relative_residual: Option<f64>,
    },
    Cancelled,
    Failed(String),
    Succeeded(Arc<Solution>),
}

impl Job {
    fn spawn(snapshot: Arc<Snapshot>) -> Result<Arc<Self>> {
        let job = Arc::new(Self {
            id: handle("job"),
            snapshot,
            cancel: Cancel::new(false),
            state: Mutex::new(State::Running {
                iteration: 0,
                relative_residual: None,
            }),
            complete: Condvar::new(),
        });
        let worker = job.clone();
        thread::Builder::new()
            .name("rattle-solve".into())
            .spawn(move || {
                let input = &worker.snapshot;
                let progress = |iteration, relative_residual| {
                    *worker.state.lock().unwrap() = State::Running {
                        iteration,
                        relative_residual: Some(relative_residual),
                    };
                };
                let outcome = std::panic::catch_unwind(|| {
                    core::solve(&input.model.mesh, &input.study, &worker.cancel, &progress)
                });
                let mut state = worker.state.lock().unwrap();
                *state = if worker.cancel.load(Ordering::Relaxed) {
                    State::Cancelled
                } else {
                    match outcome {
                        Ok(Ok(solution)) => State::Succeeded(Arc::new(solution)),
                        Ok(Err(error)) => State::Failed(format!("{error:#}")),
                        Err(_) => {
                            State::Failed("Solver worker panicked. See stderr for details.".into())
                        }
                    }
                };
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
        matches!(*self.state.lock().unwrap(), State::Running { .. })
    }

    fn reusable(&self) -> bool {
        !self.cancel.load(Ordering::Relaxed)
            && matches!(
                *self.state.lock().unwrap(),
                State::Running { .. } | State::Succeeded(_)
            )
    }

    pub fn identify(&self, data: &mut Value) {
        self.snapshot.identify(data);
        data["job_id"] = json!(self.id);
    }

    pub fn solution(&self) -> Result<Arc<Solution>> {
        match &*self.state.lock().unwrap() {
            State::Succeeded(solution) => Ok(solution.clone()),
            State::Failed(message) => Err(self.failed(message)),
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
        let mut data = self.snapshot.preview();
        let mut status = self.status(args, call, true)?;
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
        if args["cancel"] == true && matches!(*state, State::Running { .. }) {
            self.cancel.store(true, Ordering::Relaxed);
        }
        let mut data = loop {
            match &*state {
                State::Running {
                    iteration,
                    relative_residual,
                } => {
                    call.check()?;
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break json!({"state":if self.cancel.load(Ordering::Relaxed) {"cancelling"} else {"running"},
                            "iteration":iteration,"relative_residual":relative_residual});
                    }
                    if *iteration > last && Instant::now() >= next_progress {
                        next_progress = Instant::now() + Duration::from_millis(100);
                        last = *iteration;
                        let residual = relative_residual.unwrap();
                        drop(state);
                        call.progress(last, residual);
                        state = self.state.lock().unwrap();
                        continue;
                    }
                    state = self
                        .complete
                        .wait_timeout(state, remaining.min(Duration::from_millis(100)))
                        .unwrap()
                        .0;
                }
                State::Cancelled => break json!({"state":"cancelled"}),
                State::Failed(message) => return Err(self.failed(message)),
                State::Succeeded(solution) => {
                    let solution = solution.clone();
                    drop(state);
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
                    break json!({"state":"succeeded","summary":summary});
                }
            }
        };
        self.identify(&mut data);
        Ok(data)
    }
}
