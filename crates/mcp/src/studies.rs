use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use rattle_core::{
    self as core, boundary::PreparedBoundary, Geometry, Load, Mesh, MeshStats, Study, V3,
};
use serde_json::{json, Value};

use crate::{
    faces,
    files::{self, Source, Workspace},
    jobs::Jobs,
    protocol::{Call, Output},
    results, schema, short, view, Failure, Result,
};

#[cfg(test)]
mod retained;
mod section;

const MAX_STUDIES: usize = 16;
const MAX_OPEN_NODES: usize = 2 * core::MAX_NODES;

pub struct Model {
    pub mesh: Arc<Mesh>,
    pub stats: MeshStats,
    pub points: Vec<u32>,
}

impl Model {
    fn build(study: &Study, source: Option<&Source>, call: &Call) -> Result<Self> {
        let geometry = source.map(|s| s.geometry(&study.geometry));
        let geometry = geometry.as_ref().unwrap_or(&study.geometry);
        let mesh = core::build_mesh_cancellable(geometry, &study.mesh, call.cancel_flag());
        call.check()?;
        let mesh = mesh.map_err(|error| {
            if let Some(limit) = error.downcast_ref::<core::mesh::NodeLimit>() {
                return Failure::new("mesh_error", limit.message(), limit.hint())
                    .with("stage", limit.stage)
                    .with("max_nodes", limit.max_nodes)
                    .with("observed_nodes", limit.observed_nodes);
            }
            Failure::new(
                "mesh_error",
                format!("{error:#}"),
                "Check geometry, units, mesh settings and node limit. CAD imports need Gmsh.",
            )
        })?;
        let stats = core::mesh_stats(&mesh).map_err(|error| {
            Failure::new(
                "invalid_mesh",
                format!("{error:#}"),
                "Check element quality and geometry before solving.",
            )
        })?;
        call.check()?;
        let mut points = vec![0; mesh.faces.len()];
        for facet in &mesh.facets {
            points[facet.face as usize] = facet.nodes[0];
        }
        Ok(Self {
            mesh: Arc::new(mesh),
            stats,
            points,
        })
    }
}

/// Jobs retain this exact, immutable revision even after a later edit.
pub struct Snapshot {
    pub id: String,
    pub revision: u64,
    pub study: Arc<Study>,
    pub model: Arc<Model>,
    pub boundary: Option<Arc<PreparedBoundary>>,
    resultant: Option<V3>,
}

impl Snapshot {
    fn prepare(
        id: String,
        revision: u64,
        mut study: Study,
        model: Arc<Model>,
        previous: Option<&PreparedBoundary>,
        args: &Value,
    ) -> Result<Self> {
        faces::check(&model.mesh, args)?;
        // The immutable revision is also what write(study_json) serializes.
        // Validate existing picks before recording new ones, including on open.
        let checked = !study.face_checks.is_empty();
        study.capture_face_checks(&model.mesh).map_err(|error| {
            Failure::new(
                if checked { "reselect_faces" } else { "invalid_setup" },
                format!("{error:#}"),
                "Retry with constraints, loads and mesh.face_sizes set to [] and omit solve, wait_ms and request_key. Inspect faces, then use study_edit to reselect.",
            )
        })?;
        let study = Arc::new(study);
        let boundary = if study.constraints.is_empty() && study.loads.is_empty() {
            None // Geometry discovery before the user has selected any faces.
        } else {
            let prepared = PreparedBoundary::new(model.mesh.clone(), study.clone(), previous)
                .map_err(|error| {
                    Failure::new(
                        "invalid_setup",
                        format!("{error:#}"),
                        "Inspect faces on this revision and supply constraints and loads together.",
                    )
                })?;
            Some(Arc::new(prepared))
        };
        let resultant = boundary.as_ref().map(|b| {
            b.forces
                .iter()
                .fold([0.; 3], |sum, f| std::array::from_fn(|k| sum[k] + f[k]))
        });
        Ok(Self {
            id,
            revision,
            study,
            model,
            boundary,
            resultant,
        })
    }

    pub fn identify(&self, data: &mut Value) {
        data["study_id"] = json!(self.id);
        data["revision"] = json!(self.revision);
    }

    pub fn preview(&self, args: &Value) -> Value {
        let s = &self.study;
        let mut geometry = s.geometry.clone();
        if let Some(path) = files::geometry_path(&mut geometry) {
            *path = PathBuf::from(path.file_name().unwrap());
        }
        let mut mesh = json!(self.model.stats);
        mesh.as_object_mut().unwrap().remove("warnings");
        let mut data = json!({
            "ready":self.boundary.is_some(), "geometry":geometry,"mesh":mesh,"material":s.material,
            "mesh_settings":s.mesh,"solver":s.solver,"face_count":self.model.mesh.faces.len(),
            "constraint_count":s.constraints.len(),"load_count":s.loads.len(),"applied_n":self.resultant,
        });
        let warnings = self
            .model
            .stats
            .warnings
            .iter()
            .chain(self.boundary.iter().flat_map(|b| b.warnings.iter()));
        crate::add_warnings(&mut data, warnings);
        faces::report(s, args, &mut data);
        self.identify(&mut data);
        data
    }

    fn inspect(&self, args: &Value) -> Result<Value> {
        let mut data = self.preview(args);
        let s = &self.study;
        let section = args["section"].as_str();
        let page = match section {
            Some("constraints") => {
                results::page(args, s.constraints.len(), |i| json!(s.constraints[i]))?
            }
            Some("loads") => results::page(args, s.loads.len(), |i| json!(s.loads[i]))?,
            Some(table @ ("nodes" | "elements" | "facets")) => {
                let mesh = &self.model.mesh;
                let count = match table {
                    "nodes" => mesh.nodes.len(),
                    "elements" => mesh.tets.len(),
                    _ => mesh.facets.len(),
                };
                results::page(args, count, |i| results::mesh_row(self, table, i))?
            }
            Some("warnings") => {
                let warnings = &self.model.stats.warnings;
                let other = self
                    .boundary
                    .as_ref()
                    .map_or(&[][..], |b| b.warnings.as_slice());
                results::page(args, warnings.len() + other.len(), |i| {
                    let warning = if i < warnings.len() {
                        &warnings[i]
                    } else {
                        &other[i - warnings.len()]
                    };
                    json!(short(warning, 4096))
                })?
            }
            _ => {
                if args.get("offset").is_some() || args.get("limit").is_some() {
                    return Err(Failure::invalid("Select a section to use offset or limit"));
                }
                data["constraints"] = json!(&s.constraints[..s.constraints.len().min(4)]);
                data["loads"] = json!(&s.loads[..s.loads.len().min(4)]);
                return Ok(data);
            }
        };
        data["section"] = json!(section);
        data.as_object_mut()
            .unwrap()
            .extend(page.as_object().unwrap().clone());
        Ok(data)
    }
}

struct Project {
    current: Arc<Snapshot>,
    source: Option<Source>,
}

pub struct Server {
    workspace: Workspace,
    projects: HashMap<String, Project>,
    jobs: Jobs,
}

pub fn handle(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{:016x}-{seq:x}", RandomState::new().hash_one(seq))
}

impl Server {
    pub fn new(workspace: Workspace) -> Self {
        Self {
            workspace,
            projects: HashMap::new(),
            jobs: Jobs::default(),
        }
    }

    pub fn call(&mut self, name: &str, args: &Value, call: &Call) -> Result<Output> {
        match name {
            "materials" => {
                Ok(json!({"materials":core::materials(),"default":Study::default().material.name}))
            }
            "study_open" => self.open(args, call),
            "study_edit" => self.edit(args, call),
            "study_inspect" => self.project(args)?.current.inspect(args),
            "study_close" => {
                let id = self.project(args)?.current.id.clone();
                self.jobs.close(&id)?;
                self.projects.remove(&id);
                Ok(json!({"study_id":id,"closed":true}))
            }
            "faces" => faces::list(&self.project(args)?.current, args),
            "solve" => {
                if let Some(job) = self.jobs.retry(args)? {
                    return job.status(args, call, true).map(Output::Data);
                }
                let snapshot = self.project(args)?.current.clone();
                self.jobs.start(snapshot, args)?.status(args, call, true)
            }
            "job" => self.jobs.get(args)?.status(args, call, false),
            "results" => results::rows(self.jobs.get(args)?, args, call),
            "probe" => results::probe(self.jobs.get(args)?, args, call),
            "section" => section::inspect(self.jobs.get(args)?, args),
            "view" => return self.view(args, call),
            "write" => self.write(args, call),
            _ => unreachable!("Only declared tools reach the server"),
        }
        .map(Output::Data)
    }

    fn view(&self, args: &Value, call: &Call) -> Result<Output> {
        if let Some(plane) = args.get("section") {
            let supported =
                args.as_object()
                    .unwrap()
                    .iter()
                    .all(|(key, value)| match key.as_str() {
                        "job_id" | "section" => true,
                        "field" => value == "von_mises_mpa",
                        _ => false,
                    });
            if !supported || args.get("job_id").is_none() {
                return Err(Failure::invalid(
                    r#"Use job_id and section for an undeformed cut. Omit field or set it to "von_mises_mpa"."#,
                ));
            }
            return view::render_section(self.jobs.get(args)?, plane, call);
        }
        let source = match (args.get("study_id"), args.get("expected_revision"), args.get("job_id"), args.get("field")) {
            (Some(_), Some(_), None, None) if args.get("deformation_scale").is_none() =>
                view::Source::Study(&self.project(args)?.current),
            (None, None, Some(_), Some(_)) if args.get("face").is_none() =>
                view::Source::Job(self.jobs.get(args)?),
            _ => return Err(Failure::invalid("Use study_id and expected_revision with optional face, or job_id and field with optional deformation_scale")),
        };
        view::render(source, args, call)
    }

    fn project(&self, args: &Value) -> Result<&Project> {
        let id = args["study_id"].as_str().unwrap();
        let project = self.projects.get(id).ok_or_else(|| {
            Failure::new(
                "unknown_study",
                "Unknown or closed study",
                "Use the study_id from study_open in this process, or reopen a saved study.",
            )
        })?;
        let actual = project.current.revision;
        if args["expected_revision"]
            .as_u64()
            .is_some_and(|expected| expected != actual)
        {
            return Err(Failure::new(
                "revision_conflict",
                "The study has changed",
                "Use study_inspect without expected_revision to review the setup before retrying.",
            )
            .with("study_id", id)
            .with("current_revision", actual));
        }
        Ok(project)
    }

    fn capacity(&self, candidate: &Snapshot) -> Result<()> {
        let nodes: usize = self
            .projects
            .values()
            .filter(|p| p.current.id != candidate.id)
            .map(|p| p.current.model.mesh.nodes.len())
            .sum();
        if nodes + candidate.model.mesh.nodes.len() > MAX_OPEN_NODES {
            return Err(full());
        }
        Ok(())
    }

    fn open(&mut self, args: &Value, call: &Call) -> Result<Value> {
        let solve = args["solve"] == true;
        if !solve && (args.get("request_key").is_some() || args.get("wait_ms").is_some()) {
            return Err(Failure::invalid(
                "request_key and wait_ms require solve:true on study_open",
            ));
        }
        if solve {
            if let Some(job) = self.jobs.retry(args)? {
                return job.open_status(args, call);
            }
            self.jobs.require_idle()?;
        }
        if self.projects.len() >= MAX_STUDIES {
            return Err(full());
        }
        if ["geometry", "preset", "study_path"]
            .iter()
            .filter(|key| args.get(**key).is_some())
            .count()
            > 1
        {
            return Err(Failure::invalid(
                "Choose only one of geometry, preset, or study_path",
            ));
        }
        let mut file = None;
        let study = if let Some(path) = args["study_path"].as_str() {
            let path = self
                .workspace
                .resolve(Path::new(path), None)
                .map_err(Failure::file)?;
            let mut study = self.workspace.study(&path).map_err(Failure::file)?;
            study.discard_unused_face_checks();
            file = Some(path);
            study
        } else if let Some(geometry) = args.get("geometry") {
            Study {
                geometry: serde_json::from_value(geometry.clone())?,
                constraints: vec![],
                loads: vec![],
                ..Study::default()
            }
        } else {
            preset(args["preset"].as_str().unwrap_or("cantilever"))
        };
        let (mut study, pending) = patch(study, args)?;
        let source = Source::capture(
            &self.workspace,
            &mut study.geometry,
            file.as_deref().and_then(Path::parent),
        )
        .map_err(Failure::file)?;
        let model = Arc::new(Model::build(&study, source.as_ref(), call)?);
        pending.resolve(&model.mesh, &mut study)?;
        let id = handle("study");
        let current = Arc::new(Snapshot::prepare(id.clone(), 1, study, model, None, args)?);
        self.capacity(&current)?;
        call.check()?;
        let job = if solve {
            Some(self.jobs.start(current.clone(), args)?)
        } else {
            None
        };
        let project = self
            .projects
            .entry(id)
            .or_insert(Project { current, source });
        if let Some(job) = job {
            job.open_status(args, call)
        } else {
            Ok(project.current.preview(args))
        }
    }

    fn edit(&mut self, args: &Value, call: &Call) -> Result<Value> {
        let project = self.project(args)?;
        let old = &project.current;
        let (mut study, pending) = patch((*old.study).clone(), args)?;
        let model = if study.mesh == old.study.mesh {
            old.model.clone()
        } else {
            Arc::new(Model::build(&study, project.source.as_ref(), call)?)
        };
        pending.resolve(&model.mesh, &mut study)?;
        let changed = study != *old.study;
        let dry_run = args["dry_run"] == true;
        if !changed {
            faces::check(&old.model.mesh, args)?;
            let mut data = old.preview(args);
            data["dry_run"] = dry_run.into();
            data["changed"] = false.into();
            return Ok(data);
        }
        let revision = old.revision + u64::from(!dry_run);
        let next = Snapshot::prepare(
            old.id.clone(),
            revision,
            study,
            model,
            old.boundary.as_deref(),
            args,
        )?;
        self.capacity(&next)?;
        let mut result = next.preview(args);
        result["dry_run"] = json!(dry_run);
        result["changed"] = json!(changed);
        call.check()?;
        if !dry_run {
            self.jobs
                .invalidate_operator(&next.id, next.boundary.as_deref());
            let project = self.projects.get_mut(&next.id).unwrap();
            project.current = Arc::new(next);
        }
        Ok(result)
    }

    fn write(&self, args: &Value, call: &Call) -> Result<Value> {
        let format = args["format"].as_str().unwrap();
        let path = self
            .workspace
            .resolve(Path::new(args["path"].as_str().unwrap()), None)
            .map_err(Failure::file)?;
        let overwrite = args["overwrite"] == true;
        let mut output = json!({"format":format,"path":args["path"]});
        let bytes = if format == "study_json" {
            if args.get("job_id").is_some()
                || args.get("study_id").is_none()
                || args.get("expected_revision").is_none()
            {
                return Err(Failure::invalid(
                    "study_json requires study_id and expected_revision only",
                ));
            }
            files::extension(&path, &["json"]).map_err(Failure::file)?;
            let project = self.project(args)?;
            project.current.identify(&mut output);
            let mut study = (*project.current.study).clone();
            if let Some(source) = &project.source {
                source
                    .check_unchanged(&self.workspace)
                    .map_err(Failure::file)?;
                let geometry = files::geometry_path(&mut study.geometry).unwrap();
                if let Ok(rel) = geometry.strip_prefix(path.parent().unwrap()) {
                    *geometry = rel.to_owned();
                }
            }
            self.workspace.write(&path, overwrite, |writer| {
                serde_json::to_writer_pretty(writer, &study)?;
                call.check().map_err(|_| anyhow::anyhow!("Write cancelled"))
            })
        } else {
            if args.get("job_id").is_none()
                || args.get("study_id").is_some()
                || args.get("expected_revision").is_some()
            {
                return Err(Failure::invalid("Result exports require job_id only"));
            }
            let extension = match format {
                "vtu" | "vtu_binary" => "vtu",
                "nodes_csv" | "elements_csv" => "csv",
                _ => return Err(Failure::invalid("Unknown export format")),
            };
            files::extension(&path, &[extension]).map_err(Failure::file)?;
            let job = self.jobs.get(args)?;
            let solution = job.solution()?;
            job.identify(&mut output);
            let mesh = &job.snapshot.model.mesh;
            self.workspace.write(&path, overwrite, |writer| {
                match format {
                    "vtu" => core::write_vtu(writer, mesh, &solution)?,
                    "vtu_binary" => core::write_vtu_binary(writer, mesh, &solution)?,
                    "nodes_csv" => core::write_nodes_csv(writer, mesh, &solution)?,
                    _ => core::write_elements_csv(writer, mesh, &solution)?,
                }
                call.check().map_err(|_| anyhow::anyhow!("Write cancelled"))
            })
        }
        .map_err(Failure::file)?;
        output["bytes"] = json!(bytes);
        Ok(output)
    }
}

fn full() -> Failure {
    Failure::new(
        "study_limit",
        "At most 16 open studies and 2,000,000 open nodes",
        "Save and study_close an unused study, then retry.",
    )
}

fn preset(name: &str) -> Study {
    let mut study = Study::default();
    match name {
        "blank" => {
            study.loads.clear();
            study.constraints.clear();
        }
        "axial_bar" => {
            study.geometry = Geometry::Block {
                size_mm: [100., 10., 10.],
            };
            study.material.name = "Axial verification".into();
            study.material.young_mpa = 200000.;
            study.material.poisson = 0.;
            study.material.yield_mpa = None;
            study.mesh.size_mm = 5.;
            study.loads = vec![Load::Force {
                face: "x+".into(),
                total_n: [1000., 0., 0.],
            }];
        }
        _ => (),
    }
    study
}

fn patch(mut study: Study, args: &Value) -> Result<(Study, faces::Pending)> {
    // Checks come from the core study, never from tool arguments.
    let checks = std::mem::take(&mut study.face_checks);
    let mut data = json!(study);
    for key in ["mesh", "solver"] {
        if let Some(fields) = args[key].as_object() {
            if key == "mesh" && fields.contains_key("size_mm") && !fields.contains_key("divisions")
            {
                data[key]["divisions"] = Value::Null;
            }
            data[key].as_object_mut().unwrap().extend(fields.clone());
        }
    }
    for key in ["material", "constraints", "loads"] {
        if let Some(value) = args.get(key) {
            data[key] = value.clone();
        }
    }
    if let Some(name) = data["material"].as_str() {
        data["material"] = json!(core::materials()
            .into_iter()
            .find(|m| m.name == name)
            .ok_or_else(|| Failure::new(
                "unknown_material",
                "Unknown material name",
                "Use materials to list exact names."
            ))?);
    }
    // Apply the same wire bounds to imported JSON, including discovery-only studies.
    schema::validate_study(&data)?;
    let pending = faces::Pending::take(&mut data)?;
    let mut candidate: Study = serde_json::from_value(data)?;
    // Reclassifying STL patches can reuse an ID for a different surface.
    if matches!(study.geometry, Geometry::Stl { .. })
        && (study.mesh.feature_angle_deg != candidate.mesh.feature_angle_deg
            || study.mesh.split_stl_planes != candidate.mesh.split_stl_planes)
        && args["mesh"].get("face_sizes").is_none()
    {
        candidate.mesh.face_sizes.clear();
    }
    if !matches!(study.geometry, Geometry::Block { .. })
        && study.mesh != candidate.mesh
        && (!study.constraints.is_empty() || !study.loads.is_empty())
        && (args.get("constraints").is_none() || args.get("loads").is_none())
    {
        return Err(Failure::new(
            "reselect_faces",
            "Remeshing imported geometry requires explicit selections",
            "Provide both constraints and loads, or clear both with [] and inspect the new faces.",
        ));
    }
    candidate.face_checks = checks;
    Ok((candidate, pending))
}
