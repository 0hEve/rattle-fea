use crate::*;
pub fn build<'a>(
    _mesh: &'a Mesh,
    _material: &Material,
    _fixed: &'a [[bool; 3]],
    _cancel: &Cancel,
) -> anyhow::Result<Box<dyn System + 'a>> {
    anyhow::bail!("system unavailable")
}
