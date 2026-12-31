//! A per-user launcher and live viewer markers. Only sandbox ports are
//! published here. Shared viewers never advertise credentials or endpoints.
use std::{
    env, fs, io,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, symlink},
    path::{Path, PathBuf},
};

pub fn directory() -> Option<PathBuf> {
    let absolute = |key| {
        env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let root =
        absolute("XDG_DATA_HOME").or_else(|| absolute("HOME").map(|h| h.join(".local/share")))?;
    Some(root.join("latent-space"))
}

pub fn register() -> io::Result<()> {
    if let Some(dir) = directory() {
        publish(&dir, &env::current_exe()?)?;
    }
    Ok(())
}

fn private_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.uid() != fs::metadata("/proc/self")?.uid() || meta.mode() & 0o022 != 0
    {
        return Err(io::Error::other("Expected a private SDK directory"));
    }
    Ok(())
}

fn publish(dir: &Path, exe: &Path) -> io::Result<()> {
    private_dir(dir)?;
    let link = dir.join("sdk-v1");
    match fs::read_link(&link) {
        Ok(previous) if previous == exe => return Ok(()),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e), // Never replace a regular file.
    }
    // A move or update must not leave a gap for a concurrent controller.
    let staging = tempfile::tempdir_in(dir)?;
    let next = staging.path().join("next");
    symlink(exe, &next)?;
    fs::rename(next, link)
}

fn marker_dir() -> io::Result<PathBuf> {
    let root = directory().ok_or_else(|| io::Error::other("Missing home directory"))?;
    private_dir(&root)?;
    let dir = root.join("viewers-v1");
    private_dir(&dir)?;
    Ok(dir)
}

// Publish the complete, already locked marker atomically. A shared viewer
// writes only a zero, which prevents implicit targeting of another world.
fn announce(dir: &Path, port: Option<u16>) -> io::Result<fs::File> {
    let mut marker = tempfile::NamedTempFile::new_in(dir)?;
    marker.as_file().try_lock()?;
    marker.write_all(b"LSV1")?;
    marker.write_all(&port.unwrap_or_default().to_be_bytes())?;
    let name = format!("viewer-{:032x}", rand::random::<u128>());
    Ok(marker.persist_noclobber(dir.join(name))?)
}

pub fn advertise(port: Option<u16>) -> Option<fs::File> {
    let dir = marker_dir().ok()?;
    let file = announce(&dir, port).ok()?;
    // Reap old runs even when the user never invokes discovery.
    let _ = live_ports(&dir);
    Some(file)
}

fn live_ports(dir: &Path) -> io::Result<Vec<u16>> {
    let mut ports = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if !name
            .as_encoded_bytes()
            .strip_prefix(b"viewer-")
            .is_some_and(|id| id.len() == 32 && id.iter().all(u8::is_ascii_hexdigit))
        {
            continue;
        }
        if !entry.file_type()?.is_file() {
            return Err(io::Error::other("Invalid viewer marker"));
        }
        let mut file = match fs::File::open(entry.path()) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let mut bytes = [0; 6];
        file.read_exact(&mut bytes)?;
        if &bytes[..4] != b"LSV1" || file.metadata()?.len() != 6 {
            return Err(io::Error::other("Invalid viewer marker"));
        }
        // Shared locks keep concurrent lookups from seeing each other as
        // viewers. Only the original viewer ever takes an exclusive lock.
        match file.try_lock_shared() {
            Ok(()) => {
                let _ = fs::remove_file(entry.path());
            }
            Err(fs::TryLockError::WouldBlock) => {
                ports.push(u16::from_be_bytes([bytes[4], bytes[5]]));
            }
            Err(fs::TryLockError::Error(e)) => return Err(e),
        }
    }
    Ok(ports)
}

fn resolve(dir: &Path) -> io::Result<String> {
    match live_ports(dir)?.as_slice() {
        [] => Err(io::Error::other("Open the local sandbox viewer first")),
        [0] => Err(io::Error::other(
            "Shared viewer requires a private tool session",
        )),
        [port] => Ok(format!("ws://127.0.0.1:{port}/ws")),
        _ => Err(io::Error::other(
            "Multiple viewers open. Pass the sandbox URL explicitly",
        )),
    }
}

pub fn sandbox_url() -> io::Result<String> {
    resolve(&marker_dir()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_requires_one_live_sandbox() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path();
        assert!(resolve(dir).is_err());
        let first = announce(dir, Some(1100))?;
        assert_eq!(resolve(dir)?, "ws://127.0.0.1:1100/ws");
        let second = announce(dir, Some(2200))?;
        assert!(resolve(dir).is_err());
        drop(first);
        assert_eq!(resolve(dir)?, "ws://127.0.0.1:2200/ws");
        let shared = announce(dir, None)?;
        assert!(resolve(dir).is_err());
        drop(second);
        assert!(resolve(dir).is_err());
        drop(shared);
        assert!(resolve(dir).is_err());
        assert_eq!(fs::read_dir(dir)?.count(), 0);
        Ok(())
    }

    #[test]
    fn repeated_launch_move_and_collision() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("app");
        let link = dir.join("sdk-v1");
        let a = root.path().join("Steam Library/a");
        let b = root.path().join("another/b");
        publish(&dir, &a)?;
        publish(&dir, &a)?;
        assert_eq!(fs::read_link(&link)?, a);
        publish(&dir, &b)?;
        assert_eq!(fs::read_link(&link)?, b);
        fs::remove_file(&link)?;
        fs::write(&link, "user file")?;
        assert!(publish(&dir, &a).is_err());
        assert_eq!(fs::read_to_string(link)?, "user file");
        Ok(())
    }
}
