// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own readers (docs/plugins/OWN_READER.md): programs the person registered for their own file
//! extensions. They speak the bridge protocol and run under the same process rules, but they are
//! not signed: the list lives in the settings folder only, the registered files are pinned by
//! their SHA-256, and only the interface starts them, after showing what will run.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use ddc_bridge_proto as proto;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::run::{self, Limits, RunOptions};
use super::BridgeError;

/// Longest run of one reader.
pub const TIME_LIMIT: Duration = Duration::from_secs(10 * 60);
/// Longest silence between two frames.
pub const IDLE_LIMIT: Duration = Duration::from_secs(120);
/// Largest output of one run.
pub const OUTPUT_LIMIT: u64 = 512 << 20;
const MOST_READERS: usize = 64;
const PINNED_FILE_LIMIT: u64 = 1 << 30;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pinned {
    pub path: PathBuf,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reader {
    pub program: Pinned,
    /// A script the program is given as its first argument.
    pub script: Option<Pinned>,
    /// Lower case, without dot.
    pub formats: Vec<String>,
}

impl Reader {
    pub fn reads(&self, ext: &str) -> bool {
        self.formats.iter().any(|f| f.eq_ignore_ascii_case(ext))
    }
}

/// `<settings folder>/own_readers.json`: never a project, never the bridges folder.
pub fn list_path() -> Option<PathBuf> {
    Some(super::config_dir()?.join("own_readers.json"))
}

/// The registered readers; a missing or unreadable list is empty.
pub fn load(list: &Path) -> Vec<Reader> {
    let Ok(text) = super::package::read_small(list, 256 * 1024) else {
        return vec![];
    };
    let mut all: Vec<Reader> = serde_json::from_slice(&text).unwrap_or_default();
    all.truncate(MOST_READERS);
    all
}

pub fn save(list: &Path, readers: &[Reader]) -> Result<(), String> {
    if readers.len() > MOST_READERS {
        return Err(format!("no more than {MOST_READERS} readers"));
    }
    if let Some(d) = list.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_vec_pretty(readers).map_err(|e| e.to_string())?;
    let tmp = list.with_extension("partial");
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, list))
        .map_err(|e| e.to_string())
}

fn network(path: &Path) -> bool {
    let s = path.as_os_str().to_string_lossy();
    s.starts_with("\\\\") && !s.starts_with("\\\\?\\")
        || s.starts_with("\\\\?\\UNC\\")
        || s.starts_with("//")
}

fn pin(path: &Path) -> Result<Pinned, String> {
    let shown = path.display();
    // a mapped drive resolves to the share behind it
    let resolved = std::fs::canonicalize(path).unwrap_or_default();
    if !path.is_absolute() || network(path) || network(&resolved) {
        return Err(format!(
            "{shown}: give the full path of a file on this computer"
        ));
    }
    let meta = std::fs::metadata(path).map_err(|e| format!("{shown}: {e}"))?;
    if !meta.is_file() || meta.len() > PINNED_FILE_LIMIT {
        return Err(format!("{shown}: not a program or script file"));
    }
    let mut file = std::fs::File::open(path).map_err(|e| format!("{shown}: {e}"))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("{shown}: {e}"))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(Pinned {
        path: path.to_path_buf(),
        sha256: hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    })
}

/// A reader as it will be stored. `taken` are the extensions the editor or another reader
/// already answers for.
pub fn register(
    program: &Path,
    script: Option<&Path>,
    formats: &str,
    taken: &[&str],
) -> Result<Reader, String> {
    // a batch file would go through a command shell
    let ext = program
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    if cfg!(windows) && ext.as_deref() != Some("exe") {
        return Err("the program must be an .exe file; give a script as the script".into());
    }
    let formats: Vec<String> = formats
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(|f| f.trim_start_matches('.').to_ascii_lowercase())
        .filter(|f| !f.is_empty())
        .collect();
    let plain = |f: &String| f.len() <= 16 && f.bytes().all(|b| b.is_ascii_alphanumeric());
    if formats.is_empty() || !formats.iter().all(plain) {
        return Err("name the file extensions, letters and digits only".into());
    }
    if let Some(f) = formats.iter().find(|f| taken.contains(&f.as_str())) {
        return Err(format!(
            ".{f} is already read by another reader or the editor"
        ));
    }
    Ok(Reader {
        program: pin(program)?,
        script: script.map(pin).transpose()?,
        formats,
    })
}

/// The registered files are still the ones the person added.
pub fn unchanged(reader: &Reader) -> Result<(), BridgeError> {
    for p in std::iter::once(&reader.program).chain(&reader.script) {
        if pin(&p.path).map_err(BridgeError::Untrusted)?.sha256 != p.sha256 {
            return Err(BridgeError::Untrusted(format!(
                "{} changed since it was added; run it again to review the change",
                p.path.display()
            )));
        }
    }
    Ok(())
}

/// The reader with the files as they are now, to be shown to the person before it is stored.
pub fn repin(reader: &Reader) -> Result<Reader, String> {
    Ok(Reader {
        program: pin(&reader.program.path)?,
        script: reader.script.as_ref().map(|s| pin(&s.path)).transpose()?,
        formats: reader.formats.clone(),
    })
}

/// The limits of one run.
pub fn options(cancel: Arc<AtomicBool>) -> RunOptions {
    let memory = super::limit::memory().map_or(4 << 30, |m| super::limit::child_limit(m.total));
    RunOptions {
        idle_timeout: IDLE_LIMIT,
        total_timeout: TIME_LIMIT,
        cancel: Some(cancel),
        limits: Limits {
            bytes: OUTPUT_LIMIT,
            elements: 1_000_000,
            vertices: 30_000_000,
        },
        memory_limit: Some(memory),
        own_group: true,
        ..RunOptions::default()
    }
}

/// Runs the reader on `input` and collects its frames; the model is not touched.
pub fn collect(
    reader: &Reader,
    input: &Path,
    mut o: RunOptions,
    progress: &mut dyn FnMut(&proto::Progress),
) -> Result<Vec<proto::Frame>, BridgeError> {
    unchanged(reader)?;
    if let Some(s) = &reader.script {
        o.lead_args = vec![s.path.clone().into_os_string()];
    }
    super::collect(&reader.program.path, input, &o, progress)
}
