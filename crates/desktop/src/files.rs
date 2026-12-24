//! Local file boundary. Never open a URL through a picker. Keep dialogs and
//! disk reads off the audio and window threads. No recent-file registration.
use h_call::store::{Error, Result};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Import,
    Export,
    Attachment,
    Package,
    #[cfg(feature = "media")]
    Media,
}

#[cfg(windows)]
pub fn choose(kind: Kind) -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let filter=match kind{
        Kind::Package=>"Native package manifest\0manifest.hnext\0\0",
        Kind::Import|Kind::Export=>"SillyTavern chat\0*.jsonl\0\0",
        #[cfg(feature="media")]
        Kind::Media=>"Local media or playlist\0*.mp4;*.m4v;*.mov;*.webm;*.mkv;*.avi;*.mpeg;*.mpg;*.y4m;*.wav;*.mp3;*.m4a;*.flac;*.aac;*.opus;*.ogg;*.m3u;*.m3u8\0\0",
        Kind::Attachment=>"Images and videos\0*.jpg;*.jpeg;*.png;*.gif;*.webp;*.mp4;*.webm;*.mov;*.avi;*.mpeg;*.mpg\0\0",
    }.encode_utf16().collect::<Vec<_>>();
    let ext = "jsonl\0".encode_utf16().collect::<Vec<_>>();
    let mut buffer = vec![0u16; 32768];
    let mut spec = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_DONTADDTORECENT
            | OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | OFN_NODEREFERENCELINKS
            | if kind == Kind::Export {
                0
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    // All pointers stay live and point into fixed buffers throughout this
    // synchronous call on the dedicated picker thread.
    let ok = if kind == Kind::Export {
        spec.lpstrDefExt = ext.as_ptr();
        unsafe { GetSaveFileNameW(&mut spec) }
    } else {
        unsafe { GetOpenFileNameW(&mut spec) }
    };
    if ok == 0 {
        return Err(if unsafe { CommDlgExtendedError() } == 0 {
            Error::Cancelled
        } else {
            Error::Invalid("File picker unavailable")
        });
    }
    let n = buffer
        .iter()
        .position(|&b| b == 0)
        .ok_or(Error::Invalid("Invalid file name"))?;
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&buffer[..n])))
}
#[cfg(not(windows))]
pub fn choose(_: Kind) -> Result<PathBuf> {
    Err(Error::Invalid("Drop a local file on the window"))
}

pub fn check_local(path: &Path) -> Result<()> {
    if !path.is_absolute() {
        return Err(Error::Invalid("Choose a local, absolute file path"));
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
            || path
                .components()
                .skip(1)
                .any(|p| p.as_os_str().to_string_lossy().contains(':'))
        {
            return Err(Error::Invalid("Choose a file on a local drive"));
        }
    }
    Ok(())
}
pub fn bytes(path: &Path, maximum: u64) -> Result<Vec<u8>> {
    check_local(path)?;
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > maximum {
        return Err(Error::Invalid(
            "File is empty, too large or not a regular file",
        ));
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    File::open(path)?.take(maximum + 1).read_to_end(&mut data)?;
    if data.len() as u64 > maximum {
        return Err(Error::Invalid("File too large"));
    }
    Ok(data)
}
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    check_local(path)?;
    let dir = path.parent().ok_or(Error::Invalid("Choose a folder"))?;
    let mut draft = tempfile::NamedTempFile::new_in(dir)?;
    draft.write_all(bytes)?;
    draft.as_file().sync_all()?;
    draft.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn attachment(path: &Path) -> Result<(String, Vec<u8>)> {
    let data = bytes(path, 16 * 1024 * 1024)?;
    let mime = match data.as_slice() {
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        d if d.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
        d if d.starts_with(b"GIF87a") || d.starts_with(b"GIF89a") => "image/gif",
        d if d.starts_with(b"RIFF") && d.get(8..12) == Some(b"WEBP") => "image/webp",
        d if d.starts_with(b"RIFF") && d.get(8..12) == Some(b"AVI ") => "video/avi",
        d if d.get(4..8) == Some(b"ftyp") && d.get(8..12) == Some(b"qt  ") => "video/mov",
        d if d.get(4..8) == Some(b"ftyp") && d.len() >= 12 => "video/mp4",
        [0x1a, 0x45, 0xdf, 0xa3, ..]
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("webm")) =>
        {
            "video/webm"
        }
        [0, 0, 1, 0xba, ..] | [0, 0, 1, 0xb3, ..] => "video/mpeg",
        _ => {
            return Err(Error::Invalid(
                "Choose a supported image or video under 16 MiB",
            ));
        }
    };
    Ok((mime.into(), data))
}
