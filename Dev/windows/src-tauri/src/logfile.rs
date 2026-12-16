//! What selfEcho and the core log, in a file beside the device's data: a release build has no
//! console, and logging is the last resort of paths that could not show a problem.

use crate::clock::{self, LocalTime};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

/// Past this, the file is kept as `selfEcho.old.log` and a new one begins.
const KEEP_BYTES: u64 = 1_000_000;

struct FileLog(Mutex<File>);

/// Once, when the device's folder for data is known. Messages logged before are lost.
pub fn start(data_dir: &Path) -> Result<(), String> {
    let path = data_dir.join("selfEcho.log");
    let cannot = |e: std::io::Error| format!("Could not open the log {}: {e}", path.display());
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > KEEP_BYTES) {
        std::fs::rename(&path, data_dir.join("selfEcho.old.log")).map_err(cannot)?;
    }
    let file = OpenOptions::new().create(true).append(true).open(&path).map_err(cannot)?;
    log::set_boxed_logger(Box::new(FileLog(Mutex::new(file))))
        .map_err(|e| format!("Could not start the log: {e}"))?;
    log::set_max_level(log::LevelFilter::Info);
    Ok(())
}

impl log::Log for FileLog {
    /// Information from selfEcho itself; warnings only from the libraries it uses.
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        let ours = metadata.target().starts_with("selfecho");
        metadata.level() <= if ours { log::Level::Info } else { log::Level::Warn }
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let time = match clock::now_ms().and_then(clock::local) {
            Ok(LocalTime { year, month, day, hour, minute, second }) => {
                format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
            }
            Err(text) => text,
        };
        let line = format!("{time} {} {}: {}\n", record.level(), record.target(), record.args());
        if cfg!(debug_assertions) {
            eprint!("{line}");
        }
        // A log that cannot be written has nowhere left to say so.
        let _ = self.0.lock().expect("log file lock").write_all(line.as_bytes());
    }

    fn flush(&self) {
        let _ = self.0.lock().expect("log file lock").flush();
    }
}
