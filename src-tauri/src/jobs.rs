use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::Result;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

const LOG_FLUSH_MS: u64 = 40;
const MAX_BATCH_LINES: usize = 512;

#[derive(Clone)]
enum Sink {
    App(AppHandle),
    #[cfg(test)]
    Console,
    Terminal,
}

#[derive(Clone)]
pub struct Log {
    sink: Sink,
    job: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
struct BatchLine {
    stream: String,
    text: String,
}

#[derive(Serialize, Clone)]
struct LogBatch {
    job: String,
    lines: Vec<BatchLine>,
}

#[derive(Default)]
struct LogBuffer {
    pending: HashMap<String, Vec<BatchLine>>,
    scheduled: bool,
}

impl LogBuffer {
    fn push(&mut self, job: &str, stream: &str, text: &str) -> Option<Vec<BatchLine>> {
        let entry = self.pending.entry(job.to_string()).or_default();
        entry.push(BatchLine { stream: stream.to_string(), text: text.to_string() });
        if entry.len() >= MAX_BATCH_LINES {
            self.pending.remove(job)
        } else {
            None
        }
    }

    fn take_job(&mut self, job: &str) -> Option<Vec<BatchLine>> {
        self.pending.remove(job).filter(|lines| !lines.is_empty())
    }

    fn drop_job(&mut self, job: &str) {
        self.pending.remove(job);
    }

    fn take_all(&mut self) -> Vec<(String, Vec<BatchLine>)> {
        self.scheduled = false;
        std::mem::take(&mut self.pending).into_iter().filter(|(_, lines)| !lines.is_empty()).collect()
    }
}

fn log_buffer() -> &'static Mutex<LogBuffer> {
    static BUFFER: OnceLock<Mutex<LogBuffer>> = OnceLock::new();
    BUFFER.get_or_init(Default::default)
}

fn emit_batch(app: &AppHandle, job: String, lines: Vec<BatchLine>) {
    let _ = app.emit("job-log-batch", LogBatch { job, lines });
}

fn flush_job(app: &AppHandle, job: &str) {
    let lines = log_buffer().lock().unwrap().take_job(job);
    if let Some(lines) = lines {
        emit_batch(app, job.to_string(), lines);
    }
}

fn flush_all(app: &AppHandle) {
    let batches = log_buffer().lock().unwrap().take_all();
    for (job, lines) in batches {
        emit_batch(app, job, lines);
    }
}

#[derive(Serialize, Clone)]
struct JobItem<'a> {
    job: &'a str,
    id: u64,
    state: &'a str,
}

#[derive(Serialize, Clone)]
pub struct JobState {
    pub job: String,
    pub state: &'static str,
    pub message: Option<String>,
}

impl Log {
    pub fn new(app: &AppHandle, job: &str) -> Self {
        Self { sink: Sink::App(app.clone()), job: job.to_string() }
    }

    #[cfg(test)]
    pub fn console(job: &str) -> Self {
        Self { sink: Sink::Console, job: job.to_string() }
    }

    pub fn terminal() -> Self {
        Self { sink: Sink::Terminal, job: String::new() }
    }

    pub fn info(&self, text: impl AsRef<str>) {
        self.stream("info", text.as_ref());
    }

    pub fn stream(&self, stream: &str, text: &str) {
        match &self.sink {
            Sink::App(app) => {
                let mut schedule = false;
                let immediate = {
                    let mut buf = log_buffer().lock().unwrap();
                    let batch = buf.push(&self.job, stream, text);
                    if batch.is_none() && !buf.scheduled {
                        buf.scheduled = true;
                        schedule = true;
                    }
                    batch
                };
                if let Some(lines) = immediate {
                    emit_batch(app, self.job.clone(), lines);
                } else if schedule {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(LOG_FLUSH_MS)).await;
                        flush_all(&app);
                    });
                }
            }
            #[cfg(test)]
            Sink::Console => println!("[{}/{stream}] {text}", self.job),
            Sink::Terminal if stream == "err" => eprintln!("{text}"),
            Sink::Terminal => println!("{text}"),
        }
    }

    // Reports one queued item's progress, so the UI knows when it can no longer be cancelled.
    fn item(&self, id: u64, state: &str) {
        if let Sink::App(app) = &self.sink {
            let _ = app.emit("job-item", JobItem { job: &self.job, id, state });
        }
    }

    pub fn state(&self, state: &'static str, message: Option<String>) {
        if let Sink::App(app) = &self.sink {
            if state == "running" {
                log_buffer().lock().unwrap().drop_job(&self.job);
            } else {
                flush_job(app, &self.job);
            }
            let _ = app.emit("job-state", JobState { job: self.job.clone(), state, message });
        }
    }
}

#[derive(Default, Clone)]
pub struct Jobs {
    running: Arc<Mutex<HashSet<String>>>,
}

pub struct JobQueue<T> {
    items: VecDeque<(u64, T)>,
    draining: bool,
    next_id: u64,
}

impl<T> Default for JobQueue<T> {
    fn default() -> Self {
        Self { items: VecDeque::new(), draining: false, next_id: 0 }
    }
}

impl<T> JobQueue<T> {
    // Only items that haven't started yet can be cancelled.
    pub fn cancel(&mut self, id: u64) -> bool {
        let Some(index) = self.items.iter().position(|(queued, _)| *queued == id) else { return false };
        self.items.remove(index);
        true
    }
}

impl Jobs {
    pub fn running(&self) -> Vec<String> {
        self.running.lock().unwrap().iter().cloned().collect()
    }

    pub fn start<F, Fut>(&self, app: &AppHandle, job: &str, work: F) -> Result<(), String>
    where
        F: FnOnce(Log) -> Fut + Send + 'static,
        Fut: Future<Output = Result<String>> + Send + 'static,
    {
        if !self.running.lock().unwrap().insert(job.to_string()) {
            return Err(format!("{job} is already running"));
        }
        let log = Log::new(app, job);
        let running = self.running.clone();
        let name = job.to_string();
        tauri::async_runtime::spawn(async move {
            log.state("running", None);
            let result = work(log.clone()).await;
            running.lock().unwrap().remove(&name);
            match result {
                Ok(message) => log.state("done", Some(message)),
                Err(error) => {
                    log.stream("err", &format!("{error:#}"));
                    log.state("failed", Some(format!("{error:#}")));
                }
            }
        });
        Ok(())
    }

    // Work you add while a queued job runs joins that run. We end the run while holding the queue's
    // lock, after its final state goes out, so an item added at that moment starts a fresh run
    // instead of waiting in a queue nothing drains. Pass the returned id to JobQueue::cancel.
    pub fn enqueue<T, F, Fut>(&self, app: &AppHandle, job: &str, queue: &Arc<Mutex<JobQueue<T>>>, item: T, work: F) -> Result<u64, String>
    where
        T: Send + 'static,
        F: Fn(T, Log) -> Fut + Send + 'static,
        Fut: Future<Output = Result<String>> + Send + 'static,
    {
        let mut pending = queue.lock().unwrap();
        let id = pending.next_id;
        if pending.draining {
            pending.next_id += 1;
            pending.items.push_back((id, item));
            return Ok(id);
        }
        if !self.running.lock().unwrap().insert(job.to_string()) {
            return Err(format!("{job} is already running"));
        }
        pending.next_id += 1;
        pending.items.push_back((id, item));
        pending.draining = true;
        drop(pending);
        let log = Log::new(app, job);
        let running = self.running.clone();
        let name = job.to_string();
        let queue = queue.clone();
        tauri::async_runtime::spawn(async move {
            log.state("running", None);
            let mut messages = Vec::new();
            let mut failures = Vec::new();
            loop {
                let (id, item) = {
                    let mut pending = queue.lock().unwrap();
                    match pending.items.pop_front() {
                        Some((id, item)) => {
                            log.item(id, "started");
                            (id, item)
                        }
                        None => {
                            pending.draining = false;
                            if failures.is_empty() {
                                log.state("done", Some(messages.join(" ")));
                            } else {
                                // The changes that worked are still on disk, so we report them too.
                                log.state("failed", Some(failures.into_iter().chain(messages).collect::<Vec<_>>().join(" ")));
                            }
                            running.lock().unwrap().remove(&name);
                            break;
                        }
                    }
                };
                match work(item, log.clone()).await {
                    Ok(message) => {
                        log.item(id, "finished");
                        if !message.is_empty() {
                            log.info(&message);
                            messages.push(message);
                        }
                    }
                    Err(error) => {
                        log.item(id, "failed");
                        let error = format!("{error:#}");
                        log.stream("err", &error);
                        failures.push(error);
                    }
                }
            }
        });
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_a_queued_item_drops_only_that_item() {
        let mut queue = JobQueue::default();
        queue.items.extend([(0, "a"), (1, "b")]);
        assert!(queue.cancel(0));
        assert!(!queue.cancel(5));
        assert_eq!(queue.items.iter().map(|(_, item)| *item).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn log_buffer_batches_and_flushes_by_job_or_limit() {
        let mut buf = LogBuffer::default();
        assert_eq!(buf.push("probe", "info", "starting"), None);
        assert_eq!(buf.push("probe", "out", "line 1"), None);
        assert_eq!(buf.push("server", "out", "other"), None);

        let probe = buf.take_job("probe").unwrap();
        assert_eq!(
            probe,
            vec![
                BatchLine { stream: "info".into(), text: "starting".into() },
                BatchLine { stream: "out".into(), text: "line 1".into() },
            ]
        );
        assert_eq!(buf.take_job("probe"), None);

        buf.scheduled = true;
        let all = buf.take_all();
        assert!(!buf.scheduled);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].0, "server");

        for i in 0..(MAX_BATCH_LINES - 1) {
            assert_eq!(buf.push("burst", "out", &i.to_string()), None);
        }
        let flushed = buf.push("burst", "out", "last").unwrap();
        assert_eq!(flushed.len(), MAX_BATCH_LINES);
        assert_eq!(buf.take_job("burst"), None);

        buf.push("probe", "out", "stale");
        buf.drop_job("probe");
        assert_eq!(buf.take_job("probe"), None);
    }
}
