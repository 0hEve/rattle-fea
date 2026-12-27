use crate::*;
pub fn build_mesh(_geometry: &Geometry, _settings: &MeshSettings) -> anyhow::Result<Mesh> {
    anyhow::bail!("meshing unavailable")
}
pub fn mesh_stats(_mesh: &Mesh) -> anyhow::Result<MeshStats> {
    anyhow::bail!("mesh stats unavailable")
}
/// Complete descriptors for pre-grouped facets using corresponding face identifiers.
pub fn describe_faces(_mesh: &mut Mesh, _ids: &[String]) -> anyhow::Result<()> {
    anyhow::bail!("face metadata unavailable")
}
