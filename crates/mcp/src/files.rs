//! All client paths (including paths in saved JSON) go through this module.
//! Pin each parent and never follow a client-supplied link. Publish exports
//! after the core writer and flush succeed, without opening a destination for write.
use std::{
    fs::File,
    io::{self, BufWriter, Read, Write},
    path::{Component, Path, PathBuf},
};

use anyhow::{bail, ensure, Context, Result};
use rattle_core::{Geometry, Study};
use tempfile::NamedTempFile;

use crate::protocol::MAX_INPUT;

struct Root {
    requested: PathBuf,
    path: PathBuf,
    dir: File,
}

pub struct Workspace(Vec<Root>);

impl Workspace {
    pub fn new(roots: Vec<PathBuf>) -> Result<Self> {
        ensure!(!roots.is_empty(), "Specify at least one root directory");
        let roots = roots
            .into_iter()
            .map(|root| {
                let requested = std::path::absolute(&root)?;
                let path = root
                    .canonicalize()
                    .with_context(|| format!("Invalid root {}", root.display()))?;
                ensure!(
                    path.to_str().is_some(),
                    "Workspace roots must be UTF-8 paths"
                );
                let dir = platform::directory(&path)?;
                ensure!(dir.metadata()?.is_dir(), "Expected an existing directory");
                Ok(Root {
                    requested,
                    path,
                    dir,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self(roots))
    }

    /// Absolute paths as supplied, before canonicalization adds Windows verbatim prefixes.
    pub fn requested_roots(&self) -> impl Iterator<Item = &Path> {
        self.0.iter().map(|root| root.requested.as_path())
    }

    pub fn resolve(&self, path: &Path, base: Option<&Path>) -> Result<PathBuf> {
        ensure!(
            path.to_str().is_some_and(|s| !s.is_empty()
                && s.len() <= 4096
                && !s.chars().any(char::is_control)),
            "Path must be 1..4096 bytes of text"
        );
        ensure!(
            !path.components().any(|c| c == Component::ParentDir),
            "Parent traversal (..) is not allowed"
        );
        let path = if path.is_absolute() {
            path.to_owned()
        } else {
            ensure!(
                !path.has_root() && !matches!(path.components().next(), Some(Component::Prefix(_))),
                "Root-relative and drive-relative paths are not allowed"
            );
            base.unwrap_or(&self.0[0].path).join(path)
        };
        for root in &self.0 {
            if let Ok(rel) = path
                .strip_prefix(&root.path)
                .or_else(|_| path.strip_prefix(&root.requested))
            {
                ensure!(
                    rel.file_name().is_some()
                        && rel.components().all(|c| matches!(c, Component::Normal(_))),
                    "Use a regular file below a workspace root"
                );
                #[cfg(windows)]
                for part in rel.iter() {
                    let part = part.to_string_lossy();
                    ensure!(
                        !part.contains(':') && !part.ends_with(['.', ' ']),
                        "Invalid Windows path component"
                    );
                }
                return Ok(root.path.join(rel));
            }
        }
        bail!("Path is outside the configured workspace roots")
    }

    fn location<'a>(&'a self, path: &'a Path) -> Result<(&'a Root, &'a Path)> {
        self.0
            .iter()
            .find_map(|r| {
                path.strip_prefix(&r.path)
                    .ok()
                    .filter(|p| {
                        p.file_name().is_some()
                            && p.components().all(|c| matches!(c, Component::Normal(_)))
                    })
                    .map(|rel| (r, rel))
            })
            .context("File is outside workspace")
    }

    fn read(&self, path: &Path) -> Result<File> {
        let (root, rel) = self.location(path)?;
        let file = platform::read(root, rel)
            .context("Cannot open input. Check existence and avoid symlinks")?;
        ensure!(file.metadata()?.is_file(), "Expected a regular input file");
        Ok(file)
    }

    pub fn study(&self, path: &Path) -> Result<Study> {
        extension(path, &["json"])?;
        let mut bytes = Vec::new();
        self.read(path)?
            .take(MAX_INPUT as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= MAX_INPUT, "Study exceeds 1 MiB");
        serde_json::from_slice(&bytes).context("Invalid core study JSON")
    }

    pub fn write(
        &self,
        path: &Path,
        overwrite: bool,
        writer: impl FnOnce(&mut dyn Write) -> Result<()>,
    ) -> Result<u64> {
        let (root, rel) = self.location(path)?;
        platform::publish(root, rel, overwrite, |file| {
            let mut out = BufWriter::with_capacity(128 * 1024, file);
            writer(&mut out)?;
            out.flush()?;
            file.sync_all()?;
            Ok(file.metadata()?.len())
        })
        .context("Could not publish output")
    }
}

pub fn extension(path: &Path, allowed: &[&str]) -> Result<()> {
    ensure!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| allowed.iter().any(|e| ext.eq_ignore_ascii_case(e))),
        "Expected a file ending in .{}",
        allowed.join(" or .")
    );
    Ok(())
}

pub fn geometry_path(geometry: &mut Geometry) -> Option<&mut PathBuf> {
    match geometry {
        Geometry::Step { path } | Geometry::Stl { path, .. } => Some(path),
        Geometry::Block { .. } => None,
    }
}

/// A mesher may need a path, not an open file. Give it a private, fixed-name-
/// suffix snapshot, never a path that the client can replace between checks.
/// The Study itself keeps the resolved source path for saving and reopening.
pub struct Source {
    original: PathBuf,
    copy: NamedTempFile,
}

impl Source {
    pub fn capture(
        workspace: &Workspace,
        geometry: &mut Geometry,
        base: Option<&Path>,
    ) -> Result<Option<Self>> {
        let (path, suffix) = match geometry {
            Geometry::Block { .. } => return Ok(None),
            Geometry::Step { path } => {
                extension(path, &["step", "stp"])?;
                (path, ".step")
            }
            Geometry::Stl { path, .. } => {
                extension(path, &["stl"])?;
                (path, ".stl")
            }
        };
        *path = workspace.resolve(path, base)?;
        let input = workspace.read(path)?;
        let mut copy = tempfile::Builder::new()
            .prefix("rattle-")
            .suffix(suffix)
            .tempfile()?;
        let size = input.metadata()?.len();
        ensure!(
            size > 0 && size <= 512 * 1024 * 1024,
            "Expected a nonempty CAD file at most 512 MiB"
        );
        ensure!(
            io::copy(&mut input.take(size + 1), copy.as_file_mut())? == size,
            "Input changed during import"
        );
        Ok(Some(Self {
            original: path.clone(),
            copy,
        }))
    }

    pub fn geometry(&self, geometry: &Geometry) -> Geometry {
        let mut snapshot = geometry.clone();
        *geometry_path(&mut snapshot).unwrap() = self.copy.path().into();
        snapshot
    }

    pub fn check_unchanged(&self, workspace: &Workspace) -> Result<()> {
        let mut source = workspace.read(&self.original)?;
        let mut snapshot = self.copy.reopen()?;
        let mut a = [0; 16 * 1024];
        let mut b = [0; 16 * 1024];
        loop {
            let n = snapshot.read(&mut a)?;
            ensure!(
                source.read_exact(&mut b[..n]).is_ok() && a[..n] == b[..n],
                "Geometry changed since import. Reopen it and reselect faces before saving"
            );
            if n == 0 {
                ensure!(
                    source.read(&mut b)? == 0,
                    "Geometry changed since import. Reopen it before saving"
                );
                return Ok(());
            }
        }
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
    use rustix::io::Errno;
    use std::{
        ffi::OsStr,
        hash::{BuildHasher, RandomState},
    };

    pub fn directory(path: &Path) -> Result<File> {
        Ok(File::open(path)?)
    }

    fn parent<'a>(root: &Root, rel: &'a Path) -> Result<(File, &'a OsStr)> {
        let mut dir = root.dir.try_clone()?;
        for component in rel.parent().unwrap().iter() {
            dir = fs::openat(
                &dir,
                component,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )?
            .into();
        }
        Ok((dir, rel.file_name().unwrap()))
    }

    fn exists(dir: &File, name: &OsStr) -> Result<bool> {
        match fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => {
                ensure!(
                    FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile,
                    "Refusing symlink or special file"
                );
                Ok(true)
            }
            Err(Errno::NOENT) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    pub fn read(root: &Root, rel: &Path) -> Result<File> {
        let (dir, name) = parent(root, rel)?;
        ensure!(exists(&dir, name)?, "Input does not exist");
        Ok(fs::openat(
            &dir,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )?
        .into())
    }

    struct Staging<'a>(&'a File, String);
    impl Drop for Staging<'_> {
        fn drop(&mut self) {
            let _ = fs::unlinkat(self.0, self.1.as_str(), AtFlags::empty());
        }
    }

    pub fn publish(
        root: &Root,
        rel: &Path,
        overwrite: bool,
        writer: impl FnOnce(&File) -> Result<u64>,
    ) -> Result<u64> {
        let (dir, name) = parent(root, rel)?;
        ensure!(
            !exists(&dir, name)? || overwrite,
            "Output exists. Choose a new path or set overwrite:true"
        );
        let temp = format!(".rattle-{:016x}.tmp", RandomState::new().hash_one(name));
        let out: File = fs::openat(
            &dir,
            temp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?
        .into();
        let staging = Staging(&dir, temp);
        let bytes = writer(&out)?;
        if overwrite {
            exists(&dir, name)?;
            fs::renameat(&dir, staging.1.as_str(), &dir, name)?;
        } else {
            // linkat is atomic and never replaces an existing destination.
            fs::linkat(&dir, staging.1.as_str(), &dir, name, AtFlags::empty())?;
        }
        Ok(bytes)
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        fs::OpenOptions,
        os::windows::fs::{MetadataExt, OpenOptionsExt},
    };

    const REPARSE_POINT: u32 = 0x400;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;

    pub fn directory(path: &Path) -> Result<File> {
        // Deny delete sharing while the directory is part of an active path.
        let dir = OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
            .open(path)?;
        let metadata = dir.metadata()?;
        ensure!(
            metadata.is_dir() && metadata.file_attributes() & REPARSE_POINT == 0,
            "Expected a directory without reparse points"
        );
        Ok(dir)
    }

    fn parent(root: &Root, rel: &Path) -> Result<(Vec<File>, PathBuf)> {
        let mut guards = vec![root.dir.try_clone()?];
        let mut path = root.path.clone();
        for part in rel.parent().unwrap().iter() {
            path.push(part);
            guards.push(directory(&path)?);
        }
        Ok((guards, path.join(rel.file_name().unwrap())))
    }

    pub fn read(root: &Root, rel: &Path) -> Result<File> {
        let (_guards, path) = parent(root, rel)?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(OPEN_REPARSE_POINT)
            .open(path)?;
        ensure!(
            file.metadata()?.file_attributes() & REPARSE_POINT == 0,
            "Refusing reparse point"
        );
        Ok(file)
    }

    pub fn publish(
        root: &Root,
        rel: &Path,
        overwrite: bool,
        writer: impl FnOnce(&File) -> Result<u64>,
    ) -> Result<u64> {
        let (_guards, path) = parent(root, rel)?;
        match path.symlink_metadata() {
            Ok(meta) => {
                ensure!(
                    meta.is_file() && meta.file_attributes() & REPARSE_POINT == 0,
                    "Refusing reparse point or special file"
                );
                ensure!(
                    overwrite,
                    "Output exists. Choose a new path or set overwrite:true"
                );
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
        let temp = NamedTempFile::new_in(path.parent().unwrap())?;
        let bytes = writer(temp.as_file())?;
        // PersistError owns the staged file. Drop it before returning the I/O error.
        if overwrite {
            temp.persist(path).map_err(|e| e.error)?;
        } else {
            temp.persist_noclobber(path).map_err(|e| e.error)?;
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn writer_error_preserves_old_contents_and_cleans_the_staging_file() -> Result<()> {
        let root = tempfile::tempdir()?;
        let workspace = Workspace::new(vec![root.path().to_owned()])?;
        let target = workspace.resolve(Path::new("mesh.vtu"), None)?;
        fs::write(&target, b"previous")?;
        let result = workspace.write(&target, true, |out| {
            out.write_all(b"partial output")?;
            bail!("simulated export failure")
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&target)?, b"previous");
        assert_eq!(root.path().read_dir()?.count(), 1);
        Ok(())
    }

    #[test]
    fn file_created_during_export_wins_without_overwrite() -> Result<()> {
        let root = tempfile::tempdir()?;
        let workspace = Workspace::new(vec![root.path().to_owned()])?;
        let target = workspace.resolve(Path::new("mesh.vtu"), None)?;
        let result = workspace.write(&target, false, |out| {
            out.write_all(b"export")?;
            fs::write(&target, b"another writer")?;
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&target)?, b"another writer");
        assert_eq!(root.path().read_dir()?.count(), 1);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn swapping_a_directory_for_a_link_cannot_redirect_a_staged_export() -> Result<()> {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        let workspace = Workspace::new(vec![root.path().to_owned()])?;
        let target = workspace.resolve(Path::new("nested/data.csv"), None)?;
        let parent = target.parent().unwrap();
        fs::create_dir(parent)?;
        let moved = root.path().join("moved");
        fs::write(outside.path().join("data.csv"), b"private")?;
        workspace.write(&target, true, |out| {
            fs::rename(parent, &moved)?;
            symlink(outside.path(), parent)?;
            out.write_all(b"export")?;
            Ok(())
        })?;
        assert_eq!(fs::read(outside.path().join("data.csv"))?, b"private");
        assert_eq!(fs::read(moved.join("data.csv"))?, b"export");
        Ok(())
    }
}
