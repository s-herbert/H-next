//! Each reviewed directory has exactly two regular files with fixed names.
//! There are no paths or commands to interpolate from package data.
use crate::files;
use h_call::store::{Error, Result};
use h_sdk::{MANIFEST_FILE, MANIFEST_LIMIT, Manifest, PROGRAM_FILE};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const PROGRAM_LIMIT: u64 = 64 * 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Package {
    pub manifest: Manifest,
    pub fingerprint: String,
}
pub struct Review {
    pub package: Package,
    pub source: PathBuf,
}
struct Contents {
    package: Package,
    data: Vec<u8>,
    image: Vec<u8>,
    executable: PathBuf,
    lock: File,
}
fn regular(path: &Path, directory: bool) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(Error::Invalid(
                "A plugin cannot use links or reparse points",
            ));
        }
    }
    if if directory { !m.is_dir() } else { !m.is_file() } {
        return Err(Error::Invalid("Unexpected plugin file type"));
    }
    Ok(())
}
fn open(path: &Path, limit: u64) -> Result<(File, Vec<u8>)> {
    regular(path, false)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1); // FILE_SHARE_READ, deny changes through startup.
    }
    let file = options.open(path)?;
    let len = file.metadata()?.len();
    if len == 0 || len > limit {
        return Err(Error::Invalid("Invalid plugin file size"));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    (&file).take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != len {
        return Err(Error::Invalid("File changed during review"));
    }
    Ok((file, bytes))
}
fn inspect(dir: &Path) -> Result<Contents> {
    files::check_local(dir)?;
    regular(dir, true)?;
    let mut names = vec![];
    for f in fs::read_dir(dir)?.take(3) {
        names.push(f?.file_name())
    }
    if names.len() != 2
        || ![MANIFEST_FILE, PROGRAM_FILE]
            .iter()
            .all(|s| names.iter().any(|v| v == *s))
    {
        return Err(Error::Invalid(
            "Choose a package with just manifest.hnext and its backend",
        ));
    }
    let (_, data) = open(&dir.join(MANIFEST_FILE), MANIFEST_LIMIT)?;
    let manifest: Manifest = h_call::chat::strict_json(&data)
        .and_then(|v| serde_json::from_value(v).ok())
        .ok_or(Error::Invalid("Invalid manifest or duplicate key"))?;
    if !manifest.valid() {
        return Err(Error::Invalid(
            "Unsupported manifest or conflicting tool definitions",
        ));
    }
    let executable = dir.join(PROGRAM_FILE);
    let (lock, image) = open(&executable, PROGRAM_LIMIT)?;
    let mut hash = Sha256::new();
    hash.update((data.len() as u64).to_le_bytes());
    hash.update(&data);
    hash.update(&image);
    let mut fingerprint = String::with_capacity(64);
    for b in hash.finalize() {
        use std::fmt::Write;
        write!(&mut fingerprint, "{b:02x}").unwrap()
    }
    Ok(Contents {
        package: Package {
            manifest,
            fingerprint,
        },
        data,
        image,
        executable,
        lock,
    })
}
fn save(path: &Path, data: &[u8]) -> Result<()> {
    let mut out = File::create_new(path)?;
    out.write_all(data)?;
    out.sync_all()?;
    Ok(())
}
impl Review {
    pub fn read(path: PathBuf) -> Result<Self> {
        if path.file_name().is_none_or(|n| n != MANIFEST_FILE) {
            return Err(Error::Invalid("Select manifest.hnext inside the package"));
        }
        let source = path
            .parent()
            .ok_or(Error::Invalid("Missing package folder"))?
            .to_path_buf();
        let package = inspect(&source)?.package;
        Ok(Self { package, source })
    }
    /// Re-read both files after review. Publish only a complete immutable
    /// directory. Nothing from the selected folder is run during install.
    pub fn install(self, root: &Path) -> Result<Package> {
        let package = self.package;
        if !package.manifest.compatible() {
            return Err(Error::Invalid("This package targets a different SDK"));
        }
        let checked = inspect(&self.source)?;
        if checked.package != package {
            return Err(Error::Invalid("Package changed. Review it again."));
        }
        files::check_local(root)?;
        fs::create_dir_all(root)?;
        regular(root, true)?;
        let path = package.dir(root)?;
        if path.try_exists()? {
            if inspect(&path)?.package == package {
                return Ok(package);
            }
            return Err(Error::Invalid(
                "Installed files changed. Remove this copy first.",
            ));
        }
        let stage = tempfile::Builder::new()
            .prefix(".install-")
            .tempdir_in(root)?;
        save(&stage.path().join(MANIFEST_FILE), &checked.data)?;
        let binary = stage.path().join(PROGRAM_FILE);
        save(&binary, &checked.image)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(binary, fs::Permissions::from_mode(0o700))?;
        }
        if inspect(stage.path())?.package != package {
            return Err(Error::Invalid("Staged package changed"));
        }
        fs::rename(stage.path(), &path)?;
        Ok(package)
    }
}
impl Package {
    pub fn valid(&self) -> bool {
        self.manifest.valid()
            && self.fingerprint.len() == 64
            && self.fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
    }
    fn dir(&self, root: &Path) -> Result<PathBuf> {
        if !self.valid() {
            return Err(Error::Invalid("Invalid installed package"));
        }
        Ok(root.join(format!("pkg-{}", self.fingerprint)))
    }
    pub fn verify(&self, root: &Path) -> Result<(PathBuf, File)> {
        if !self.manifest.compatible() {
            return Err(Error::Invalid("Incompatible plugin SDK"));
        }
        regular(root, true)?;
        let checked = inspect(&self.dir(root)?)?;
        if &checked.package != self {
            return Err(Error::Invalid(
                "Installed files changed. Review the package again.",
            ));
        }
        Ok((checked.executable, checked.lock))
    }
    pub fn remove(&self, root: &Path) -> Result<()> {
        let path = self.dir(root)?;
        if !path.try_exists()? {
            return Ok(());
        }
        regular(root, true)?;
        regular(&path, true)?;
        for name in [PROGRAM_FILE, MANIFEST_FILE] {
            let p = path.join(name);
            if p.try_exists()? {
                regular(&p, false)?;
                fs::remove_file(p)?
            }
        }
        // Never recursively remove files added by the user or another program.
        fs::remove_dir(&path)?;
        Ok(())
    }
}
