//! Normalize either STL encoding to one validated discrete surface. Passing a
//! binary MSH skin preserves ASCII input precision and scales before sizing.
use super::topology::{check_shell, cross, dot, sub};
use crate::V3;
use anyhow::{ensure, Context, Result};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, Write};

mod intersections;
#[cfg(test)]
mod tests;

#[derive(Default)]
struct Skin {
    nodes: Vec<V3>,
    triangles: Vec<[u32; 3]>,
    vertices: HashMap<[u64; 3], u32>,
    volume: f64,
    area: f64,
}

impl Skin {
    fn push(&mut self, triangle: [V3; 3], scale: f64) -> Result<()> {
        let i = self.triangles.len();
        ensure!(
            i < i32::MAX as usize && self.nodes.len() < i32::MAX as usize - 3,
            "STL exceeds Gmsh MSH 2.2 limits"
        );
        // With magnitudes within 2^±250, a coordinate's lowest bit is at
        // least 2^-302. Even cubic orientation terms fit in normal f64s.
        let safe = |x: f64| (1e-75..=1e75).contains(&x.abs());
        ensure!(
            triangle.iter().flatten().all(|&x| x == 0. || (safe(x) && safe(x * scale))),
            "STL triangle {i} has non-finite or out-of-range coordinates. Check the units and origin. Nonzero magnitudes must be within 1e-75 to 1e75 before and after scaling"
        );
        let scaled = |p: V3| p.map(|x| x * scale);
        let [a, b, c] = triangle.map(scaled);
        let normal = cross(sub(b, a), sub(c, a));
        let area = normal[0].hypot(normal[1]).hypot(normal[2]) / 2.;
        ensure!(
            area.is_finite() && area > 0.,
            "STL triangle {i} is degenerate or has non-finite coordinates after scaling"
        );
        self.area += area;
        // Use a nearby origin to avoid large cancellation on translated parts.
        let origin = self.nodes.first().copied().map_or(a, scaled);
        self.volume += dot(sub(a, origin), normal) / 6.;
        // Weld in source units. Multiplication can round distinct vertices
        // to the same point or turn an exact contact into a tiny gap.
        let ids = triangle.map(|p| {
            let key = p.map(|x| if x == 0. { 0 } else { x.to_bits() });
            *self.vertices.entry(key).or_insert_with(|| {
                self.nodes.push(p);
                (self.nodes.len() - 1) as u32
            })
        });
        self.triangles.push(ids);
        Ok(())
    }

    fn write(self, out: File, scale: f64, split_planes: bool) -> Result<(f64, f64)> {
        let Skin {
            mut nodes,
            triangles,
            vertices,
            volume,
            area,
        } = self;
        drop(vertices);
        // Decide coplanarity in source units, before scaling can round a vertex.
        let lines = check_shell(&triangles, split_planes.then_some(&nodes))?;
        ensure!(
            triangles.len() + lines.len() <= i32::MAX as usize,
            "STL exceeds Gmsh MSH 2.2 element limit"
        );
        intersections::check_vertex_rings(&nodes, &triangles)?;
        intersections::check(&nodes, &triangles)?;
        if scale != 1. {
            for p in &mut nodes {
                *p = p.map(|x| x * scale);
            }
            intersections::check(&nodes, &triangles).map_err(|e| {
                anyhow::anyhow!("{e}. Scaling rounded the coordinates. Export the STL in mm")
            })?;
        }
        ensure!(
            volume.is_finite() && volume != 0. && area.is_finite(),
            "STL does not enclose a finite, nonzero volume"
        );
        let mut w = BufWriter::with_capacity(256 * 1024, out);
        writeln!(
            w,
            "$MeshFormat\n2.2 1 8\n\x01\0\0\0\n$EndMeshFormat\n$Nodes\n{}",
            nodes.len()
        )?;
        for (i, p) in nodes.into_iter().enumerate() {
            w.write_all(&(i as u32 + 1).to_le_bytes())?;
            for x in p {
                w.write_all(&x.to_le_bytes())?;
            }
        }
        let count = triangles.len() as u32;
        writeln!(w, "\n$EndNodes\n$Elements\n{}", count + lines.len() as u32)?;
        for n in [2, count, 2] {
            // triangle block with two tags per element
            w.write_all(&n.to_le_bytes())?;
        }
        for (i, [a, mut b, mut c]) in triangles.into_iter().enumerate() {
            if volume < 0. {
                std::mem::swap(&mut b, &mut c);
            }
            for n in [i as u32 + 1, 0, 1, a + 1, b + 1, c + 1] {
                w.write_all(&n.to_le_bytes())?;
            }
        }
        // ClassifySurfaces keeps explicit 1D edges as cuts, but can merge
        // adjacent surface tags. Each line uses two existing skin vertices.
        if !lines.is_empty() {
            for n in [1, lines.len() as u32, 2] {
                w.write_all(&n.to_le_bytes())?;
            }
            for (i, [a, b]) in lines.into_iter().enumerate() {
                for n in [count + i as u32 + 1, 0, 1, a + 1, b + 1] {
                    w.write_all(&n.to_le_bytes())?;
                }
            }
        }
        writeln!(w, "\n$EndElements")?;
        w.flush()?;
        Ok((volume.abs(), area))
    }
}

fn binary(mut input: impl Read, count: u32, scale: f64) -> Result<Skin> {
    let mut skin = Skin::default();
    let mut record = [0; 50];
    for _ in 0..count {
        input
            .read_exact(&mut record)
            .context("Truncated binary STL triangle")?;
        let mut vertices = [[0.; 3]; 3];
        // Ignore the stored normal and attribute. Winding comes from connectivity.
        for (x, bytes) in vertices
            .iter_mut()
            .flatten()
            .zip(record[12..48].as_chunks::<4>().0)
        {
            *x = f32::from_le_bytes(*bytes) as f64;
        }
        skin.push(vertices, scale)?;
    }
    Ok(skin)
}

// Buffer one line at a time even for a large text STL. Facet keywords and
// numbers can be separated by arbitrary whitespace, including line breaks.
struct Text<R> {
    input: R,
    line: String,
    offset: usize,
}

impl<R: BufRead> Text<R> {
    fn next(&mut self) -> Result<Option<&str>> {
        while self.line[self.offset..].trim_ascii_start().is_empty() {
            self.line.clear();
            self.offset = 0;
            let n = self
                .input
                .read_line(&mut self.line)
                .context("Malformed or truncated binary STL, or invalid text STL")?;
            if n == 0 {
                return Ok(None);
            }
        }
        let rest = self.line[self.offset..].trim_ascii_start();
        let token = rest.split_ascii_whitespace().next().unwrap();
        self.offset = self.line.len() - rest.len() + token.len();
        Ok(Some(token))
    }

    fn expect(&mut self, word: &str) -> Result<()> {
        let s = self.next()?.context("Incomplete ASCII STL facet")?;
        ensure!(
            s.eq_ignore_ascii_case(word),
            "Malformed ASCII STL facet. Expected {word}"
        );
        Ok(())
    }

    fn vector(&mut self) -> Result<V3> {
        let mut v = [0.0_f64; 3];
        for x in &mut v {
            *x = self
                .next()?
                .context("Missing ASCII STL coordinate")?
                .parse()
                .context("Invalid ASCII STL coordinate")?;
            ensure!(x.is_finite(), "Non-finite ASCII STL coordinate");
        }
        Ok(v)
    }
}

fn ascii(input: impl BufRead, scale: f64) -> Result<Skin> {
    let mut text = Text {
        input,
        line: String::new(),
        offset: 0,
    };
    let header = text
        .next()?
        .context("Empty STL")?
        .trim_start_matches('\u{feff}');
    ensure!(
        header.eq_ignore_ascii_case("solid"),
        "Expected an ASCII STL solid or complete binary STL"
    );
    text.offset = text.line.len(); // Optional solid name
    let mut skin = Skin::default();
    loop {
        let token = text.next()?.context("Missing ASCII STL endsolid")?;
        if token.eq_ignore_ascii_case("endsolid") {
            text.offset = text.line.len();
            ensure!(
                text.next()?.is_none(),
                "Multiple STL solids or trailing data. Export one closed body"
            );
            return Ok(skin);
        }
        ensure!(
            token.eq_ignore_ascii_case("facet"),
            "Expected ASCII STL facet or endsolid"
        );
        text.expect("normal")?;
        let _normal = text.vector()?;
        text.expect("outer")?;
        text.expect("loop")?;
        let mut triangle = [[0.; 3]; 3];
        for p in &mut triangle {
            text.expect("vertex")?;
            *p = text.vector()?;
        }
        text.expect("endloop")?;
        text.expect("endfacet")?;
        skin.push(triangle, scale)?;
    }
}

pub(super) fn convert(
    file: File,
    scale: f64,
    output: File,
    split_planes: bool,
) -> Result<(f64, f64)> {
    let size = file.metadata()?.len();
    let mut input = BufReader::new(file);
    // A binary STL header can also start with "solid". Trust the record length.
    if size >= 84 {
        let mut header = [0; 84];
        input.read_exact(&mut header)?;
        let count = u32::from_le_bytes(header[80..].try_into().unwrap());
        if size == 84 + 50 * u64::from(count) {
            return binary(input, count, scale)?.write(output, scale, split_planes);
        }
        input.rewind()?;
    }
    ascii(input, scale)?.write(output, scale, split_planes)
}
