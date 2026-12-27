use crate::{jobs::Job, Failure, Result};
use rattle_core::section::{cut, Axis};
use serde_json::{json, Value};

pub(super) fn inspect(job: &Job, args: &Value) -> Result<Value> {
    let solution = job.solution()?;
    let model = &job.snapshot.model;
    let axis: Axis = serde_json::from_value(args["axis"].clone())?;
    let at = args["at_mm"].as_f64().unwrap();
    let section = cut(&model.mesh, Some(&solution.stress), axis, at, |_| {}).map_err(|error| {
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
    let mut data = json!({
        "axis":axis, "at_mm":at, "normal":axis.normal(),
        "area_mm2":section.area_mm2, "element_count":section.element_count,
        "triangle_count":section.triangle_count,
        "mean_von_mises_mpa":stress.mean_von_mises_mpa,
        "min":stress.min, "max":stress.max, "resultant_n":stress.resultant_n,
    });
    job.identify(&mut data);
    Ok(data)
}
