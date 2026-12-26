// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use gpui::{PlatformDispatcher, Priority, RunnableVariant};
use parking_lot::Mutex;
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

struct ScheduledTimer {
    deadline: Instant,
    seq: u64,
    runnable: RunnableVariant,
}

impl PartialEq for ScheduledTimer {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline && self.seq == other.seq
    }
}

impl Eq for ScheduledTimer {}

impl PartialOrd for ScheduledTimer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ScheduledTimer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.deadline
            .cmp(&other.deadline)
            .then_with(|| self.seq.cmp(&other.seq))
    }
}

pub struct RenkuDispatcher {
    main_thread: ThreadId,
    main_queue: Arc<Mutex<VecDeque<RunnableVariant>>>,
    timers: Mutex<BinaryHeap<Reverse<ScheduledTimer>>>,
    next_timer_seq: AtomicU64,
}

impl Default for RenkuDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl RenkuDispatcher {
    pub fn new() -> Self {
        Self {
            main_thread: thread::current().id(),
            main_queue: Arc::new(Mutex::new(VecDeque::new())),
            timers: Mutex::new(BinaryHeap::new()),
            next_timer_seq: AtomicU64::new(0),
        }
    }

    /// Returns the earliest pending timer deadline, if any, so the main loop
    /// can clamp its idle sleep without spawning per-timer OS threads.
    pub fn next_timer_deadline(&self) -> Option<Instant> {
        self.timers.lock().peek().map(|entry| entry.0.deadline)
    }

    pub fn pending_timer_count(&self) -> usize {
        self.timers.lock().len()
    }

    fn promote_due_timers(&self) {
        let now = Instant::now();
        let mut ready = Vec::new();
        {
            let mut heap = self.timers.lock();
            while let Some(top) = heap.peek() {
                if top.0.deadline <= now {
                    if let Some(Reverse(entry)) = heap.pop() {
                        ready.push(entry.runnable);
                    }
                } else {
                    break;
                }
            }
        }
        if !ready.is_empty() {
            let mut queue = self.main_queue.lock();
            queue.extend(ready);
        }
    }

    pub fn drain_main_thread(&self) -> usize {
        let mut ran = 0;
        loop {
            self.promote_due_timers();
            let next = { self.main_queue.lock().pop_front() };
            match next {
                Some(runnable) => {
                    runnable.run();
                    ran += 1;
                }
                None => break,
            }
        }
        ran
    }
}

impl PlatformDispatcher for RenkuDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main_thread
    }

    fn dispatch(&self, runnable: RunnableVariant, _priority: Priority) {
        thread::spawn(move || {
            runnable.run();
        });
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, _priority: Priority) {
        self.main_queue.lock().push_back(runnable);
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        if duration.is_zero() {
            self.main_queue.lock().push_back(runnable);
            return;
        }
        let seq = self.next_timer_seq.fetch_add(1, AtomicOrdering::Relaxed);
        let deadline = Instant::now() + duration;
        self.timers.lock().push(Reverse(ScheduledTimer {
            deadline,
            seq,
            runnable,
        }));
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        thread::spawn(f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn is_main_thread_distinguishes_creator_and_worker_threads() {
        let disp = Arc::new(RenkuDispatcher::default());
        assert!(disp.is_main_thread());

        let disp_bg = Arc::clone(&disp);
        let worker_saw_main = thread::spawn(move || disp_bg.is_main_thread())
            .join()
            .unwrap();
        assert!(!worker_saw_main);
    }

    #[test]
    fn drain_main_thread_returns_zero_when_queue_empty_and_spawn_realtime_runs() {
        let disp = RenkuDispatcher::new();
        assert_eq!(disp.drain_main_thread(), 0);
        assert!(disp.next_timer_deadline().is_none());

        let ran = Arc::new(AtomicBool::new(false));
        let ran_bg = Arc::clone(&ran);
        disp.spawn_realtime(Box::new(move || {
            ran_bg.store(true, Ordering::Release);
        }));
        for _ in 0..100 {
            if ran.load(Ordering::Acquire) {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(ran.load(Ordering::Acquire));
    }

    #[test]
    fn dispatch_after_uses_heap_timers_without_spawning_threads_and_preserves_order() {
        use gpui::BackgroundExecutor;
        use std::sync::Mutex as StdMutex;

        let disp = Arc::new(RenkuDispatcher::new());
        let bg = BackgroundExecutor::new(disp.clone());
        let order = Arc::new(StdMutex::new(Vec::<u32>::new()));

        let o1 = order.clone();
        let o2 = order.clone();
        let bg1 = bg.clone();
        let bg2 = bg.clone();
        let _t1 = bg.spawn(async move {
            bg1.timer(Duration::from_millis(35)).await;
            o1.lock().unwrap().push(2);
        });
        let _t2 = bg.spawn(async move {
            bg2.timer(Duration::from_millis(12)).await;
            o2.lock().unwrap().push(1);
        });

        for _ in 0..50 {
            if disp.pending_timer_count() >= 2 {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(disp.pending_timer_count(), 2);
        assert!(disp.next_timer_deadline().is_some());

        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(150) {
            disp.drain_main_thread();
            if order.lock().unwrap().len() == 2 {
                break;
            }
            thread::sleep(Duration::from_millis(4));
        }
        assert_eq!(*order.lock().unwrap(), vec![1, 2]);
        assert_eq!(disp.pending_timer_count(), 0);
        assert!(disp.next_timer_deadline().is_none());
    }
}
