//! Calls that go on while the assistant does something else.

use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::lume::{Call, lock};

/// Those that ended and nobody asked about. The oldest are forgotten.
const KEPT: usize = 20;
/// Going on at the same time.
const MOST: usize = 8;

struct Job {
    number: u64,
    about: String,
    since: Instant,
    call: Arc<Call>,
    /// What it answered, once it ended.
    result: Option<Value>,
}

#[derive(Default)]
struct List {
    jobs: Vec<Job>,
    last: u64,
}

#[derive(Default)]
pub struct Jobs {
    list: Mutex<List>,
    ended: Condvar,
}

impl Jobs {
    pub fn start(&self, about: String, call: Arc<Call>) -> Result<u64, String> {
        let mut list = lock(&self.list);
        let going = list.jobs.iter().filter(|job| job.result.is_none()).count();
        if going >= MOST {
            return Err(format!(
                "{MOST} jobs are going on: wait for one or cancel it."
            ));
        }
        list.last += 1;
        let number = list.last;
        list.jobs.push(Job {
            number,
            about,
            since: Instant::now(),
            call,
            result: None,
        });
        Ok(number)
    }

    pub fn end(&self, number: u64, result: Value) {
        let mut list = lock(&self.list);
        if let Some(job) = list.jobs.iter_mut().find(|job| job.number == number) {
            job.result = Some(result);
        }
        let ended = list.jobs.iter().filter(|job| job.result.is_some()).count();
        if ended > KEPT
            && let Some(oldest) = list.jobs.iter().position(|job| job.result.is_some())
        {
            list.jobs.remove(oldest);
        }
        self.ended.notify_all();
    }

    pub fn told(&self) -> String {
        let list = lock(&self.list);
        let lines: Vec<String> = list
            .jobs
            .iter()
            .map(|job| {
                let state = if job.result.is_some() {
                    "ended: wait gives its answer"
                } else {
                    "going on"
                };
                let seconds = job.since.elapsed().as_secs();
                format!(
                    "{}. {} ({state}, started {seconds} s ago)",
                    job.number, job.about
                )
            })
            .collect();
        if lines.is_empty() {
            "No jobs.".into()
        } else {
            lines.join("\n")
        }
    }

    pub fn call(&self, number: u64) -> Option<Arc<Call>> {
        let list = lock(&self.list);
        let job = list.jobs.iter().find(|job| job.number == number)?;
        Some(job.call.clone())
    }

    /// The answer of a job, or of the first that ends, told only once. Nothing
    /// if the time ends before, or if `waiting` is cancelled.
    pub fn wait(
        &self,
        number: Option<u64>,
        time: Duration,
        waiting: &Call,
    ) -> Result<Option<(u64, String, Value)>, String> {
        let end = Instant::now() + time;
        let mut list = lock(&self.list);
        loop {
            let wanted = |job: &Job| number.is_none_or(|number| job.number == number);
            if !list.jobs.iter().any(wanted) {
                return Err("There is no such job.".into());
            }
            let ended = |job: &Job| wanted(job) && job.result.is_some();
            if let Some(at) = list.jobs.iter().position(ended) {
                let job = list.jobs.remove(at);
                let result = job.result.unwrap_or_else(|| json!({}));
                return Ok(Some((job.number, job.about, result)));
            }
            let now = Instant::now();
            if now >= end || waiting.cancelled() {
                return Ok(None);
            }
            let part = (end - now).min(Duration::from_millis(200));
            list = self
                .ended
                .wait_timeout(list, part)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_is_waited_for_and_told_once() {
        let jobs = Arc::new(Jobs::default());
        let me = Call::default();
        let short = Duration::from_millis(10);
        assert!(jobs.wait(None, short, &me).is_err());
        let first = jobs.start("run".into(), Arc::default()).unwrap();
        let second = jobs.start("wait".into(), Arc::default()).unwrap();
        assert!(jobs.wait(None, short, &me).unwrap().is_none());
        let theirs = jobs.clone();
        std::thread::spawn(move || theirs.end(second, json!("over")));
        let (number, about, result) = jobs
            .wait(None, Duration::from_secs(5), &me)
            .unwrap()
            .unwrap();
        assert_eq!((number, about.as_str()), (second, "wait"));
        assert_eq!(result, "over");
        assert!(jobs.wait(Some(second), short, &me).is_err());
        assert!(jobs.told().contains("1. run (going on"));
        assert!(jobs.call(first).is_some() && jobs.call(9).is_none());
        for _ in 1..MOST {
            jobs.start("run".into(), Arc::default()).unwrap();
        }
        assert!(jobs.start("run".into(), Arc::default()).is_err());
    }
}
