use crate::*;
/// Build an unstructured mesh for a STEP or STL. Must fill face descriptors.
pub fn import(_geometry: &Geometry, _settings: &MeshSettings) -> anyhow::Result<Mesh> {
    anyhow::bail!("CAD import unavailable")
}
