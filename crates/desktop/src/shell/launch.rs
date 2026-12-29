//! A requested startup solve reports its outcome to main, even when the window
//! closes early. Normal interactive opens do not enter this path.
use super::*;
use crate::viewport::Field;
use crate::{Appearance, Args, ResultField};
use anyhow::{bail, ensure, Context as _};
use std::io::ErrorKind;
use std::sync::mpsc::Sender;
use std::time::Instant;
use tempfile::NamedTempFile;

pub(super) struct Launch {
    done: Sender<Result<()>>,
    snapshot: Option<Snapshot>,
}

struct Snapshot {
    path: PathBuf,
    file: NamedTempFile,
    deadline: Instant,
    /// Frames shown since the solve. Panels measure themselves in the first.
    shown: u8,
    request: Option<UserData>,
}

impl Desktop {
    pub fn launch(ctx: &Context, args: Args, done: Sender<Result<()>>) -> Result<Self> {
        let solve = args.solve_on_open();
        if let Some(path) = args.study.as_ref().filter(|_| solve) {
            // Opening a pipe here could block the event loop before its first frame.
            ensure!(
                path.is_file(),
                "Expected a study file at {}",
                path.display()
            );
        }
        let snapshot = args.snapshot.map(Snapshot::stage).transpose()?;
        let mut app = Self::new(ctx, args.study);
        ribbon::set_theme(
            ctx,
            match args.theme {
                Appearance::System => ThemePreference::System,
                Appearance::Light => ThemePreference::Light,
                Appearance::Dark => ThemePreference::Dark,
            },
        );
        if snapshot.is_some() {
            // Capture the settled view, not a frame of a transition.
            ctx.all_styles_mut(|style| style.animation_time = 0.0);
        }
        app.display.view.field = match args.field {
            ResultField::VonMises => Field::VonMises,
            ResultField::Displacement => Field::Displacement,
        };
        app.display.view.outline = !args.no_outline;
        if solve {
            if let Some(error) = &app.doc.error {
                bail!("{error}");
            }
            app.go(Tab::Results);
            app.launch = Some(Launch { done, snapshot });
        }
        Ok(app)
    }

    pub(super) fn finish_launch(&mut self, ctx: &Context, generation: u64) {
        let Some(mut launch) = self.launch.take() else {
            return;
        };
        // An interactive user may edit or open another file during --solve.
        // Leave that document open and never auto-solve the replacement.
        if !launch.capturing()
            && (self.doc.generation != generation || self.doc.dirty || self.has_draft())
        {
            let _ = launch
                .done
                .send(Err(anyhow::anyhow!("Study changed during startup")));
            return;
        }
        let capture = launch.capturing();
        let result = match launch.poll(ctx, &self.doc) {
            Ok(false) => {
                self.launch = Some(launch);
                return;
            }
            Ok(true) => launch.snapshot.map_or(Ok(()), Snapshot::publish),
            Err(error) => Err(error),
        };
        if capture || result.is_err() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let _ = launch.done.send(result);
    }
}

impl Launch {
    pub(super) fn capturing(&self) -> bool {
        self.snapshot.is_some()
    }

    fn poll(&mut self, ctx: &Context, doc: &Document) -> Result<bool> {
        if let Some(error) = &doc.error {
            bail!("{error}");
        }
        if let Some(snapshot) = &self.snapshot {
            ensure!(Instant::now() < snapshot.deadline, "Snapshot timed out");
        }
        if doc.job.is_some() {
            return Ok(false);
        }
        ensure!(doc.solution.is_some(), "Study ended without a solution");
        let Some(snapshot) = &mut self.snapshot else {
            return Ok(true);
        };
        ensure!(!doc.convergence.is_empty(), "Missing convergence history");
        snapshot.capture(ctx)
    }
}

impl Snapshot {
    fn stage(path: PathBuf) -> Result<Self> {
        ensure!(
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png")),
            "Choose a new .png file"
        );
        let path = std::path::absolute(path)?;
        match path.symlink_metadata() {
            Ok(_) => bail!("Refusing to overwrite {}", path.display()),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("Cannot inspect {}", path.display())),
        }
        let file = NamedTempFile::new_in(path.parent().context("Missing output directory")?)
            .with_context(|| format!("Cannot write beside {}", path.display()))?;
        Ok(Self {
            path,
            file,
            deadline: Instant::now() + Duration::from_secs(600),
            shown: 0,
            request: None,
        })
    }

    fn capture(&mut self, ctx: &Context) -> Result<bool> {
        // Glow paints the next frame, including the 3D callback, before reading
        // it back. Keep the event loop alive until the matching reply arrives.
        let Some(request) = &self.request else {
            self.shown += 1;
            if self.shown > 2 && !ctx.will_discard() {
                let tag = UserData::new(());
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(tag.clone()));
                self.request = Some(tag);
                self.deadline = Instant::now() + Duration::from_secs(15);
            }
            ctx.request_repaint();
            return Ok(false);
        };
        let image = ctx.input(|i| {
            i.events.iter().find_map(|event| match event {
                Event::Screenshot {
                    viewport_id: ViewportId::ROOT,
                    user_data,
                    image,
                } if user_data == request => Some(image.clone()),
                _ => None,
            })
        });
        let Some(image) = image else {
            ctx.request_repaint_after(Duration::from_millis(50));
            return Ok(false);
        };
        let mut encoder = png::Encoder::new(
            &mut self.file,
            image.width().try_into()?,
            image.height().try_into()?,
        );
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(image.as_raw())?;
        writer.finish()?;
        Ok(true)
    }

    fn publish(self) -> Result<()> {
        // A second process may have created the destination during the solve.
        self.file.persist_noclobber(&self.path).with_context(|| {
            format!("Cannot publish {} without overwriting", self.path.display())
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::{fs, sync::mpsc};

    fn frame(ctx: &Context, app: &mut Desktop) -> FullOutput {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 800.))),
            ..Default::default()
        };
        ctx.run(input, |ctx| app.show(ctx))
    }

    fn commands(frame: &FullOutput) -> &[ViewportCommand] {
        &frame.viewport_output[&ViewportId::ROOT].commands
    }

    fn requests(frame: &FullOutput) -> usize {
        commands(frame)
            .iter()
            .filter(|c| matches!(c, ViewportCommand::Screenshot(_)))
            .count()
    }

    fn wait_for_jobs(ctx: &Context, app: &mut Desktop) -> FullOutput {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let frame = frame(ctx, app);
            if app.doc.job.is_none() {
                return frame;
            }
            assert_eq!(requests(&frame), 0);
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
    }

    #[test]
    fn solve_opens_results_and_a_subsequent_file_still_opens_for_inspection() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("study.json");
        jobs::save_study(&Study::default(), &file).unwrap();
        let (done, outcome) = mpsc::channel();
        let args = Args::parse_from(["desktop", file.to_str().unwrap(), "--solve"]);
        let mut app = Desktop::launch(&ctx, args, done).unwrap();
        let output = wait_for_jobs(&ctx, &mut app);
        outcome.try_recv().unwrap().unwrap();
        assert_eq!(app.tab, Tab::Results);
        assert!(app.doc.solution.is_some() && app.display.view.warp > 1.);
        assert!(!commands(&output)
            .iter()
            .any(|c| matches!(c, ViewportCommand::Close | ViewportCommand::Screenshot(_))));
        app.open(file).unwrap();
        wait_for_jobs(&ctx, &mut app);
        assert_eq!(app.tab, Tab::Study);
        assert!(app.doc.mesh().is_some() && app.doc.solution.is_none());
    }

    #[test]
    fn snapshot_requests_one_solved_frame_and_times_out_without_a_reply() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("study.json");
        let path = dir.path().join("new.png");
        jobs::save_study(&Study::default(), &file).unwrap();
        let (done, outcome) = mpsc::channel();
        let args = Args::parse_from([
            "desktop",
            file.to_str().unwrap(),
            "--snapshot",
            path.to_str().unwrap(),
            "--field",
            "displacement",
            "--no-outline",
        ]);
        let mut app = Desktop::launch(&ctx, args, done).unwrap();
        let mut drop = RawInput {
            dropped_files: vec![DroppedFile {
                path: Some(dir.path().join("another.step")),
                ..Default::default()
            }],
            ..Default::default()
        };
        eframe::App::raw_input_hook(&mut app, &ctx, &mut drop);
        assert!(drop.dropped_files.is_empty());
        assert_eq!(requests(&wait_for_jobs(&ctx, &mut app)), 0);
        assert_eq!(requests(&frame(&ctx, &mut app)), 0);
        let output = frame(&ctx, &mut app);
        assert_eq!(app.display.view.field, Field::Displacement);
        assert!(!app.display.view.outline);
        for label in ["Converged", "mm at nodes", "Iteration"] {
            let present = output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == label));
            assert!(present, "missing {label}");
        }
        assert!(output
            .shapes
            .iter()
            .any(|s| matches!(s.shape, Shape::Callback(_))));
        assert_eq!(requests(&output), 1);
        assert_eq!(requests(&frame(&ctx, &mut app)), 0);
        assert!(!path.exists());
        let launch = app.launch.as_mut().unwrap();
        launch.snapshot.as_mut().unwrap().deadline = Instant::now();
        let output = frame(&ctx, &mut app);
        assert!(commands(&output)
            .iter()
            .any(|c| matches!(c, ViewportCommand::Close)));
        let error = outcome.try_recv().unwrap().unwrap_err();
        assert!(error.to_string().contains("timed out"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn cancelled_mesh_fails_without_saving_the_example() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.png");
        let args = Args::parse_from(["desktop", "--snapshot", path.to_str().unwrap()]);
        let (done, outcome) = mpsc::channel();
        let mut app = Desktop::launch(&ctx, args, done).unwrap();
        app.doc.job.as_ref().unwrap().cancel();
        let output = wait_for_jobs(&ctx, &mut app);
        assert_eq!(requests(&output), 0);
        let error = outcome.try_recv().unwrap().unwrap_err();
        assert!(error.to_string().contains("without a solution"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn never_replaces_a_file_even_if_created_during_the_solve() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.png");
        assert!(Snapshot::stage(dir.path().join("bad.jpg")).is_err());
        assert!(Snapshot::stage(dir.path().join("missing/new.png")).is_err());
        let snapshot = Snapshot::stage(path.clone()).unwrap();
        fs::write(&path, "other file").unwrap();
        assert!(snapshot.publish().is_err());
        assert!(Snapshot::stage(path.clone()).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "other file");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
