// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use gpui::{PlatformDispatcher, Priority, RunnableVariant};
use parking_lot::Mutex;
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, mpsc};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

/// Upper bound on main-thread runnables drained in a single tick so event
/// polling, quit checks, and rendering cannot be starved by self-requeueing tasks.
const MAX_MAIN_RUNNABLES_PER_TICK: usize = 256;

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

enum MainCommand {
    Run(RunnableVariant),
    After(ScheduledTimer),
}

/// Exclusively main-thread-owned inbox and timer wheel (zero locks on the
/// timer heap or pending queue).
pub struct MainLoopInbox {
    rx: mpsc::Receiver<MainCommand>,
    ready: VecDeque<RunnableVariant>,
    timers: BinaryHeap<Reverse<ScheduledTimer>>,
}

impl MainLoopInbox {
    fn ingest_incoming(&mut self) {
        while let Ok(cmd) = self.rx.try_recv() {
            match cmd {
                MainCommand::Run(r) => self.ready.push_back(r),
                MainCommand::After(t) => self.timers.push(Reverse(t)),
            }
        }
    }

    fn promote_due_timers(&mut self) {
        let now = Instant::now();
        while let Some(top) = self.timers.peek() {
            if top.0.deadline <= now {
                if let Some(Reverse(entry)) = self.timers.pop() {
                    self.ready.push_back(entry.runnable);
                }
            } else {
                break;
            }
        }
    }

    /// Returns the earliest pending timer deadline, if any, so the main loop
    /// can clamp its idle sleep without spawning per-timer OS threads.
    pub fn next_timer_deadline(&mut self) -> Option<Instant> {
        self.ingest_incoming();
        self.timers.peek().map(|entry| entry.0.deadline)
    }

    pub fn pending_timer_count(&mut self) -> usize {
        self.ingest_incoming();
        self.timers.len()
    }

    /// Drains due timers and queued main-thread runnables up to a per-tick
    /// budget so event polling and quit checks always progress.
    pub fn drain_main_thread(&mut self) -> usize {
        let mut ran = 0;
        while ran < MAX_MAIN_RUNNABLES_PER_TICK {
            self.ingest_incoming();
            self.promote_due_timers();
            let Some(runnable) = self.ready.pop_front() else {
                break;
            };
            runnable.run();
            ran += 1;
        }
        ran
    }
}

pub struct RenkuDispatcher {
    main_thread: ThreadId,
    main_tx: Mutex<mpsc::Sender<MainCommand>>,
    bg_tx: Mutex<mpsc::Sender<RunnableVariant>>,
    next_timer_seq: AtomicU64,
}

impl RenkuDispatcher {
    pub fn with_inbox() -> (Arc<Self>, MainLoopInbox) {
        let (main_tx, main_rx) = mpsc::channel::<MainCommand>();
        let (bg_tx, bg_rx) = mpsc::channel::<RunnableVariant>();
        let bg_rx = Arc::new(Mutex::new(bg_rx));

        // Bounded background worker pool so bursts never exhaust Haiku's OS thread cap.
        let workers = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 8);
        for idx in 0..workers {
            let rx = Arc::clone(&bg_rx);
            let _ = thread::Builder::new()
                .name(format!("gpui-bg-{idx}"))
                .spawn(move || {
                    loop {
                        let task = {
                            let guard = rx.lock();
                            guard.recv()
                        };
                        match task {
                            Ok(runnable) => {
                                let _ = runnable.run();
                            }
                            Err(_) => break,
                        }
                    }
                });
        }

        let disp = Arc::new(Self {
            main_thread: thread::current().id(),
            main_tx: Mutex::new(main_tx),
            bg_tx: Mutex::new(bg_tx),
            next_timer_seq: AtomicU64::new(0),
        });
        let inbox = MainLoopInbox {
            rx: main_rx,
            ready: VecDeque::new(),
            timers: BinaryHeap::new(),
        };
        (disp, inbox)
    }

    fn send_main_command(&self, cmd: MainCommand) {
        if let Err(err) = self.main_tx.lock().send(cmd) {
            // MainLoopInbox was dropped during app shutdown. Never drop a
            // main-thread-affine RunnableVariant on a worker thread:
            // gpui_scheduler asserts drop-thread affinity and async_task aborts
            // the process on panic-during-drop.
            if !self.is_main_thread() {
                std::mem::forget(err.0);
            }
        }
    }
}

impl PlatformDispatcher for RenkuDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main_thread
    }

    fn dispatch(&self, runnable: RunnableVariant, _priority: Priority) {
        let _ = self.bg_tx.lock().send(runnable);
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, _priority: Priority) {
        self.send_main_command(MainCommand::Run(runnable));
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        if duration.is_zero() {
            self.send_main_command(MainCommand::Run(runnable));
            return;
        }
        let Some(deadline) = Instant::now().checked_add(duration) else {
            if !self.is_main_thread() {
                std::mem::forget(runnable);
            }
            return;
        };
        let seq = self.next_timer_seq.fetch_add(1, AtomicOrdering::Relaxed);
        self.send_main_command(MainCommand::After(ScheduledTimer {
            deadline,
            seq,
            runnable,
        }));
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        let _ = thread::Builder::new()
            .name("gpui-rt".into())
            .spawn(f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn is_main_thread_distinguishes_creator_and_worker_threads() {
        let (disp, _inbox) = RenkuDispatcher::with_inbox();
        assert!(disp.is_main_thread());

        let disp_bg = Arc::clone(&disp);
        let worker_saw_main = thread::spawn(move || disp_bg.is_main_thread())
            .join()
            .unwrap();
        assert!(!worker_saw_main);
    }

    #[test]
    fn drain_main_thread_returns_zero_when_queue_empty_and_spawn_realtime_runs() {
        let (disp, mut inbox) = RenkuDispatcher::with_inbox();
        assert_eq!(inbox.drain_main_thread(), 0);
        assert!(inbox.next_timer_deadline().is_none());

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

        let (disp, mut inbox) = RenkuDispatcher::with_inbox();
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
            if inbox.pending_timer_count() >= 2 {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(inbox.pending_timer_count(), 2);
        assert!(inbox.next_timer_deadline().is_some());

        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(150) {
            inbox.drain_main_thread();
            if order.lock().unwrap().len() == 2 {
                break;
            }
            thread::sleep(Duration::from_millis(4));
        }
        assert_eq!(*order.lock().unwrap(), vec![1, 2]);
        assert_eq!(inbox.pending_timer_count(), 0);
        assert!(inbox.next_timer_deadline().is_none());
    }

    #[test]
    fn dispatch_after_huge_duration_does_not_panic() {
        use gpui::BackgroundExecutor;

        let (disp, mut inbox) = RenkuDispatcher::with_inbox();
        let bg = BackgroundExecutor::new(disp);
        let bg2 = bg.clone();
        let _t = bg.spawn(async move {
            bg2.timer(Duration::MAX).await;
        });
        thread::sleep(Duration::from_millis(10));
        assert_eq!(inbox.drain_main_thread(), 0);
    }

    #[test]
    fn background_wake_after_main_inbox_drop_does_not_panic_worker_thread() {
        use gpui::{BackgroundExecutor, ForegroundExecutor};
        use std::sync::mpsc as std_mpsc;

        let (disp, mut inbox) = RenkuDispatcher::with_inbox();
        let fg = ForegroundExecutor::new(disp.clone());
        let bg = BackgroundExecutor::new(disp);

        let (release_tx, release_rx) = std_mpsc::channel::<()>();
        let (done_tx, done_rx) = std_mpsc::channel::<()>();

        let bg_for_fg = bg.clone();
        fg.spawn(async move {
            let work = bg_for_fg.spawn(async move {
                let _ = release_rx.recv();
                let _ = done_tx.send(());
            });
            work.await;
        })
        .detach();

        // Drive the foreground task once so it suspends on `work.await`.
        assert!(inbox.drain_main_thread() >= 1);

        // Simulate app shutdown: drop `MainLoopInbox` on the main thread while
        // the background worker is still in flight.
        drop(inbox);

        // Release the background worker; waking the local foreground task must
        // NOT panic or abort the worker thread by dropping a main-thread Runnable on it.
        release_tx.send(()).unwrap();
        done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("background task finished");
        // Verify background workers remain alive and healthy after waking.
        let (ping_tx, ping_rx) = std_mpsc::channel::<()>();
        bg.spawn(async move {
            let _ = ping_tx.send(());
        })
        .detach();
        ping_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("worker pool remained healthy after post-shutdown wake");
        thread::sleep(Duration::from_millis(50));
    }
}
