use crate::{mesh::check_cancel, Cancel, MeshSettings};
use anyhow::{bail, ensure, Context, Result};
use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(super) enum Source {
    Step,
    Stl { volume: f64, area: f64 },
}

pub(super) struct SourceMeasures {
    pub volume_mm3: f64,
    pub area_mm2: f64,
    pub shortest_span_mm: f64,
}

pub(super) fn source_measures(text: &str) -> Result<SourceMeasures> {
    let mut fields = text.split_whitespace();
    let mut next = || {
        fields
            .next()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.)
            .context("Invalid or missing Gmsh source measurement")
    };
    let measures = SourceMeasures {
        volume_mm3: next()?,
        area_mm2: next()?,
        shortest_span_mm: next()?,
    };
    ensure!(
        fields.next().is_none(),
        "Unexpected Gmsh source measurements"
    );
    Ok(measures)
}

fn executable(path: &Path) -> bool {
    if !path.is_absolute() || !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(windows)]
    {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    }
}

fn absolute_env(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn sdk_bin() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    return Some(absolute_env("HOME")?.join("Library/Application Support/Rattle FEA/gmsh/bin"));
    #[cfg(windows)]
    return Some(absolute_env("LOCALAPPDATA")?.join("Rattle FEA/gmsh/bin"));
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let data = absolute_env("XDG_DATA_HOME")
            .or_else(|| Some(absolute_env("HOME")?.join(".local/share")))?;
        Some(data.join("rattle-fea/gmsh/bin"))
    }
}

pub(super) fn locate() -> Result<PathBuf> {
    if let Some(path) = env::var_os("RATTLE_GMSH") {
        let path = PathBuf::from(path);
        ensure!(
            executable(&path),
            "RATTLE_GMSH must be an absolute path to the executable Gmsh CLI"
        );
        return Ok(path);
    }
    let name = if cfg!(windows) { "gmsh.exe" } else { "gmsh" };
    let mut candidates: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(name))
        .collect();
    if let Some(dir) = sdk_bin() {
        candidates.push(dir.join(name));
    }
    #[cfg(target_os = "macos")]
    {
        let app = "Applications/Gmsh.app/Contents/MacOS/gmsh";
        candidates.push(Path::new("/").join(app));
        if let Some(home) = absolute_env("HOME") {
            candidates.push(home.join(app));
        }
    }
    if let Ok(exe) = env::current_exe() {
        candidates.push(exe.with_file_name(name));
    }
    candidates.into_iter().find(|p| executable(p)).context(
        "Gmsh CLI not found. Install Gmsh from gmsh.info and add it to PATH or set RATTLE_GMSH to its absolute executable path",
    )
}

fn script(source: Source, settings: &MeshSettings, fields: &str, split: bool) -> String {
    let shape = match source {
        Source::Step => r#"SetFactory("OpenCASCADE");
Geometry.OCCTargetUnit = "MM";
Geometry.OCCImportLabels = 0;
imported() = ShapeFromFile("part.step");
volumes() = Volume{:};
If (#volumes() != 1)
  Error("STEP requires exactly one solid volume, found %g. Export a single closed solid.", #volumes());
EndIf
surfaces() = Surface{:};
shell() = Boundary{Volume{volumes()};};
If (#shell() != #surfaces())
  Error("STEP contains extra surfaces. Export one closed solid without separate sheets.");
EndIf
volume = Mass Volume{volumes(0)};
area = 0;
faceAreas = "";
For i In {0:#surfaces()-1}
  faceArea = Mass Surface{surfaces(i)};
  area += faceArea;
  // Batch records so a redirected Printf need not open the file for every face.
  faceAreas = StrCat(faceAreas, Sprintf("step:%.0f %.17g ", surfaces(i), faceArea));
  If ((i+1) % 16 == 0 || i+1 == #surfaces())
    Printf(faceAreas) >> "step-areas.txt";
    faceAreas = "";
  EndIf
EndFor"#.to_string(),
        Source::Stl { volume, area } => format!(r#"volume = {volume:e};
area = {area:e};
Merge "skin.msh";
ClassifySurfaces{{{:e} * Pi / 180, 1, {}, Pi}};
CreateGeometry;
Surface Loop(1) = Surface{{:}};
Volume(1) = {{1}};
volumes() = Volume{{:}};"#, settings.feature_angle_deg, u8::from(split)),
    };
    // Reject grossly oversized requests before allocating a fine surface mesh.
    // The exact limit is also enforced after each stage and by the MSH reader.
    format!(
        r#"General.AbortOnError = 4;
{shape}
h = {size:e};
limit = {limit};
If (volume <= 0 || area <= 0)
  Error("Expected one closed solid with positive volume and surface area");
EndIf
If (volume > 4 * limit * h^3 || area > 8 * limit * h^2)
  Printf("preflight") > "node-limit.txt";
  Error("Requested size is too fine for max_nodes=%.0f. Increase size_mm or check the units.", limit);
EndIf
bb() = BoundingBox Volume{{volumes(0)}};
span = Min(bb(3)-bb(0), Min(bb(4)-bb(1), bb(5)-bb(2)));
Printf("%.17g %.17g %.17g", volume, area, span) > "source.txt";
Mesh.MeshSizeMax = h;
Mesh.MeshSizeMin = {min:e};
Mesh.MeshSizeFromCurvature = {curvature};
Mesh.Optimize = {optimize};
Mesh.Algorithm3D = 10;
Mesh.MaxNumThreads3D = {threads};
Mesh.ElementOrder = 1;
Mesh.Reproducible = 1;
Mesh.Renumber = 1;
Mesh.SaveAll = 1;
{fields}Mesh 2;
If (Mesh.NbNodes > limit)
  Printf("surface %.0f", Mesh.NbNodes) > "node-limit.txt";
  Error("Surface mesh exceeds max_nodes=%.0f. Increase size_mm or min_size_mm.", limit);
EndIf
Mesh 3;
If (Mesh.NbNodes > limit)
  Printf("volume %.0f", Mesh.NbNodes) > "node-limit.txt";
  Error("Volume mesh has %.0f nodes, exceeds max_nodes=%.0f. Increase size_mm or min_size_mm.", Mesh.NbNodes, limit);
EndIf
Save "solid.msh";
"#,
        size = settings.size_mm,
        min = settings.min_size_mm.unwrap_or(0.),
        limit = settings.max_nodes,
        curvature = settings.curvature_samples,
        optimize = u8::from(settings.optimize),
        threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8),
    )
}

fn wait_for_gmsh(child: &mut Child, cancel: &Cancel) -> Result<ExitStatus> {
    let start = Instant::now();
    loop {
        check_cancel(cancel)?;
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if start.elapsed() > Duration::from_secs(600) {
            bail!("Gmsh meshing timed out after 10 minutes. Check the solid and try a coarser size_mm");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn execute(gmsh: &Path, work: &Path, geo: String, cancel: &Cancel) -> Result<(ExitStatus, String)> {
    fs::write(work.join("mesh.geo"), geo)?;
    let log = File::create(work.join("gmsh.log"))?;
    let mut command = Command::new(gmsh);
    command
        .current_dir(work)
        .args([
            "-nopopup",
            "-parse_and_exit",
            "-format",
            "msh2",
            "-bin",
            "-v",
            "2",
            "mesh.geo",
        ])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    // Keep user startup options, GUI state and temporary files out of this job.
    for key in [
        "GMSH_HOME",
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "XDG_CONFIG_HOME",
        "TMPDIR",
        "TMP",
        "TEMP",
    ] {
        command.env(key, work);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    check_cancel(cancel)?;
    let mut child = command
        .spawn()
        .context("Could not start Gmsh. Check RATTLE_GMSH and the native installation")?;
    let status = match wait_for_gmsh(&mut child, cancel) {
        Ok(status) => status,
        Err(error) => {
            // It can exit between polling and killing it. Always reap this child
            // before releasing its working directory, even on a polling error.
            let _ = child.kill();
            child.wait().context("Could not wait for Gmsh to stop")?;
            return Err(error);
        }
    };
    check_cancel(cancel)?;
    let mut bytes = Vec::new();
    File::open(work.join("gmsh.log"))?
        .take(8192)
        .read_to_end(&mut bytes)?;
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

pub(super) fn run(
    work: &Path,
    source: Source,
    settings: &MeshSettings,
    fields: &str,
    cancel: &Cancel,
) -> Result<(SourceMeasures, Vec<String>)> {
    let kind = match source {
        Source::Step => "STEP",
        Source::Stl { .. } => "STL",
    };
    let gmsh = locate()?;
    let (mut status, mut diagnostics) =
        execute(&gmsh, work, script(source, settings, fields, false), cancel)?;
    let mut warnings = Vec::new();
    // Splitting every patch can divide even rectangular end faces in Gmsh 4.
    // Retry only when a smooth patch (e.g. a sphere) needs multiple charts.
    if !status.success()
        && matches!(source, Source::Stl { .. })
        && diagnostics.to_ascii_lowercase().contains("parametriz")
        && !work.join("node-limit.txt").exists()
    {
        (status, diagnostics) =
            execute(&gmsh, work, script(source, settings, fields, true), cancel)?;
        warnings.push(
            "Gmsh had to split curved STL patches. Inspect all face IDs before applying loads."
                .into(),
        );
    }
    // Gmsh's normal diagnostic log is length-limited and may be full of
    // unrelated warnings. Read the exact count from our private job directory.
    if let Ok(record) = fs::read_to_string(work.join("node-limit.txt")) {
        let (stage, observed_nodes) = match record.split_whitespace().collect::<Vec<_>>().as_slice()
        {
            ["preflight"] => ("preflight", None),
            ["face_sizes"] => ("face_sizes", None),
            ["surface", n] => ("surface", Some(n.parse()?)),
            ["volume", n] => ("volume", Some(n.parse()?)),
            _ => bail!("Invalid Gmsh node limit record"),
        };
        return Err(crate::mesh::NodeLimit {
            stage,
            max_nodes: settings.max_nodes,
            observed_nodes,
        }
        .into());
    }
    ensure!(
        status.success() && !diagnostics.lines().any(|l| l.starts_with("Error") || l.contains("ERR StepFile")),
        "Gmsh {kind} import failed ({status}). Check for one watertight solid, intersecting faces or very small features. {}",
        diagnostics.trim()
    );
    warnings.extend(
        diagnostics
            .lines()
            .filter(|l| l.starts_with("Warning"))
            .map(str::to_owned),
    );
    // Keep measurements separate from the bounded, potentially noisy diagnostic log.
    let text = fs::read_to_string(work.join("source.txt"))
        .context("Gmsh did not report source measurements")?;
    Ok((source_measures(&text)?, warnings))
}
