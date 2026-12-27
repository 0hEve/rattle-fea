use crate::*;
use std::io::Write;
pub fn write_vtu(_out: impl Write, _mesh: &Mesh, _solution: &Solution) -> anyhow::Result<()> {
    anyhow::bail!("VTU unavailable")
}
pub fn write_nodes_csv(_out: impl Write, _mesh: &Mesh, _solution: &Solution) -> anyhow::Result<()> {
    anyhow::bail!("CSV unavailable")
}
pub fn write_elements_csv(
    _out: impl Write,
    _mesh: &Mesh,
    _solution: &Solution,
) -> anyhow::Result<()> {
    anyhow::bail!("CSV unavailable")
}
