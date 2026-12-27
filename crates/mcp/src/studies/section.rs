use crate::{jobs::Job, Failure, Result};
use rattle_core::section::{cut_solved, Axis};
use serde_json::{json, Value};

pub(super) fn inspect(job: &Job, args: &Value) -> Result<Value> {
    let solution = job.solution()?;
    let model = &job.snapshot.model;
    let applied = &job
        .snapshot
        .boundary
        .as_ref()
        .expect("a solved job has loads")
        .forces;
    let axis: Axis = serde_json::from_value(args["axis"].clone())?;
    let at = args["at_mm"].as_f64().unwrap();
    let cut = cut_solved(&model.mesh, &solution, applied, axis, at, |_| {});
    let section = cut.map_err(|error| {
        let k = axis.index();
        Failure::new(
            "invalid_section",
            error.to_string(),
            "Choose a plane through solid material within this job's undeformed bounds.",
        )
        .with("axis", args["axis"].clone())
        .with(
            "range_mm",
            json!([model.stats.min_mm[k], model.stats.max_mm[k]]),
        )
    })?;
    let stress = section.stress.expect("a solved section has stress values");
    let free_body = section.free_body.expect("a solved cut has loads");
    let mut data = json!({
        "axis":axis, "at_mm":at, "normal":axis.normal(),
        "area_mm2":section.area_mm2, "element_count":section.element_count,
        "triangle_count":section.triangle_count,
        "mean_von_mises_mpa":stress.mean_von_mises_mpa,
        "min":stress.min, "max":stress.max, "resultant_n":stress.resultant_n,
        "positive_side_nodal_n":free_body.positive_side_nodal_n,
        "resultant_minus_nodal_n":free_body.resultant_minus_nodal_n,
    });
    job.identify(&mut data);
    Ok(data)
}
