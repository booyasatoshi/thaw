//! Bounded local controller-pack transactions. No executable code or network
//! fetches are accepted here; the MQTT connection already authenticates peers.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::visual_pack::{self, Pack};

pub const MAX_BYTES: usize = 1024 * 1024;
pub const CHUNK_BYTES: usize = 16 * 1024;
const MAX_INSTALLED: usize = 4;
const MAX_COMMAND: usize = CHUNK_BYTES * 4 / 3 + 1024;
const SESSION_TIMEOUT: Duration = Duration::from_secs(300);
const ROOT: &str = "/media/data/thaw-visual-packs";

struct Transfer {
    job: String,
    hash: String,
    size: usize,
    data: Vec<u8>,
    touched: Instant,
}

pub(super) struct Installer {
    root: PathBuf,
    installed: BTreeMap<String, Value>,
    active: Option<String>,
    transfer: Option<Transfer>,
    job: String,
    state: &'static str,
    error: Option<String>,
    fallback_error: Option<String>,
    committed_job: Option<String>,
}

impl Default for Installer {
    fn default() -> Self {
        Self::load(PathBuf::from(ROOT))
    }
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn read_pack(path: &Path) -> Result<Vec<u8>, String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES as u64 {
        return Err("pack file exceeds storage limits".into());
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

fn descriptor(bytes: &[u8], hash: &str) -> Value {
    // Called only after Pack::parse has validated the complete document.
    let value: Value = serde_json::from_slice(bytes).unwrap_or_default();
    json!({"id":value["id"],"name":value["name"],"version":value["version"],"sha256":hash,"bytes":bytes.len()})
}

impl Installer {
    fn load(root: PathBuf) -> Self {
        let mut this = Self {
            root,
            installed: BTreeMap::new(),
            active: None,
            transfer: None,
            job: String::new(),
            state: "idle",
            error: None,
            fallback_error: None,
            committed_job: None,
        };
        let kept = std::fs::read_to_string(this.root.join("active")).unwrap_or_default();
        // The active pack is checked first, so excess orphan files cannot
        // displace the last durable activation after a power interruption.
        let mut hashes = Vec::new();
        if valid_hash(kept.trim()) {
            hashes.push(kept.trim().to_owned());
        }
        if let Ok(entries) = std::fs::read_dir(&this.root) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if let Some(hash) = name.to_str().and_then(|n| n.strip_suffix(".json")).filter(|h| valid_hash(h)) {
                    if !hashes.iter().any(|h| h == hash) && hashes.len() < MAX_INSTALLED {
                        hashes.push(hash.to_owned());
                    }
                }
            }
        }
        for hash in hashes {
            let loaded = (|| {
                let bytes = read_pack(&this.path(&hash))?;
                if digest(&bytes) != hash {
                    return Err("stored pack integrity check failed".to_owned());
                }
                let pack = Pack::parse(&bytes)?;
                this.installed.insert(hash.clone(), descriptor(&bytes, &hash));
                if kept.trim() == hash {
                    visual_pack::set_active(Some(Arc::new(pack)));
                    this.active = Some(hash.clone());
                    this.state = "active";
                }
                Ok::<_, String>(())
            })();
            if let Err(error) = loaded {
                crate::logf!("visual pack: {error}");
                if kept.trim() == hash {
                    this.fallback_error = Some(error);
                    this.state = "error";
                }
            }
        }
        if !kept.trim().is_empty() && this.active.is_none() && this.fallback_error.is_none() {
            this.state = "error";
            this.fallback_error = Some("active pack is missing; using built-in renderer".into());
        }
        // A cut between writing a blob and its active pointer can leave one
        // orphan. Clean only hash-named files belonging to this store.
        if let Ok(entries) = std::fs::read_dir(&this.root) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let orphan = name
                    .strip_suffix(".json")
                    .is_some_and(|hash| valid_hash(hash) && !this.installed.contains_key(hash));
                let partial = name.strip_suffix(".json.partial").is_some_and(valid_hash);
                if orphan || partial {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        this
    }

    fn path(&self, hash: &str) -> PathBuf {
        self.root.join(format!("{hash}.json"))
    }

    pub(super) fn status(&self) -> Value {
        json!({
            "api":1,"job":self.job,"state":self.state,"error":self.error,
            "fallback_error":self.fallback_error,
            "active":self.active.as_ref().and_then(|hash| self.installed.get(hash)),
            "installed":self.installed.values().collect::<Vec<_>>(),
            "offset":self.transfer.as_ref().map_or(0, |t| t.data.len()),
            "sha256":self.transfer.as_ref().map(|t| &t.hash),
            "bytes":self.transfer.as_ref().map(|t| t.size),
        })
    }

    pub(super) fn request(&mut self, bytes: &[u8]) -> Value {
        if self.transfer.as_ref().is_some_and(|t| t.touched.elapsed() > SESSION_TIMEOUT) {
            self.transfer = None;
        }
        let result = (|| {
            if bytes.len() > MAX_COMMAND {
                return Err("visual pack command too large".into());
            }
            let request: Value = serde_json::from_slice(bytes).map_err(|e| format!("invalid pack command: {e}"))?;
            let job = request["job"].as_str().unwrap_or_default();
            if job.len() > 96 || !job.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) {
                return Err("invalid pack job".into());
            }
            self.job = job.to_owned();
            self.apply(&request)
        })();
        match result {
            Ok(()) => self.error = None,
            Err(error) => {
                self.error = Some(error);
                self.state = "error";
            }
        }
        self.status()
    }

    fn apply(&mut self, request: &Value) -> Result<(), String> {
        match request["op"].as_str().unwrap_or_default() {
            "status" => {
                self.state = if self.transfer.is_some() {
                    "receiving"
                } else if self.active.is_some() {
                    "active"
                } else {
                    "idle"
                };
            }
            "begin" => {
                let hash = request["sha256"].as_str().filter(|h| valid_hash(h)).ok_or("invalid SHA-256")?;
                let size =
                    request["bytes"].as_u64().filter(|n| *n > 0 && *n <= MAX_BYTES as u64).ok_or("invalid pack size")?
                        as usize;
                if self.job.is_empty() {
                    return Err("a transfer requires a job".into());
                }
                if let Some(transfer) = &mut self.transfer {
                    if transfer.job == self.job && transfer.hash == hash && transfer.size == size {
                        transfer.touched = Instant::now();
                        self.state = "receiving";
                        return Ok(());
                    }
                }
                self.transfer = Some(Transfer {
                    job: self.job.clone(),
                    hash: hash.into(),
                    size,
                    data: Vec::with_capacity(size),
                    touched: Instant::now(),
                });
                self.state = "receiving";
            }
            "chunk" => {
                let transfer = self.transfer.as_mut().ok_or("no transfer; begin again")?;
                if transfer.job != self.job {
                    return Err("pack job does not match transfer".into());
                }
                let offset =
                    request["offset"].as_u64().filter(|n| *n <= MAX_BYTES as u64).ok_or("invalid chunk offset")?
                        as usize;
                let data = base64::prelude::BASE64_STANDARD
                    .decode(request["data"].as_str().ok_or("missing chunk data")?)
                    .map_err(|_| "invalid chunk base64")?;
                if data.is_empty() || data.len() > CHUNK_BYTES || offset + data.len() > transfer.size {
                    return Err("chunk exceeds transfer limits".into());
                }
                if offset == transfer.data.len() {
                    transfer.data.extend_from_slice(&data);
                } else if transfer.data.get(offset..offset + data.len()) != Some(data.as_slice()) {
                    return Err("chunk offset or duplicate data mismatch".into());
                }
                transfer.touched = Instant::now();
                self.state = "receiving";
            }
            "commit" => {
                // QoS 1 may repeat a commit after its acknowledgement was lost.
                if self.transfer.is_none() && self.committed_job.as_ref() == Some(&self.job) {
                    return Ok(());
                }
                let transfer = self.transfer.as_ref().ok_or("no transfer; begin again")?;
                if transfer.job != self.job || transfer.data.len() != transfer.size {
                    return Err("incomplete or mismatched pack transfer".into());
                }
                if digest(&transfer.data) != transfer.hash {
                    return Err("pack SHA-256 mismatch".into());
                }
                let pack = Pack::parse(&transfer.data)?;
                let hash = transfer.hash.clone();
                let metadata = descriptor(&transfer.data, &hash);
                std::fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
                // Reserve one slot before writing a new pack; never evict the
                // current pack while a replacement is being validated.
                if !self.installed.contains_key(&hash) && self.installed.len() >= MAX_INSTALLED {
                    let victim = self
                        .installed
                        .keys()
                        .find(|key| Some(*key) != self.active.as_ref())
                        .cloned()
                        .ok_or("pack storage is full")?;
                    std::fs::remove_file(self.path(&victim)).map_err(|e| e.to_string())?;
                    self.installed.remove(&victim);
                }
                if let Err(error) = crate::system::durable::replace(&self.path(&hash), &transfer.data, 0o600) {
                    let _ = std::fs::remove_file(self.root.join(format!("{hash}.json.partial")));
                    // rename may have succeeded before a directory fsync
                    // failed. Do not accumulate untracked blobs on retries.
                    if !self.installed.contains_key(&hash) && self.active.as_ref() != Some(&hash) {
                        let _ = std::fs::remove_file(self.path(&hash));
                    }
                    return Err(error.to_string());
                }
                self.installed.insert(hash.clone(), metadata);
                if request["activate"].as_bool().unwrap_or(false) {
                    self.activate(&hash, pack)?;
                } else {
                    self.state = "installed";
                }
                self.transfer = None;
                self.committed_job = Some(self.job.clone());
            }
            "activate" => {
                let hash = request["sha256"].as_str().filter(|h| valid_hash(h)).ok_or("invalid SHA-256")?;
                if !self.installed.contains_key(hash) {
                    return Err("pack is not installed".into());
                }
                let bytes = read_pack(&self.path(hash))?;
                if digest(&bytes) != hash {
                    return Err("installed pack integrity check failed".into());
                }
                self.activate(hash, Pack::parse(&bytes)?)?;
            }
            "reset" => self.reset()?,
            _ => return Err("unknown pack operation".into()),
        }
        Ok(())
    }

    fn activate(&mut self, hash: &str, pack: Pack) -> Result<(), String> {
        crate::system::durable::replace(&self.root.join("active"), hash.as_bytes(), 0o600)
            .map_err(|e| e.to_string())?;
        visual_pack::set_active(Some(Arc::new(pack)));
        self.active = Some(hash.to_owned());
        self.fallback_error = None;
        self.state = "active";
        Ok(())
    }

    pub(super) fn reset(&mut self) -> Result<(), String> {
        if self.active.is_some() || self.root.join("active").exists() {
            crate::system::durable::replace(&self.root.join("active"), b"", 0o600).map_err(|e| e.to_string())?;
        }
        visual_pack::set_active(None);
        self.active = None;
        self.transfer = None;
        self.state = "idle";
        self.error = None;
        self.fallback_error = None;
        Ok(())
    }
}
