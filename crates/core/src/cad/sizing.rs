//! Optional CAD size fields. No study strings are copied into Gmsh commands.
use crate::{FaceSize, MeshSettings, MAX_FACE_SIZES};
use anyhow::{ensure, Context, Result};
use serde::de::{Deserializer, Error, SeqAccess, Visitor};
use std::fmt;

const MAX_ID_BYTES: usize = "step:2147483647".len();

// Stop reading an oversized array even when the study is streamed from disk.
// Rust callers constructing MeshSettings directly get the same checks below.
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<FaceSize>, D::Error> {
    struct Sizes;
    impl<'de> Visitor<'de> for Sizes {
        type Value = Vec<FaceSize>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            write!(f, "an array of at most {MAX_FACE_SIZES} face_sizes")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut sizes = Vec::new();
            while let Some(local) = seq.next_element::<FaceSize>()? {
                if sizes.len() == MAX_FACE_SIZES {
                    return Err(A::Error::custom(format!(
                        "at most {MAX_FACE_SIZES} face_sizes"
                    )));
                }
                if local.face.len() > MAX_ID_BYTES {
                    return Err(A::Error::custom("face_sizes face ID too long"));
                }
                sizes.push(local);
            }
            Ok(sizes)
        }
    }
    d.deserialize_seq(Sizes)
}

pub(super) fn fields(kind: &str, settings: &MeshSettings) -> Result<String> {
    let sizes = &settings.face_sizes;
    if sizes.is_empty() {
        return Ok(String::new());
    }
    ensure!(
        sizes.len() <= MAX_FACE_SIZES,
        "at most {MAX_FACE_SIZES} face_sizes"
    );
    let mut tags = Vec::new();
    let mut entries = Vec::new();
    for (i, local) in sizes.iter().enumerate() {
        let tag = local
            .face
            .strip_prefix(kind)
            .and_then(|s| s.strip_prefix(':'))
            .filter(|s| s.len() <= 10)
            .and_then(|s| s.parse::<i32>().ok())
            .filter(|&tag| tag > 0 && local.face == format!("{kind}:{tag}"))
            .with_context(|| {
                format!("face_sizes[{i}].face must be a current {kind}:<positive tag> ID")
            })?;
        ensure!(
            !tags.contains(&tag),
            "duplicate face_sizes entry for {kind}:{tag}"
        );
        tags.push(tag);
        let s = local.size_mm;
        let d = local.distance_mm;
        ensure!(
            (1e-9..=1e9).contains(&s) && s < settings.size_mm,
            "face_sizes[{i}].size_mm must be in [1e-9, 1e9] mm and smaller than the global size_mm"
        );
        ensure!(
            s >= settings.min_size_mm.unwrap_or(0.),
            "face_sizes[{i}].size_mm is below min_size_mm"
        );
        ensure!(
            (1e-9..=1e9).contains(&d),
            "face_sizes[{i}].distance_mm must be in [1e-9, 1e9] mm"
        );
        entries.push(format!("{tag}, {s:e}, {d:e}"));
    }

    // Mass is only available for OpenCASCADE. For discrete patches estimate
    // area from the box projections, capped by the entire skin area.
    let patch_area = match kind {
        "step" => "Mass Surface{tag}",
        "stl" => "Min(area, dx*dy + dy*dz + dz*dx)",
        _ => anyhow::bail!("face_sizes requires STEP or STL"),
    };
    // Screen gross excesses before Mesh 2. At depth d*s/h the linearly
    // increasing target is still below 2*s. Estimate this layer, including
    // spreading around edges and corners. Each doubling of the distance
    // beyond a corner adds a similar number of cells as spacing grows too.
    // Cap each estimate and their sum by uniform refinement of the solid.
    // Constant covers the actual face and its boundary even between sparse
    // Distance samples. Threshold controls the transition off the face.
    Ok(format!(
        r#"localData() = {{{entries}}};
localFields() = {{}};
localSurfaces() = Surface{{:}};
localAreaWork = 0;
localVolumeWork = 0;
finest = h;
For j In {{0:#localData()-1:3}}
  tag = localData(j);
  s = localData(j+1);
  d = localData(j+2);
  before = #localSurfaces();
  localSurfaces() -= {{tag}};
  If (#localSurfaces() == before)
    Error("Unknown face {kind}:%.0f in face_sizes. Remove the local size and remesh to inspect current faces.", tag);
  EndIf
  box() = BoundingBox Surface{{tag}};
  dx = box(3)-box(0);
  dy = box(4)-box(1);
  dz = box(5)-box(2);
  length = dx+dy+dz;
  patchArea = {patch_area};
  depth = d*s/h;
  finest = Min(finest, s);
  localAreaWork += patchArea/s^2;
  layer = depth*(patchArea + depth*(length + 4*depth*(1 + Log(h/s))));
  localVolumeWork += Min(volume, layer)/s^3;
  surfaceCost = Min(localAreaWork, area/finest^2);
  volumeCost = Min(localVolumeWork, volume/finest^3);
  If (length > 4*limit*s || surfaceCost > 4*limit || volumeCost > 4*limit)
    Printf("face_sizes") > "node-limit.txt";
    Error("face_sizes too fine for max_nodes=%.0f. Increase the local size_mm or reduce distance_mm.", limit);
  EndIf
  Field[j+1] = Constant;
  Field[j+1].SurfacesList = {{tag}};
  Field[j+1].VIn = s;
  Field[j+1].VOut = h;
  Field[j+2] = Distance;
  Field[j+2].SurfacesList = {{tag}};
  Field[j+2].Sampling = Min(96, Max(20, Ceil(2*length/s)));
  Field[j+3] = Threshold;
  Field[j+3].InField = j+2;
  Field[j+3].SizeMin = s;
  Field[j+3].SizeMax = h;
  Field[j+3].DistMin = 0;
  Field[j+3].DistMax = d;
  localFields() += {{j+1, j+3}};
EndFor
Field[#localData()+1] = Min;
Field[#localData()+1].FieldsList = {{localFields()}};
Background Field = #localData()+1;
Mesh.MeshSizeExtendFromBoundary = 0;
"#,
        entries = entries.join(", "),
    ))
}
