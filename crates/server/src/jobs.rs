//! Download jobs: queueing, limits, progress and clean-up.

use crate::config::Config;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, watch};
use ytdl_core::engine::{self, CancellationToken, JobOptions, Toolchain};
use ytdl_core::protocol::{FileInfo, JobState};
use ytdl_core::{DownloadRequest, Error, ErrorKind};

pub struct Job {
    client: String,
    dir: PathBuf,
    cancel: CancellationToken,
    state: watch::Sender<JobState>,
    inner: Mutex<Activity>,
}

struct Activity {
    /// Last time anyone asked about the job.
    seen: Instant,
    finished: Option<Instant>,
    files: Vec<PathBuf>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Job {
    pub fn subscribe(&self) -> watch::Receiver<JobState> {
        self.touch();
        self.state.subscribe()
    }

    pub fn state(&self) -> JobState {
        self.touch();
        self.state.borrow().clone()
    }

    pub fn touch(&self) {
        lock(&self.inner).seen = Instant::now();
    }

    pub fn files(&self) -> Vec<PathBuf> {
        lock(&self.inner).files.clone()
    }

    fn watched(&self) -> bool {
        self.state.receiver_count() > 0
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub struct Jobs {
    config: Arc<Config>,
    map: Mutex<HashMap<String, Arc<Job>>>,
    slots: Arc<Semaphore>,
}

fn new_id() -> Result<String, Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| Error::new(ErrorKind::Other, "Couldn't start the job.").with_details(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The toolchain for one job: the self-updated engine if there is one.
pub fn toolchain(config: &Config) -> Toolchain {
    let mut tools = Toolchain::from_dir(&config.tools_dir);
    let managed = config.data_dir.join("engine").join(ytdl_core::updater::asset_name());
    if let Some(path) = &config.ytdlp {
        tools.ytdlp = path.clone();
    } else if config.auto_update && managed.is_file() {
        tools.ytdlp = managed;
    }
    tools.cache_dir = Some(config.data_dir.join("cache"));
    // yt-dlp writes back to its cookie file, and a mounted secret is read-only.
    if let Some(source) = &config.cookies {
        let copy = config.data_dir.join("cookies.txt");
        if copy.is_file() || std::fs::copy(source, &copy).is_ok() {
            tools.cookies = Some(copy);
        }
    }
    tools
}

impl Jobs {
    pub fn new(config: Arc<Config>) -> Arc<Self> {
        // Anything left from a previous run has no job to belong to.
        let _ = std::fs::remove_dir_all(config.data_dir.join("jobs"));
        let _ = std::fs::remove_file(config.data_dir.join("cookies.txt"));
        let _ = std::fs::create_dir_all(config.data_dir.join("jobs"));
        let slots = Arc::new(Semaphore::new(config.max_active));
        Arc::new(Self { config, map: Mutex::default(), slots })
    }

    pub fn get(&self, id: &str) -> Option<Arc<Job>> {
        lock(&self.map).get(id).cloned()
    }

    /// Cancels the job if it is running and discards its files.
    pub fn remove(&self, id: &str) -> bool {
        let job = lock(&self.map).remove(id);
        if let Some(job) = &job {
            job.cancel.cancel();
        }
        job.is_some()
    }

    pub fn cancel_all(&self) {
        for (_, job) in lock(&self.map).drain() {
            job.cancel.cancel();
        }
    }

    pub fn start(self: &Arc<Self>, request: DownloadRequest, client: String) -> Result<String, Error> {
        let id = new_id()?;
        let job = {
            let mut map = lock(&self.map);
            let unfinished = map.values().filter(|j| !j.state.borrow().is_final());
            let (mine, total) = unfinished.fold((0, 0), |(m, t), j| (m + usize::from(j.client == client), t + 1));
            let busy = |m: &str| Error::new(ErrorKind::Busy, m);
            if mine >= self.config.max_per_client {
                return Err(busy("You already have the maximum number of downloads running."));
            }
            if total >= self.config.max_active + self.config.max_queued {
                return Err(busy("The server is busy. Try again in a few minutes."));
            }
            let job = Arc::new(Job {
                client,
                dir: self.config.data_dir.join("jobs").join(&id),
                cancel: CancellationToken::new(),
                state: watch::Sender::new(JobState::Queued),
                inner: Mutex::new(Activity { seen: Instant::now(), finished: None, files: Vec::new() }),
            });
            map.insert(id.clone(), job.clone());
            job
        };
        let jobs = self.clone();
        tokio::spawn(async move { jobs.execute(job, request).await });
        Ok(id)
    }

    async fn execute(&self, job: Arc<Job>, request: DownloadRequest) {
        let slot = tokio::select! {
            slot = self.slots.clone().acquire_owned() => slot,
            () = job.cancel.cancelled() => return,
        };
        let Ok(_slot) = slot else { return };
        job.state.send_replace(JobState::Running { event: None });

        let tools = toolchain(&self.config);
        let mut options = JobOptions::new(job.dir.join("out"), job.dir.join("tmp"));
        options.youtube_only = self.config.youtube_only;
        options.max_playlist_items = Some(self.config.max_playlist_items);
        options.max_file_bytes = Some(self.config.max_file_bytes);
        options.skip_live = true;
        options.missing_pot = true;

        let state = job.state.clone();
        let result = engine::run(&tools, request, &options, &job.cancel, |event| {
            state.send_replace(JobState::Running { event: Some(event) });
        })
        .await;

        let finished = match result {
            Ok(outcome) => {
                let files = outcome
                    .files
                    .iter()
                    .map(|p| FileInfo {
                        name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                        size: std::fs::metadata(p).map_or(0, |m| m.len()),
                    })
                    .collect();
                lock(&job.inner).files = outcome.files;
                JobState::Done { files, failed: outcome.failed }
            }
            Err(error) => {
                if error.kind != ErrorKind::Cancelled {
                    tracing::warn!(kind = ?error.kind, details = %error.details, "job failed");
                }
                let _ = std::fs::remove_dir_all(&job.dir);
                JobState::Failed { error }
            }
        };
        lock(&job.inner).finished = Some(Instant::now());
        job.state.send_replace(finished);
    }

    /// Cancels abandoned jobs and forgets expired ones.
    pub fn sweep(&self) {
        let now = Instant::now();
        lock(&self.map).retain(|_, job| {
            let watched = job.watched();
            let mut activity = lock(&job.inner);
            if watched {
                activity.seen = now;
            }
            let keep = match activity.finished {
                Some(at) => now.duration_since(at) < self.config.keep_finished,
                None => now.duration_since(activity.seen) < self.config.abandon_after,
            };
            if !keep {
                job.cancel.cancel();
            }
            keep
        });
    }

    pub async fn sweep_forever(self: Arc<Self>) {
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        loop {
            tick.tick().await;
            self.sweep();
        }
    }
}
