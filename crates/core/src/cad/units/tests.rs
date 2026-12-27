use super::{stage, Scan, MAX_ENTRIES, MAX_RECORD, UNVERIFIED};
use crate::{build_mesh, mesh_stats, Geometry, Mesh, MeshSettings};
use anyhow::Result;
use std::io::{Read, Seek, Write};

const BAR: &str = include_str!("../../../../../examples/cad/bar.step");
const PLATE: &str = include_str!("../../../../../examples/cad/plate.step");
const BRACKET: &str = include_str!("../../../../../examples/bracket/bracket.step");
const ASSIGNMENT: &str = "GLOBAL_UNIT_ASSIGNED_CONTEXT\n((#346,#347,#348))";
const MM: &str = "#346 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );";
const CM: &str = "#351 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.) );";

fn check(text: &str) -> Option<&'static str> {
    let mut input = tempfile::tempfile().unwrap();
    input.write_all(text.as_bytes()).unwrap();
    input.rewind().unwrap();
    let mut copy = tempfile::tempfile().unwrap();
    let warning = stage(input, copy.try_clone().unwrap()).unwrap();
    copy.rewind().unwrap();
    let mut bytes = vec![];
    copy.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, text.as_bytes());
    warning
}

fn import(text: &str, size_mm: f64) -> Result<Mesh> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("part.STP");
    std::fs::write(&path, text)?;
    build_mesh(
        &Geometry::Step { path },
        &MeshSettings {
            size_mm,
            ..Default::default()
        },
    )
}

fn converted(name: &str, factor: f64) -> String {
    BAR.replace(
        MM,
        &format!(
            "#346=(CONVERSION_BASED_UNIT('{name}',#351) LENGTH_UNIT() NAMED_UNIT(#352));
         #351=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE({factor}),#353);
         #352=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);
         #353=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));"
        ),
    )
}

#[test]
fn rejects_missing_and_duplicate_assignments_before_meshing() {
    // #349 (uncertainty) still references #346 even when the shape does not.
    let duplicate = BAR.replace(MM, &format!("{MM}\n{CM}"));
    for (text, issue) in [
        (BAR.replace("\r\n", "\n").replace(ASSIGNMENT, ""), "no"),
        (BAR.replace("#346,#347", "#347"), "no"),
        (BAR.replace("#346,#347", "#346,#346,#347"), "multiple"),
        (duplicate.replace("#346,#347", "#346,#351,#347"), "multiple"),
        (duplicate.replace("#346,#347", "#351,#346,#347"), "multiple"),
    ] {
        let msg = import(&text, 40.).unwrap_err().to_string();
        assert!(
            msg.contains(&format!("#345 has {issue} length unit")),
            "{msg}"
        );
        assert!(
            msg.contains("raw STEP units") && msg.contains("bounds in mm"),
            "{msg}"
        );
    }
}

#[test]
fn checks_each_shape_context_and_ignores_nested_parametric_and_unassigned_units() {
    for text in [
        BAR,
        PLATE,
        BRACKET,
        &converted("INCH", 25.4),
        &converted("FOOT", 304.8),
    ] {
        assert_eq!(check(text), None);
    }
    let two = BAR.replace(MM, &format!(
        "{MM}{CM}
         #352=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#351,#347,#348)) REPRESENTATION_CONTEXT('',''));
         #353=SHAPE_REPRESENTATION('',(#11),#352);"
    ));
    assert_eq!(check(&two), None);
    let broken = two.replace("#351,#347", "#347");
    let err = import(&broken, 40.).unwrap_err().to_string();
    assert!(err.contains("#352 has no length unit"), "{err}");
    assert_eq!(
        check(&broken.replace("#353=SHAPE_REPRESENTATION('',(#11),#352);", "")),
        None
    );
}

#[test]
fn handles_comments_and_quoted_decoys_across_buffers() {
    let text = BAR
        .replace("\r\n", "\n")
        .replace(
            "Context #1",
            r"Don''t; \S\' */ GLOBAL_UNIT_ASSIGNED_CONTEXT((#346)) /*",
        )
        .replace(
            ASSIGNMENT,
            "GLOBAL_UNIT_ASSIGNED_CONTEXT\r\n/* '; #346=(); */ ((#00346, #347,#348))",
        )
        .replace("LENGTH_UNIT()", "LENGTH_UNIT /* ; #351 = (''); */ ()");
    let mut scan = Scan::default();
    for byte in text.as_bytes() {
        scan.feed(std::slice::from_ref(byte)).unwrap();
    }
    assert_eq!(scan.index.check().unwrap(), None);
    let decoy = text.replace("#00346, ", "/*#346,*/");
    let msg = import(&decoy, 40.).unwrap_err().to_string();
    assert!(msg.contains("#345 has no length unit"), "{msg}");
}

#[test]
fn follows_chained_conversion_factors_without_counting_them_as_assignments() {
    let foot = converted("FOOT", 12.)
        .replace("12),#353", "12.),#354")
        .replace(
            "#352=DIMENSIONAL_EXPONENTS",
            "#354=(CONVERSION_BASED_UNIT('INCH',#355)LENGTH_UNIT()NAMED_UNIT(#352));
         #355=(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(2.54E1),#353));
         #352=DIMENSIONAL_EXPONENTS",
        );
    assert_eq!(check(&foot), None);
    assert_eq!(check(&foot.replace("2.54E1", "-25.4")), Some(UNVERIFIED));
}

#[test]
fn warns_when_references_or_syntax_cannot_be_resolved() {
    let inch = converted("INCH", 25.4);
    for text in [
        BAR.replace("#345);", "#992);"),
        BAR.replace("#346,#347", "#346,#992,#347"),
        BAR.replace("#346,#347", "#3/**/46,#347"),
        BAR.replace("LENGTH_UNIT()", "LENGTH_\nUNIT()"),
        BAR.replace("LENGTH_UNIT()", "length_unit()"),
        BAR.replace("LENGTH_UNIT()", "LENGTH_UNIT() LENGTH_UNIT()"),
        BAR.replace("NAMED_UNIT(*) SI_UNIT(.MILLI.", "SI_UNIT(.MILLI."),
        BAR.replace(
            "REPRESENTATION_CONTEXT('Context #1',",
            "OTHER('Context #1',",
        ),
        BAR.replace(".MILLI.", ".UNKNOWN."),
        BAR.replace("SI_UNIT(.MILLI.,.METRE.)", "SI_UNIT($,.RADIAN.)"),
        inch.replace("#351=LENGTH_MEASURE", "#992=LENGTH_MEASURE"),
        inch.replace("25.4),#353", "25.4),#346"),
        BAR.to_owned() + "/* unfinished",
        BAR.to_owned() + "'unfinished",
        BAR.to_owned() + &"x".repeat(MAX_RECORD + 1) + ";",
        BAR.replace("#347", "#7")
            .replace("#346,#7", &format!("#346,{}#7", "#7,".repeat(MAX_ENTRIES))),
    ] {
        assert_eq!(check(&text), Some(UNVERIFIED));
    }
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn metric_inch_and_foot_bounds_are_converted_by_gmsh() {
    for (text, scale) in [
        (BAR.to_owned(), 1.),
        (BAR.replace(".MILLI.", ".CENTI."), 10.),
        (BAR.replace(".MILLI.", "$"), 1000.),
        (converted("INCH", 25.4), 25.4),
        (converted("FOOT", 304.8), 304.8),
    ] {
        let mesh = import(&text, 4. * scale).unwrap();
        let stats = mesh_stats(&mesh).unwrap();
        assert!(
            !stats.warnings.iter().any(|w| w.contains("STEP scale")),
            "{:?}",
            stats.warnings
        );
        for (extent, original) in stats.max_mm.into_iter().zip([100., 10., 10.]) {
            assert!((extent / scale - original).abs() < 1e-8);
        }
        assert!((stats.volume_mm3 / (10_000. * scale.powi(3)) - 1.).abs() < 1e-8);
    }
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn unrecognized_shape_context_warns_on_the_imported_mesh() {
    let start = BAR.find("#345 =").unwrap();
    let end = BAR.find(MM).unwrap();
    let mut text = BAR.to_string();
    text.replace_range(start..end, "#345 = REPRESENTATION_CONTEXT('','');\n");
    let mesh = import(&text, 4.).unwrap();
    assert_eq!(mesh.warnings.first().map(String::as_str), Some(UNVERIFIED));
    assert_eq!(mesh_stats(&mesh).unwrap().warnings[0], UNVERIFIED);
    assert!(UNVERIFIED.len() <= 160); // Fits the MCP warning preview.
}
