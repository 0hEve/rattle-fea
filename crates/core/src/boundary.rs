use crate::*;
pub fn materials() -> Vec<Material> {
    vec![Material {
        name: "Structural steel".into(),
        young_mpa: 200000.,
        poisson: 0.3,
        density_kg_m3: 7850.,
        yield_mpa: Some(250.),
    }]
}
pub fn prepare(_mesh: &Mesh, _study: &Study) -> anyhow::Result<Boundary> {
    anyhow::bail!("problem preparation unavailable")
}
