//! Fit and paint the actual cut without retaining a mesh-sized triangle list.
use glam::DVec3;
use rattle_core::section::{cut, Axis, Triangle};
use serde_json::{json, Value};

use super::{
    camera, finish, raster::Frame, view_limit, Call, Contour, Failure, Job, Output, Result,
};

pub fn render_section(job: &Job, plane: &Value, call: &Call) -> Result<Output> {
    let solution = job.solution()?;
    let model = &job.snapshot.model;
    let axis: Axis = serde_json::from_value(plane["axis"].clone())?;
    let at = plane["at_mm"].as_f64().unwrap();
    // Match the desktop section inspector's right/up axes (Y/Z, X/Z and X/Y).
    let direction = match axis {
        Axis::X => "x+",
        Axis::Y => "y-",
        Axis::Z => "z+",
    };
    let rotation = camera(direction);
    let project = |p| rotation * DVec3::from_array(p);

    // cut has an infallible callback. Stop doing any rendering work on the
    // first error and discard the partial frame when the traversal returns.
    let visit = |emit: &mut dyn FnMut(Triangle) -> Result<()>| {
        call.check()?;
        let mut status = Ok(());
        let section = cut(&model.mesh, Some(&solution.stress), axis, at, |t| {
            if status.is_ok() {
                status = call.check().and_then(|_| emit(t));
            }
        });
        status?;
        call.check()?;
        section.map_err(|error| {
            let k = axis.index();
            Failure::new(
                "invalid_section",
                error.to_string(),
                "Choose a plane through solid material within this job's undeformed bounds.",
            )
            .with("axis", plane["axis"].clone())
            .with(
                "range_mm",
                json!([model.stats.min_mm[k], model.stats.max_mm[k]]),
            )
        })
    };

    let mut min = DVec3::splat(f64::INFINITY);
    let mut max = -min;
    let section = visit(&mut |triangle| {
        for p in triangle.vertices_mm.map(project) {
            min = min.min(p);
            max = max.max(p);
        }
        Ok(())
    })?;
    if section.triangle_count > 2 * rattle_core::MAX_NODES {
        return Err(view_limit());
    }
    let stress = section.stress.expect("a solved section has stress values");
    let peak = stress.max.von_mises_mpa;
    let contour = Contour {
        solution: &solution,
        displacement: false,
        range: [stress.min.von_mises_mpa, peak],
        legend: [0., peak],
    };
    let mut frame = Frame::from_bounds(min, max)?;
    visit(&mut |triangle| {
        let vm = triangle
            .von_mises_mpa
            .expect("a solved cut has stress values");
        let value = if peak == 0. { 0. } else { vm / peak };
        frame.draw_cut(triangle.vertices_mm.map(project), value)
    })?;
    // The projected bounds can be off-center on the part. Expose a reference
    // pair so clients can locate a measured point even with unequal margins.
    let center = rotation.transpose() * (min + (max - min) * 0.5);
    let mut data = json!({
        "section":plane, "field":"von_mises_mpa", "facets":section.triangle_count,
        "area_mm2":section.area_mm2, "element_count":section.element_count,
        "center_mm":center.to_array(), "center_px":frame.center_px(),
    });
    job.identify(&mut data);
    finish(frame, data, direction, 0., None, Some(&contour), call)
}
