use std::{fs::File, io::BufReader, process::Command};

#[test]
#[ignore = "Opens a native Glow window and requires a display"]
fn cantilever_png_contains_the_rendered_surface() {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_rattle-desktop"))
        .current_dir(dir.path())
        .args(["--snapshot", "cantilever.png"])
        .status()
        .unwrap();
    assert!(status.success());

    let file = File::open(dir.path().join("cantilever.png")).unwrap();
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    let (w, h) = (info.width as usize, info.height as usize);
    // Look for a broad area of field colors away from the legend and panels.
    // The drafting background and wire outline alone must fail this check.
    let (rgba, _) = pixels.as_chunks::<4>();
    let colored = rgba
        .iter()
        .enumerate()
        .filter(|(i, rgba)| {
            (w * 2 / 5..w * 2 / 3).contains(&(i % w))
                && (h / 3..h * 2 / 3).contains(&(i / w))
                && rgba[0].abs_diff(rgba[2]) > 75
        })
        .count();
    assert!(
        colored > w * h / 200,
        "missing 3D result in {w} × {h} frame"
    );
}
