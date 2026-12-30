//! Desktop host. Tests and the scratch example use disposable profiles.
mod dictation;
mod editor;
mod eleven;
mod files;
mod host;
mod output;
mod picture;
#[cfg(feature = "media")]
use plugins::media as player;
mod plugins;
mod profile;
mod provider;
pub mod scratch;
mod secrets;
mod timing;
mod tools;
mod voice;
mod window;
pub use window::run;
pub use window::run_scratch;

#[cfg(all(test, windows))]
fn block_writes(path: &std::path::Path) -> h_call::store::Result<std::fs::File> {
    use std::fs;
    // Windows byte-range locks deny SQLite writes even in the same process.
    // The temporary profile owns this WAL and dropping the handle releases it.
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path.with_extension("sqlite-wal"))?;
    file.try_lock().unwrap();
    Ok(file)
}
