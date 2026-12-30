//! Persistent, bounded filesystem cache for space and room avatars.
//!
//! Stores fetched avatar bytes under the XDG cache directory
//! (`dirs::cache_dir()/fi.joonastuomi.Constellation/avatars/<user_hash>/`),
//! keyed by the SHA-256 hex digest of the `mxc://` URI.
//!
//! - All I/O runs asynchronously off the UI thread.
//! - Cache directories are created with `0o700` permissions and avatar files
//!   with `0o600` permissions on Unix.
//! - Writes are atomic (temp file + rename) so concurrent fetches never expose
//!   partial files.
//! - Entry count and total byte size are bounded with mtime-based LRU eviction.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

/// Default maximum number of cached avatar files per account.
pub const DEFAULT_MAX_ENTRIES: usize = 500;

/// Default maximum total size (bytes) of cached avatar files per account (50 MiB).
pub const DEFAULT_MAX_TOTAL_BYTES: u64 = 50 * 1024 * 1024;

/// Maximum size of a single avatar file eligible for disk caching (10 MiB).
pub const MAX_SINGLE_FILE_BYTES: usize = 10 * 1024 * 1024;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Default base directory for avatar caching under the XDG cache directory.
pub fn default_dir() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("fi.joonastuomi.Constellation").join("avatars"))
}

/// Deterministic 64-character lowercase SHA-256 hex digest of `input`.
pub fn hash_key(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Handle to a single account's on-disk avatar cache directory.
#[derive(Debug, Clone)]
pub struct AvatarDiskCache {
    dir: PathBuf,
    max_entries: usize,
    max_total_bytes: u64,
}

impl AvatarDiskCache {
    /// Create a cache scoped to `user_id` under `base_dir` with default limits.
    pub fn for_user(base_dir: &Path, user_id: &str) -> Self {
        Self::with_limits(
            base_dir.join(hash_key(user_id)),
            DEFAULT_MAX_ENTRIES,
            DEFAULT_MAX_TOTAL_BYTES,
        )
    }

    /// Create a cache rooted directly at `dir` with custom entry/byte limits.
    pub fn with_limits(dir: PathBuf, max_entries: usize, max_total_bytes: u64) -> Self {
        Self {
            dir,
            max_entries: max_entries.max(1),
            max_total_bytes: max_total_bytes.max(1),
        }
    }

    /// Root directory of this cache instance.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Compute the safe file path for an `mxc://` URI within this cache.
    pub fn path_for(&self, mxc_url: &str) -> PathBuf {
        self.dir.join(hash_key(mxc_url))
    }

    /// Read a cached avatar from disk asynchronously, returning `None` on a
    /// miss or I/O error. Updates the file's modification time on a hit so
    /// LRU eviction keeps recently used avatars.
    pub async fn get(&self, mxc_url: &str) -> Option<Vec<u8>> {
        if mxc_url.is_empty() {
            return None;
        }
        let path = self.path_for(mxc_url);
        let bytes = match tokio::fs::read(&path).await {
            Ok(data) if !data.is_empty() => data,
            _ => return None,
        };

        // Best-effort mtime touch for LRU ordering; never fail a cache hit if
        // the timestamp cannot be updated.
        let touch_path = path.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&touch_path) {
                let _ = file.set_modified(SystemTime::now());
            }
        })
        .await;

        Some(bytes)
    }

    /// Persist avatar bytes to disk atomically with `0o600` permissions (Unix)
    /// and enforce the configured entry and byte caps via mtime LRU eviction.
    pub async fn put(&self, mxc_url: &str, data: &[u8]) -> Result<(), String> {
        if mxc_url.is_empty() || data.is_empty() || data.len() > MAX_SINGLE_FILE_BYTES {
            return Ok(());
        }

        let dir = self.dir.clone();
        let final_path = self.path_for(mxc_url);
        let key = hash_key(mxc_url);
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = dir.join(format!(".tmp.{key}.{}.{seq}", std::process::id()));
        let bytes = data.to_vec();
        let max_entries = self.max_entries;
        let max_total_bytes = self.max_total_bytes;

        tokio::task::spawn_blocking(move || -> Result<(), String> {
            ensure_private_dir(&dir)?;
            write_private_file(&tmp_path, &bytes)?;
            if let Err(e) = std::fs::rename(&tmp_path, &final_path) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(format!("rename avatar cache file: {e}"));
            }
            evict_if_needed(&dir, max_entries, max_total_bytes);
            Ok(())
        })
        .await
        .map_err(|e| format!("avatar cache task join: {e}"))?
    }

    /// Remove this account's cached avatar directory from disk asynchronously.
    pub async fn clear(&self) {
        let dir = self.dir.clone();
        let _ = tokio::task::spawn_blocking(move || {
            clear_dir_sync(&dir);
        })
        .await;
    }
}

/// Synchronously remove a cache directory if it exists.
pub fn clear_dir_sync(dir: &Path) {
    if let Err(e) = std::fs::remove_dir_all(dir)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!("Failed to clear avatar cache {}: {e}", dir.display());
    }
}

fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("create avatar cache dir: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn write_private_file(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|e| format!("open avatar cache temp file: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    file.write_all(data)
        .map_err(|e| format!("write avatar cache temp file: {e}"))?;
    Ok(())
}

fn evict_if_needed(dir: &Path, max_entries: usize, max_total_bytes: u64) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };

    let mut entries: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;

    for entry in read_dir.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with(".tmp.") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let len = meta.len();
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(len);
        entries.push((entry.path(), len, modified));
    }

    if entries.len() <= max_entries && total_bytes <= max_total_bytes {
        return;
    }

    // Evict oldest-modified entries first (LRU).
    entries.sort_by_key(|(_, _, modified)| *modified);

    let mut remaining = entries.len();
    for (path, len, _) in entries {
        if remaining <= max_entries && total_bytes <= max_total_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            remaining = remaining.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn hash_key_is_deterministic_hex_and_path_safe() {
        let url = "mxc://matrix.org/../../etc/passwd?foo=bar";
        let h1 = hash_key(url);
        let h2 = hash_key(url);
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 64);
        assert!(
            h1.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert!(!h1.contains('/'));
        assert!(!h1.contains('.'));
    }

    #[tokio::test]
    async fn put_get_roundtrip_and_permissions() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = AvatarDiskCache::for_user(tmp.path(), "@alice:matrix.org");

        let url = "mxc://matrix.org/avatar123";
        assert!(cache.get(url).await.is_none());

        let payload = b"fake-png-bytes".to_vec();
        cache.put(url, &payload).await.unwrap();

        let loaded = cache.get(url).await.expect("cached avatar should be found");
        assert_eq!(loaded, payload);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_mode = std::fs::metadata(cache.path_for(url))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600);

            let dir_mode = std::fs::metadata(cache.dir()).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
        }
    }

    #[tokio::test]
    async fn accounts_are_isolated_and_clear_removes_files() {
        let tmp = tempfile::tempdir().unwrap();
        let alice = AvatarDiskCache::for_user(tmp.path(), "@alice:matrix.org");
        let bob = AvatarDiskCache::for_user(tmp.path(), "@bob:matrix.org");

        let url = "mxc://matrix.org/shared_id";
        alice.put(url, b"alice-bytes").await.unwrap();
        assert_eq!(
            alice.get(url).await.as_deref(),
            Some(b"alice-bytes".as_slice())
        );
        assert!(bob.get(url).await.is_none());

        alice.clear().await;
        assert!(alice.get(url).await.is_none());
        assert!(!alice.dir().exists());
    }

    #[tokio::test]
    async fn evicts_oldest_entries_by_count_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = AvatarDiskCache::with_limits(tmp.path().join("avatars"), 2, 1024 * 1024);

        cache.put("mxc://example.org/1", b"one").await.unwrap();
        // Set distinct mtimes so ordering is deterministic without sleeping.
        let p1 = cache.path_for("mxc://example.org/1");
        let t_old = SystemTime::now() - Duration::from_secs(60);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&p1)
            .unwrap()
            .set_modified(t_old)
            .unwrap();

        cache.put("mxc://example.org/2", b"two").await.unwrap();
        let p2 = cache.path_for("mxc://example.org/2");
        let t_mid = SystemTime::now() - Duration::from_secs(30);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&p2)
            .unwrap()
            .set_modified(t_mid)
            .unwrap();

        // Reading "1" refreshes its mtime so "2" becomes the LRU victim.
        assert_eq!(
            cache.get("mxc://example.org/1").await.as_deref(),
            Some(b"one".as_slice())
        );

        cache.put("mxc://example.org/3", b"three").await.unwrap();

        assert!(cache.get("mxc://example.org/1").await.is_some());
        assert!(cache.get("mxc://example.org/2").await.is_none());
        assert!(cache.get("mxc://example.org/3").await.is_some());
    }

    #[tokio::test]
    async fn evicts_oldest_entries_by_total_byte_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = AvatarDiskCache::with_limits(tmp.path().join("avatars"), 10, 10);

        cache.put("mxc://example.org/a", b"123456").await.unwrap();
        let pa = cache.path_for("mxc://example.org/a");
        std::fs::OpenOptions::new()
            .write(true)
            .open(&pa)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(60))
            .unwrap();

        // Adding 6 more bytes exceeds 10-byte cap, so "a" (oldest) is evicted.
        cache.put("mxc://example.org/b", b"abcdef").await.unwrap();

        assert!(cache.get("mxc://example.org/a").await.is_none());
        assert_eq!(
            cache.get("mxc://example.org/b").await.as_deref(),
            Some(b"abcdef".as_slice())
        );
    }

    #[tokio::test]
    async fn ignores_empty_inputs() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = AvatarDiskCache::with_limits(tmp.path().join("avatars"), 10, 1024);

        cache.put("", b"abc").await.unwrap();
        cache.put("mxc://example.org/empty", b"").await.unwrap();
        assert!(cache.get("").await.is_none());
        assert!(cache.get("mxc://example.org/empty").await.is_none());
    }
}
