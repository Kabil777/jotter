//! Display updates (`update_display_data`, an inline animation's frames)
//! rendered ahead of the UI thread. Decoding, resizing and encoding a
//! terminal-wide frame takes 35 to 40 ms, which on the UI thread capped an
//! animation at 24 frames a second and held up every key meanwhile. Here a
//! few worker threads do that work; the UI thread applies an update once its
//! image is ready and finds it in the cache's `ready` slot (`Rendered`).
//!
//! An update that arrives while one for the same display still waits takes
//! its place, so a kernel faster than the workers has frames skipped, not
//! queued. Workers may finish out of order; a result older than the last one
//! applied for its display is dropped.

use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex},
};

use ratatui_image::picker::Picker;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use super::{block::InlineImage, cache::Fit};

/// Worker threads. Three reach about 60 frames a second for a terminal-wide
/// frame; more only produce frames the terminal has no time to show.
const WORKERS: usize = 3;

struct Job {
    seq: u64,
    display_id: String,
    output: Value,
    picker: Picker,
    width: u16,
}

/// An update whose image is ready (None: it has none, or no graphics).
pub struct Prepared {
    seq: u64,
    pub display_id: String,
    pub output: Value,
    image: Option<InlineImage>,
    width: u16,
    font: (u16, u16),
}

/// A prepared image waiting in the cache for the update it belongs to.
pub struct Ready {
    /// The output's `data`: the update it was made from.
    pub(super) data: Value,
    pub(super) width: u16,
    pub(super) font: (u16, u16),
    pub(super) image: InlineImage,
}

impl Prepared {
    /// The update, and its image for the cache's `ready` slot.
    pub fn into_parts(self) -> (String, Value, Option<Ready>) {
        let ready = self.image.map(|image| Ready {
            data: self.output["data"].clone(),
            width: self.width,
            font: self.font,
            image,
        });
        (self.display_id, self.output, ready)
    }
}

#[derive(Default)]
struct Queue {
    /// At most one job per display: the newest.
    waiting: Vec<Job>,
    /// Jobs taken whose results the UI thread has not acknowledged: bounds
    /// the finished images held when it is the slower side.
    taken: usize,
    closed: bool,
}

impl Queue {
    fn push(&mut self, job: Job) {
        self.waiting.retain(|j| j.display_id != job.display_id);
        self.waiting.push(job);
    }

    fn take(&mut self) -> Option<Job> {
        if self.waiting.is_empty() || self.taken >= WORKERS {
            return None;
        }
        self.taken += 1;
        Some(self.waiting.remove(0))
    }
}

pub struct Preparer {
    shared: Arc<(Mutex<Queue>, Condvar)>,
    seq: u64,
    /// Per display, the newest update applied.
    applied: HashMap<String, u64>,
}

impl Preparer {
    /// Start the workers; their results arrive on `results`.
    pub fn start(results: UnboundedSender<Prepared>) -> Self {
        let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        for _ in 0..WORKERS {
            let (shared, results) = (shared.clone(), results.clone());
            std::thread::spawn(move || {
                while let Some(job) = next(&shared) {
                    if results.send(prepare(job)).is_err() {
                        break;
                    }
                }
            });
        }
        Self { shared, seq: 0, applied: HashMap::new() }
    }

    /// Queue an update of `display_id`, in place of one still waiting.
    pub fn submit(&mut self, display_id: String, output: Value, picker: Picker, width: u16) {
        self.seq += 1;
        let job = Job { seq: self.seq, display_id, output, picker, width };
        if let Ok(mut queue) = self.shared.0.lock() {
            queue.push(job);
        }
        self.shared.1.notify_one();
    }

    /// A result has arrived. Whether to apply it: not when a newer update
    /// of its display already was.
    pub fn accept(&mut self, prepared: &Prepared) -> bool {
        if let Ok(mut queue) = self.shared.0.lock() {
            queue.taken = queue.taken.saturating_sub(1);
        }
        self.shared.1.notify_one();
        let last = self.applied.entry(prepared.display_id.clone()).or_default();
        let newer = prepared.seq > *last;
        *last = (*last).max(prepared.seq);
        newer
    }
}

impl Drop for Preparer {
    fn drop(&mut self) {
        if let Ok(mut queue) = self.shared.0.lock() {
            queue.closed = true;
        }
        self.shared.1.notify_all();
    }
}

/// Block until there is a job to take; None once the preparer is gone.
fn next(shared: &(Mutex<Queue>, Condvar)) -> Option<Job> {
    let mut queue = shared.0.lock().ok()?;
    loop {
        if queue.closed {
            return None;
        }
        if let Some(job) = queue.take() {
            return Some(job);
        }
        queue = shared.1.wait(queue).ok()?;
    }
}

fn prepare(job: Job) -> Prepared {
    let Job { seq, display_id, output, picker, width } = job;
    let image = Fit { picker: &picker, width }.output_image(&output, false);
    let font = picker.font_size();
    Prepared { seq, display_id, output, image, width, font: (font.width, font.height) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(seq: u64, display_id: &str) -> Job {
        #[allow(deprecated)] // the only headless constructor
        let picker = Picker::from_fontsize(ratatui_image::FontSize::new(8, 16));
        Job { seq, display_id: display_id.into(), output: Value::Null, picker, width: 80 }
    }

    #[test]
    fn a_newer_update_replaces_the_one_waiting() {
        let mut queue = Queue::default();
        queue.push(job(1, "a"));
        queue.push(job(2, "b"));
        queue.push(job(3, "a"));
        let seqs: Vec<u64> = std::iter::from_fn(|| queue.take()).map(|j| j.seq).collect();
        assert_eq!(seqs, [2, 3], "the first update of a was skipped");
    }

    #[test]
    fn no_more_jobs_are_taken_than_results_are_unacknowledged() {
        let mut queue = Queue::default();
        for (seq, id) in ["a", "b", "c", "d"].iter().enumerate() {
            queue.push(job(seq as u64, id));
        }
        assert_eq!(std::iter::from_fn(|| queue.take()).count(), WORKERS);
        queue.taken -= 1;
        assert!(queue.take().is_some());
    }

    #[test]
    fn a_result_older_than_the_last_applied_is_dropped() {
        let (results, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut preparer = Preparer::start(results);
        let (first, second, other) =
            (prepare(job(1, "a")), prepare(job(2, "a")), prepare(job(1, "b")));
        assert!(preparer.accept(&second));
        assert!(!preparer.accept(&first), "it finished after its successor");
        assert!(preparer.accept(&other), "each display counts on its own");
    }
}
