//! What the worker decides about a claimed job. The Redis moves themselves need a real Redis.

use chrono::Utc;
use rust_native::core::jobs::{after_failure, process, Job, Outcome, MAX_RETRIES};
use serde_json::json;

fn encoded(job: &Job) -> String {
    serde_json::to_string(job).unwrap()
}

#[tokio::test]
async fn a_known_job_runs() {
    let job = Job::new("ping", json!({ "message": "hi" }));
    assert!(matches!(process(&encoded(&job)).await, Outcome::Done));
}

#[tokio::test]
async fn what_can_never_run_is_kept_not_dropped() {
    let unknown = encoded(&Job::new("no-such-task", json!({})));
    for payload in [unknown.as_str(), "not json"] {
        match process(payload).await {
            Outcome::Dead(kept) => assert_eq!(kept, payload),
            other => panic!("{payload} gave {other:?}"),
        }
    }
}

#[test]
fn a_failing_job_is_retried_later_then_kept_as_dead() {
    let mut job = Job::new("ping", json!({}));
    for attempt in 1..=MAX_RETRIES {
        match after_failure(job, "boom") {
            Outcome::Retry(next) => {
                assert_eq!(next.attempt, attempt);
                assert_eq!(next.last_error.as_deref(), Some("boom"));
                assert!(next.not_before.unwrap() > Utc::now());
                job = next;
            }
            other => panic!("try {attempt} gave {other:?}"),
        }
    }
    match after_failure(job, "boom") {
        Outcome::Dead(payload) => assert!(payload.contains("boom")),
        other => panic!("the last try gave {other:?}"),
    }
}

#[tokio::test]
async fn a_retry_waits_for_its_time() {
    let Outcome::Retry(next) = after_failure(Job::new("ping", json!({})), "boom") else {
        panic!("a first failure must be retried");
    };
    assert!(matches!(process(&encoded(&next)).await, Outcome::NotDue));
}
