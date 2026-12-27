use std::sync::atomic::AtomicUsize;
use std::time::Instant;

use tracepilot_core::ids::SessionId;
use tracepilot_core::provider::{SessionRole, SessionSource};

use super::*;
use crate::indexing::batches::MAX_SOURCE_BYTES;

const MIB: u64 = 1024 * 1024;

fn sessions(sizes: &[u64]) -> Vec<SessionLocator> {
    sizes
        .iter()
        .enumerate()
        .map(|(index, size)| SessionLocator {
            source: SessionSource::ClaudeCode,
            id: SessionId::from_validated(index.to_string()),
            primary_path: index.to_string().into(),
            parent_id: None,
            role: SessionRole::Primary,
            source_bytes_hint: *size,
        })
        .collect()
}

fn index_of(session: &SessionLocator) -> usize {
    session.id.as_str().parse().unwrap()
}

/// Counts how many preparations overlap.
#[derive(Default)]
struct Overlap {
    active: AtomicUsize,
    peak: AtomicUsize,
}

impl Overlap {
    fn run<T>(&self, work: impl FnOnce() -> T) -> T {
        let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        let result = work();
        self.active.fetch_sub(1, Ordering::SeqCst);
        result
    }
}

/// Block until `written` reaches `at_least`, or give up after a while so a
/// regression fails the assertion instead of hanging the test.
fn wait_for(written: &AtomicUsize, at_least: usize) -> bool {
    let start = Instant::now();
    while written.load(Ordering::SeqCst) < at_least {
        if start.elapsed() > Duration::from_secs(10) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

#[test]
fn writes_every_batch_once_without_waiting_for_a_slower_earlier_one() {
    // Large sessions are one batch each; the first is still being prepared
    // until something behind it has been written.
    let all = sessions(&[20 * MIB, 20 * MIB, 20 * MIB, 1, 1, 1]);
    let refs: Vec<_> = all.iter().collect();
    let batches_written = AtomicUsize::new(0);
    let first_saw_a_write = AtomicBool::new(false);
    let prepare = |session: &SessionLocator, _: &dyn Fn() -> bool| {
        let index = index_of(session);
        if index == 0 && rayon::current_num_threads() > 1 {
            first_saw_a_write.store(wait_for(&batches_written, 1), Ordering::SeqCst);
        }
        index
    };
    let mut written = Vec::new();
    let outcome = prepare_and_write(&refs, &prepare, &|| false, |batch, results| {
        assert_eq!(batch.len(), results.len());
        written.push(results);
        batches_written.fetch_add(1, Ordering::SeqCst);
        Ok(Flow::Continue)
    })
    .unwrap();
    assert_eq!(outcome, Outcome::Finished);
    if rayon::current_num_threads() > 1 {
        assert!(first_saw_a_write.load(Ordering::SeqCst));
        assert_ne!(written[0], [0], "the slow first batch held up the rest");
    }
    written.sort();
    assert_eq!(written, [vec![0], vec![1], vec![2], vec![3, 4, 5]]);
}

#[test]
fn oversized_sessions_overlap_within_the_byte_budget() {
    let size = MAX_SOURCE_BYTES + 1;
    let all = sessions(&[size; 12]);
    let refs: Vec<_> = all.iter().collect();
    let overlap = Overlap::default();
    let prepare = |_: &SessionLocator, _: &dyn Fn() -> bool| {
        overlap.run(|| std::thread::sleep(Duration::from_millis(30)));
    };
    let mut batches = 0;
    prepare_and_write(&refs, &prepare, &|| false, |batch, _| {
        assert_eq!(batch.len(), 1, "an oversized session is its own batch");
        batches += 1;
        Ok(Flow::Continue)
    })
    .unwrap();
    assert_eq!(batches, 12);
    let peak = overlap.peak.load(Ordering::SeqCst);
    let budget = usize::try_from(MAX_BYTES_IN_FLIGHT / size).unwrap();
    if rayon::current_num_threads() > 1 {
        assert!(peak > 1, "oversized sessions were prepared one at a time");
    }
    assert!(peak <= budget.min(MAX_BATCHES_IN_FLIGHT), "peak {peak}");
}

#[test]
fn smaller_sessions_are_written_while_one_over_the_whole_budget_is_prepared() {
    let all = sessions(&[MAX_BYTES_IN_FLIGHT + 1, 1, 1]);
    let refs: Vec<_> = all.iter().collect();
    let batches_written = AtomicUsize::new(0);
    let saw_a_write = AtomicBool::new(false);
    let prepare = |session: &SessionLocator, _: &dyn Fn() -> bool| {
        if index_of(session) == 0 && rayon::current_num_threads() > 1 {
            saw_a_write.store(wait_for(&batches_written, 1), Ordering::SeqCst);
        }
    };
    prepare_and_write(&refs, &prepare, &|| false, |_, _| {
        batches_written.fetch_add(1, Ordering::SeqCst);
        Ok(Flow::Continue)
    })
    .unwrap();
    assert_eq!(batches_written.load(Ordering::SeqCst), 2);
    if rayon::current_num_threads() > 1 {
        assert!(saw_a_write.load(Ordering::SeqCst));
    }
}

#[test]
fn sessions_over_the_whole_budget_are_prepared_one_at_a_time() {
    let big = MAX_BYTES_IN_FLIGHT + 1;
    let all = sessions(&[big, 1, big, 1, big]);
    let refs: Vec<_> = all.iter().collect();
    let oversized = Overlap::default();
    let prepare = |session: &SessionLocator, _: &dyn Fn() -> bool| {
        if index_of(session).is_multiple_of(2) {
            oversized.run(|| std::thread::sleep(Duration::from_millis(20)));
        }
    };
    prepare_and_write(&refs, &prepare, &|| false, |_, _| Ok(Flow::Continue)).unwrap();
    assert_eq!(oversized.peak.load(Ordering::SeqCst), 1);
}

#[test]
fn stopping_mid_pass_writes_nothing_more_and_signals_the_workers() {
    let all = sessions(&[20 * MIB; 6]);
    let refs: Vec<_> = all.iter().collect();
    let stopped = AtomicBool::new(false);
    let started = Instant::now();
    // Workers after the first run until they are signalled.
    let prepare = |session: &SessionLocator, cancelled: &dyn Fn() -> bool| {
        while index_of(session) > 0 && !cancelled() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "never signalled"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let mut writes = 0;
    let outcome = prepare_and_write(
        &refs,
        &prepare,
        &|| stopped.load(Ordering::SeqCst),
        |_, _| {
            writes += 1;
            stopped.store(true, Ordering::SeqCst);
            Ok(Flow::Continue)
        },
    )
    .unwrap();
    assert_eq!(outcome, Outcome::Stopped);
    assert_eq!(writes, 1);
}

#[test]
fn a_writer_error_stops_the_workers_and_is_returned() {
    let all = sessions(&[20 * MIB; 4]);
    let refs: Vec<_> = all.iter().collect();
    let started = Instant::now();
    let prepare = |session: &SessionLocator, cancelled: &dyn Fn() -> bool| {
        while index_of(session) > 0 && !cancelled() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "never signalled"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let result = prepare_and_write(&refs, &prepare, &|| false, |_, _| {
        Err(crate::indexing::scope::stale_source(
            SessionSource::ClaudeCode,
        ))
    });
    assert!(result.is_err());
}

#[test]
#[should_panic(expected = "worker failed")]
fn a_worker_panic_reaches_the_caller() {
    let all = sessions(&[20 * MIB; 3]);
    let refs: Vec<_> = all.iter().collect();
    let prepare = |session: &SessionLocator, _: &dyn Fn() -> bool| {
        assert!(index_of(session) != 1, "worker failed");
    };
    let _ = prepare_and_write(&refs, &prepare, &|| false, |_, _| Ok(Flow::Continue));
}

#[test]
fn preparation_completes_inside_a_single_worker_rayon_pool() {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let all = sessions(&[20 * MIB, 20 * MIB, 1]);
        let refs: Vec<_> = all.iter().collect();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let mut written = Vec::new();
        pool.install(|| {
            prepare_and_write(
                &refs,
                &|session: &SessionLocator, _: &dyn Fn() -> bool| index_of(session),
                &|| false,
                |_, results| {
                    written.extend(results);
                    Ok(Flow::Continue)
                },
            )
            .unwrap()
        });
        sender.send(written).unwrap();
    });
    assert_eq!(
        receiver.recv_timeout(Duration::from_secs(5)).unwrap(),
        [0, 1, 2]
    );
}

#[test]
fn a_stop_after_a_batch_is_prepared_and_before_it_is_written_writes_nothing() {
    // Each prepare completes its result, then the stop lands: the batch is
    // ready to write when the writer next looks.
    let all = sessions(&[20 * MIB, 20 * MIB, 1]);
    let refs: Vec<_> = all.iter().collect();
    let stopped = AtomicBool::new(false);
    let prepare = |session: &SessionLocator, _: &dyn Fn() -> bool| {
        let result = index_of(session);
        stopped.store(true, Ordering::SeqCst);
        result
    };
    let mut writes = 0;
    let outcome = prepare_and_write(
        &refs,
        &prepare,
        &|| stopped.load(Ordering::SeqCst),
        |_, _| {
            writes += 1;
            Ok(Flow::Continue)
        },
    )
    .unwrap();
    assert_eq!(outcome, Outcome::Stopped);
    assert_eq!(writes, 0);
}

#[test]
fn refills_preparation_budget_before_writing_a_large_batch() {
    // Each log fits alone. The second parse should start while the writer
    // owns the first result, even with just one preparation worker.
    let all = sessions(&[60 * MIB, 60 * MIB]);
    let refs: Vec<_> = all.iter().collect();
    let started = AtomicUsize::new(0);
    let mut written = Vec::new();
    prepare_and_write(
        &refs,
        &|session, _| {
            started.fetch_add(1, Ordering::SeqCst);
            index_of(session)
        },
        &|| false,
        |_, results| {
            if written.is_empty() {
                assert!(wait_for(&started, 2), "workers idle during the first write");
            }
            written.extend(results);
            Ok(Flow::Continue)
        },
    )
    .unwrap();
    assert_eq!(written, [0, 1]);
}
