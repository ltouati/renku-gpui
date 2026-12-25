// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use gpui::{PlatformDispatcher, Priority, RunnableVariant};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::thread::{self, ThreadId};
use std::time::Duration;

pub struct RenkuDispatcher {
    main_thread: ThreadId,
    main_queue: Arc<Mutex<VecDeque<RunnableVariant>>>,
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
        }
    }

    pub fn drain_main_thread(&self) -> usize {
        let mut ran = 0;
        loop {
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
        let queue = Arc::clone(&self.main_queue);
        thread::spawn(move || {
            thread::sleep(duration);
            queue.lock().push_back(runnable);
        });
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
}
