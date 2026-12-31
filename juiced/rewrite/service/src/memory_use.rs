//! What each loaded model's processes hold in memory now, read from the kernel.

use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const REFRESH: Duration = Duration::from_secs(5);
const FIRST_WAIT: Duration = Duration::from_secs(1);
const NVIDIA_TIMEOUT: Duration = Duration::from_secs(1);
const MAXIMUM_ENTRIES: usize = 65_536;
const MAXIMUM_FILE_BYTES: u64 = 64 * 1024;

/// `total_bytes` is null when a part is unknown, such as NVIDIA memory inside a container whose
/// process IDs the driver doesn't share. NPU buffers can also be mapped into the process, so
/// they stay out of the total.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct MemoryUse {
    pub total_bytes: Option<u64>,
    pub process_bytes: u64,
    pub gpu_bytes: Option<u64>,
    pub gpu_shared_bytes: u64,
    pub npu_bytes: u64,
}

#[derive(Default)]
struct Drm {
    vram: u64,
    shared: u64,
    npu: u64,
}

fn read(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAXIMUM_FILE_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

fn process_ids(root: &Path) -> Vec<u32> {
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .take(MAXIMUM_ENTRIES)
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect()
}

/// The process group is the fifth field, after a command name that may hold spaces.
fn process_group(stat: &str) -> Option<u32> {
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(2)?
        .parse()
        .ok()
}

fn kibibytes(text: &str, key: &str) -> Option<u64> {
    let line = text.lines().find_map(|line| line.strip_prefix(key))?;
    let value: u64 = line
        .strip_prefix(':')?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    value.checked_mul(1024)
}

/// The proportional share counts a library or file mapped by several processes once.
fn process_bytes(directory: &Path) -> Option<u64> {
    read(&directory.join("smaps_rollup"))
        .and_then(|text| kibibytes(&text, "Pss"))
        .or_else(|| kibibytes(&read(&directory.join("status"))?, "VmRSS"))
}

fn drm_size(value: &str) -> Option<u64> {
    let mut fields = value.split_whitespace();
    let number: u64 = fields.next()?.parse().ok()?;
    number.checked_mul(match fields.next() {
        None => 1,
        Some("KiB") => 1024,
        Some("MiB") => 1024 * 1024,
        Some("GiB") => 1024 * 1024 * 1024,
        Some(_) => return None,
    })
}

/// One DRM client's memory by region, with a key that repeats for duplicated descriptors.
fn drm_client(fdinfo: &str) -> Option<((String, String), Drm)> {
    let mut fields = HashMap::new();
    for line in fdinfo.lines() {
        if let Some((key, value)) = line.split_once(':')
            && let Some(key) = key.strip_prefix("drm-")
        {
            fields.insert(key, value.trim());
        }
    }
    let client = fields.get("client-id")?;
    let device = fields.get("pdev").copied().unwrap_or_default();
    let mut regions: BTreeMap<&str, u64> = BTreeMap::new();
    for prefix in ["total-", "memory-", "resident-"] {
        for (key, value) in &fields {
            if let Some(region) = key.strip_prefix(prefix)
                && let Some(size) = drm_size(value)
            {
                regions.insert(region, size);
            }
        }
    }
    let npu = fields.get("driver").is_some_and(|driver| {
        ["amdxdna", "intel_vpu"]
            .iter()
            .any(|npu| driver.starts_with(npu))
    });
    let mut memory = Drm::default();
    for (region, size) in regions {
        let bucket = if npu {
            &mut memory.npu
        } else if region.starts_with("vram") {
            &mut memory.vram
        } else if ["gtt", "system", "stolen"]
            .iter()
            .any(|shared| region.starts_with(shared))
        {
            &mut memory.shared
        } else {
            continue;
        };
        *bucket = bucket.saturating_add(size);
    }
    Some(((device.to_owned(), (*client).to_owned()), memory))
}

struct Group {
    memory: MemoryUse,
    nvidia: BTreeSet<u32>,
}

fn measure_group(root: &Path, processes: &[u32]) -> Option<Group> {
    let mut memory = MemoryUse::default();
    let (mut clients, mut nvidia) = (BTreeSet::new(), BTreeSet::new());
    let mut vram = 0u64;
    let mut found = false;
    for pid in processes {
        let directory = root.join(pid.to_string());
        let Some(bytes) = process_bytes(&directory) else {
            continue;
        };
        found = true;
        memory.process_bytes = memory.process_bytes.saturating_add(bytes);
        for entry in std::fs::read_dir(directory.join("fd"))
            .into_iter()
            .flatten()
            .take(MAXIMUM_ENTRIES)
            .flatten()
        {
            let Ok(target) = std::fs::read_link(entry.path()) else {
                continue;
            };
            let target = target.to_string_lossy();
            if target.starts_with("/dev/nvidia") {
                nvidia.insert(*pid);
            }
            if !target.starts_with("/dev/dri/") && !target.starts_with("/dev/accel/") {
                continue;
            }
            if let Some((client, drm)) = read(&directory.join("fdinfo").join(entry.file_name()))
                .as_deref()
                .and_then(drm_client)
                && clients.insert(client)
            {
                vram = vram.saturating_add(drm.vram);
                memory.gpu_shared_bytes = memory.gpu_shared_bytes.saturating_add(drm.shared);
                memory.npu_bytes = memory.npu_bytes.saturating_add(drm.npu);
            }
        }
    }
    memory.gpu_bytes = Some(vram);
    found.then_some(Group { memory, nvidia })
}

fn measure(root: &Path, leaders: &[u32]) -> HashMap<u32, Group> {
    let mut groups: HashMap<u32, Vec<u32>> =
        leaders.iter().map(|leader| (*leader, Vec::new())).collect();
    for pid in process_ids(root) {
        if let Some(members) = read(&root.join(pid.to_string()).join("stat"))
            .as_deref()
            .and_then(process_group)
            .and_then(|group| groups.get_mut(&group))
        {
            members.push(pid);
        }
    }
    groups
        .into_iter()
        .filter_map(|(leader, members)| Some((leader, measure_group(root, &members)?)))
        .collect()
}

/// Bytes per process ID from `nvidia-smi --query-compute-apps=pid,used_memory`.
fn parse_nvidia(text: &str) -> HashMap<u32, u64> {
    let mut found: HashMap<u32, u64> = HashMap::new();
    for line in text.lines() {
        if let Some((pid, used)) = line.split_once(',')
            && let (Ok(pid), Ok(used)) = (pid.trim().parse(), used.trim().parse::<u64>())
        {
            let total = found.entry(pid).or_default();
            *total = total.saturating_add(used.saturating_mul(1024 * 1024));
        }
    }
    found
}

async fn nvidia_processes(program: &Path) -> HashMap<u32, u64> {
    let output = tokio::process::Command::new(program)
        .args([
            "--query-compute-apps=pid,used_memory",
            "--format=csv,noheader,nounits",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(NVIDIA_TIMEOUT, output).await {
        Ok(Ok(output)) if output.status.success() => {
            parse_nvidia(&String::from_utf8_lossy(&output.stdout))
        }
        _ => HashMap::new(),
    }
}

/// The memory free now on the NVIDIA GPUs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvidiaFree {
    pub largest_gpu: u64,
    pub all_gpus: u64,
}

pub async fn nvidia_free() -> Option<NvidiaFree> {
    let output = tokio::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=memory.total,memory.free",
            "--format=csv,noheader,nounits",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(NVIDIA_TIMEOUT, output)
        .await
        .ok()?
        .ok()?;
    parse_free(&String::from_utf8_lossy(&output.stdout))
}

fn parse_free(listing: &str) -> Option<NvidiaFree> {
    let gpus: Vec<(u64, u64)> = listing
        .lines()
        .filter_map(|line| {
            let (total, free) = line.split_once(',')?;
            Some((
                total.trim().parse::<u64>().ok()?,
                free.trim().parse::<u64>().ok()?.saturating_mul(1024 * 1024),
            ))
        })
        .collect();
    let (_, largest_gpu) = *gpus.iter().max_by_key(|(total, _)| *total)?;
    Some(NvidiaFree {
        largest_gpu,
        all_gpus: gpus.iter().map(|(_, free)| free).sum(),
    })
}

fn finish(group: Group, nvidia: &HashMap<u32, u64>) -> MemoryUse {
    let mut memory = group.memory;
    if !group.nvidia.is_empty() {
        let known: Vec<u64> = group
            .nvidia
            .iter()
            .filter_map(|pid| nvidia.get(pid).copied())
            .collect();
        memory.gpu_bytes = memory.gpu_bytes.filter(|_| !known.is_empty()).map(|bytes| {
            known
                .iter()
                .fold(bytes, |sum, used| sum.saturating_add(*used))
        });
    }
    memory.total_bytes = memory.gpu_bytes.map(|gpu| {
        gpu.saturating_add(memory.process_bytes)
            .saturating_add(memory.gpu_shared_bytes)
    });
    memory
}

#[derive(Default)]
struct Latest {
    measured: Option<Instant>,
    refreshing: bool,
    models: HashMap<u32, MemoryUse>,
}

struct Inner {
    root: PathBuf,
    nvidia_smi: PathBuf,
    latest: Mutex<Latest>,
    changed: tokio::sync::Notify,
}

/// Clients poll the model list, so readings come from a cache that a background task renews.
pub struct Meter {
    inner: Arc<Inner>,
}

impl Default for Meter {
    fn default() -> Self {
        Self::new("/proc".into(), "nvidia-smi".into())
    }
}

impl Meter {
    pub fn new(root: PathBuf, nvidia_smi: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                root,
                nvidia_smi,
                latest: Mutex::default(),
                changed: tokio::sync::Notify::new(),
            }),
        }
    }

    /// The latest reading for each process group leader. Waits briefly only when nothing was
    /// measured yet.
    pub async fn read(&self, leaders: Vec<u32>) -> HashMap<u32, MemoryUse> {
        if leaders.is_empty() {
            return HashMap::new();
        }
        let changed = self.inner.changed.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        let first = {
            let mut latest = self.lock();
            let stale = latest.measured.is_none_or(|at| at.elapsed() >= REFRESH)
                || leaders.iter().any(|pid| !latest.models.contains_key(pid));
            if stale && !latest.refreshing {
                latest.refreshing = true;
                tokio::spawn(refresh(self.inner.clone(), leaders.clone()));
            }
            latest.measured.is_none()
        };
        if first {
            let _ = tokio::time::timeout(FIRST_WAIT, changed).await;
        }
        let latest = self.lock();
        leaders
            .into_iter()
            .filter_map(|pid| Some((pid, *latest.models.get(&pid)?)))
            .collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Latest> {
        self.inner
            .latest
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

async fn refresh(inner: Arc<Inner>, leaders: Vec<u32>) {
    let root = inner.root.clone();
    let groups = tokio::task::spawn_blocking(move || measure(&root, &leaders))
        .await
        .unwrap_or_default();
    let nvidia = if groups.values().any(|group| !group.nvidia.is_empty()) {
        nvidia_processes(&inner.nvidia_smi).await
    } else {
        HashMap::new()
    };
    let models = groups
        .into_iter()
        .map(|(leader, group)| (leader, finish(group, &nvidia)))
        .collect();
    *inner
        .latest
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Latest {
        measured: Some(Instant::now()),
        refreshing: false,
        models,
    };
    inner.changed.notify_waiters();
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;
    const AMDGPU: &str = "pos:\t0\ndrm-driver:\tamdgpu\ndrm-client-id:\t7\ndrm-pdev:\t0000:c7:00.0\ndrm-total-cpu:\t900 KiB\ndrm-total-gtt:\t5000 MiB\ndrm-resident-gtt:\t4000 MiB\ndrm-resident-vram:\t30 MiB\ndrm-memory-vram:\t30 MiB\ndrm-memory-gtt:\t4000 MiB\ndrm-resident-doorbell:\t8 KiB\n";

    struct Proc(tempfile::TempDir);

    impl Proc {
        fn process(&self, pid: u32, group: u32, pss: u64) {
            let directory = self.0.path().join(pid.to_string());
            std::fs::create_dir_all(directory.join("fd")).unwrap();
            std::fs::create_dir_all(directory.join("fdinfo")).unwrap();
            std::fs::write(
                directory.join("stat"),
                format!("{pid} (a) b) S 1 {group} {group} 0"),
            )
            .unwrap();
            std::fs::write(
                directory.join("smaps_rollup"),
                format!(
                    "00-ff ---p 0 00:00 0 [rollup]\nRss:  9999999 kB\nPss:  {} kB\n",
                    pss * 1024
                ),
            )
            .unwrap();
        }
        fn descriptor(&self, pid: u32, fd: u32, target: &str, info: &str) {
            let directory = self.0.path().join(pid.to_string());
            std::os::unix::fs::symlink(target, directory.join("fd").join(fd.to_string())).unwrap();
            std::fs::write(directory.join("fdinfo").join(fd.to_string()), info).unwrap();
        }
    }

    #[test]
    fn free_memory_reads_the_largest_gpu_and_the_total() {
        assert_eq!(
            parse_free("8192, 8000\n16303, 13959\n"),
            Some(NvidiaFree {
                largest_gpu: 13959 * MIB,
                all_gpus: 21959 * MIB
            })
        );
        assert_eq!(parse_free("[N/A], [N/A]\n"), None);
    }

    #[test]
    fn a_model_counts_its_whole_group_and_each_gpu_client_once() {
        let root = Proc(tempfile::tempdir().unwrap());
        root.process(10, 10, 100);
        root.process(11, 10, 50);
        root.process(12, 12, 700);
        for (pid, fd) in [(10, 3), (10, 4), (11, 3)] {
            root.descriptor(pid, fd, "/dev/dri/renderD128", AMDGPU);
        }
        root.descriptor(
            10,
            5,
            "/dev/accel/accel0",
            "drm-driver:\tamdxdna_accel_driver\ndrm-client-id:\t8\ndrm-total-memory:\t64 MiB\n",
        );
        let mut groups = measure(root.0.path(), &[10, 99]);
        assert_eq!(groups.len(), 1);
        assert_eq!(
            finish(groups.remove(&10).unwrap(), &HashMap::new()),
            MemoryUse {
                total_bytes: Some(4180 * MIB),
                process_bytes: 150 * MIB,
                gpu_bytes: Some(30 * MIB),
                gpu_shared_bytes: 4000 * MIB,
                npu_bytes: 64 * MIB,
            }
        );
    }

    #[test]
    fn nvidia_memory_is_unknown_unless_the_driver_names_the_process() {
        let root = Proc(tempfile::tempdir().unwrap());
        root.process(10, 10, 100);
        root.descriptor(10, 3, "/dev/nvidia0", "pos:\t0\n");
        let group = || measure(root.0.path(), &[10]).remove(&10).unwrap();
        let hidden = finish(group(), &parse_nvidia("4321, 200\n10, [N/A]\n"));
        assert_eq!((hidden.gpu_bytes, hidden.total_bytes), (None, None));
        assert_eq!(hidden.process_bytes, 100 * MIB);
        let seen = finish(group(), &parse_nvidia("10, 2\n10, 1\n"));
        assert_eq!(seen.gpu_bytes, Some(3 * MIB));
        assert_eq!(seen.total_bytes, Some(3 * MIB + 100 * MIB));
    }

    #[tokio::test]
    async fn the_first_reading_is_waited_for_and_later_ones_come_from_the_cache() {
        let root = Proc(tempfile::tempdir().unwrap());
        root.process(10, 10, 100);
        let meter = Meter::new(root.0.path().to_owned(), "absent-nvidia-smi".into());
        assert_eq!(meter.read(vec![10]).await[&10].process_bytes, 100 * MIB);
        root.process(10, 10, 200);
        assert_eq!(meter.read(vec![10]).await[&10].process_bytes, 100 * MIB);
        assert!(meter.read(Vec::new()).await.is_empty());
    }
}
