//! Credentials held in memory, for a build without file access: the host keeps them between runs
//! and passes them in with `replicant_set_credentials`.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

pub use crate::credentials::Credentials;

static STORED: LazyLock<Mutex<HashMap<PathBuf, Credentials>>> = LazyLock::new(Default::default);

fn stored() -> MutexGuard<'static, HashMap<PathBuf, Credentials>> {
    STORED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn prepare(_dir: &Path) -> io::Result<()> {
    Ok(())
}

pub fn store(dir: &Path, creds: &Credentials) -> io::Result<()> {
    stored().insert(dir.to_path_buf(), creds.clone());
    Ok(())
}

pub fn load(dir: &Path) -> io::Result<Option<Credentials>> {
    Ok(stored().get(dir).cloned())
}

pub fn is_damaged(_error: &io::Error) -> bool {
    false
}

pub fn clear(dir: &Path) -> io::Result<()> {
    stored().remove(dir);
    Ok(())
}
