// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use gpui::{PlatformDispatcher, Priority, RunnableVariant};
use parking_lot::{Condvar, Mutex};
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

/// Upper bound on main-thread runnables drained in a single tick so event
/// polling, quit checks, and rendering cannot be starved by self-requeueing tasks.
const MAX_MAIN_RUNNABLES_PER_TICK: usize = 256;
/// Upper bound on incoming commands ingested per tick to avoid producer storms
/// starving event polling and rendering.
const MAX_INGEST_PER_TICK: usize = 512;
/// Bounded main-thread inbox queue capacity (`async-bounded-channel`).
const MAX_MAIN_QUEUE_LEN: usize = 8192;
/// Bounded background worker channel capacity (`async-bounded-channel`).
const MAX_BG_CHANNEL_CAP: usize = 1024;
/// Maximum timer delay accepted by `dispatch_after` (1 year); prevents
/// `Instant::checked_add(Duration::MAX)` overflow and runnable leaks.
const MAX_TIMER_DURATION: Duration = Duration::from_secs(365 * 24 * 3600);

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

struct MainChannelState {
    queue: VecDeque<MainCommand>,
    closed: bool,
}

struct MainChannel {
    state: Mutex<MainChannelState>,
    notify: Condvar,
}

/// Exclusively main-thread-owned inbox and timer wheel (zero locks on the
/// timer heap or pending queue).
pub struct MainLoopInbox {
    channel: Arc<MainChannel>,
    ready: VecDeque<RunnableVariant>,
    timers: BinaryHeap<Reverse<ScheduledTimer>>,
}

impl Drop for MainLoopInbox {
    fn drop(&mut self) {
        let drained = {
            let mut st = self.channel.state.lock();
            st.closed = true;
            std::mem::take(&mut st.queue)
        };
        // Drop remaining main-thread-affine runnables on the main thread.
        drop(drained);
        self.channel.notify.notify_all();
    }
}

impl MainLoopInbox {
    fn ingest_incoming(&mut self) {
        let mut st = self.channel.state.lock();
        for _ in 0..MAX_INGEST_PER_TICK {
            let Some(cmd) = st.queue.pop_front() else {
                break;
            };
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

    /// Blocks up to `timeout`, waking immediately when any background task
    /// posts a runnable or timer to the main-thread inbox.
    pub fn wait_for_work(&mut self, timeout: Duration) {
        if !self.ready.is_empty() || timeout.is_zero() {
            return;
        }
        let mut st = self.channel.state.lock();
        if st.queue.is_empty() && !st.closed {
            let _ = self.channel.notify.wait_for(&mut st, timeout);
        }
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
    main_channel: Arc<MainChannel>,
    bg_tx: Mutex<Option<mpsc::SyncSender<RunnableVariant>>>,
    workers: Mutex<Vec<JoinHandle<()>>>,
    next_timer_seq: AtomicU64,
}

impl RenkuDispatcher {
    pub fn with_inbox() -> (Arc<Self>, MainLoopInbox) {
        let main_channel = Arc::new(MainChannel {
            state: Mutex::new(MainChannelState {
                queue: VecDeque::new(),
                closed: false,
            }),
            notify: Condvar::new(),
        });
        let (bg_tx, bg_rx) = mpsc::sync_channel::<RunnableVariant>(MAX_BG_CHANNEL_CAP);
        let bg_rx = Arc::new(Mutex::new(bg_rx));

        // Bounded background worker pool so bursts never exhaust Haiku's OS thread cap.
        let workers_count = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 8);
        let mut handles = Vec::with_capacity(workers_count);
        for idx in 0..workers_count {
            let rx = Arc::clone(&bg_rx);
            match thread::Builder::new()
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
                }) {
                Ok(h) => handles.push(h),
                Err(err) => {
                    eprintln!("  [gpui-renku] warning: failed to spawn gpui-bg-{idx}: {err}");
                }
            }
        }

        let disp = Arc::new(Self {
            main_thread: thread::current().id(),
            main_channel: Arc::clone(&main_channel),
            bg_tx: Mutex::new(Some(bg_tx)),
            workers: Mutex::new(handles),
            next_timer_seq: AtomicU64::new(0),
        });
        let inbox = MainLoopInbox {
            channel: main_channel,
            ready: VecDeque::new(),
            timers: BinaryHeap::new(),
        };
        (disp, inbox)
    }

    /// Signals background worker threads to exit and joins them cleanly before
    /// `MainLoopInbox` and native `BApplication` tear down.
    pub fn shutdown(&self) {
        let _ = self.bg_tx.lock().take();
        let handles: Vec<JoinHandle<()>> = std::mem::take(&mut *self.workers.lock());
        for handle in handles {
            if handle.thread().id() != thread::current().id() {
                let _ = handle.join();
            }
        }
    }

    fn discard_main_command(&self, cmd: MainCommand) {
        // Never drop a main-thread-affine RunnableVariant on a worker thread:
        // gpui_scheduler asserts drop-thread affinity and async_task aborts
        // the process on panic-during-drop.
        if !self.is_main_thread() {
            std::mem::forget(cmd);
        }
    }

    fn send_main_command(&self, cmd: MainCommand) {
        let mut st = self.main_channel.state.lock();
        if st.closed {
            drop(st);
            self.discard_main_command(cmd);
            return;
        }
        if st.queue.len() >= MAX_MAIN_QUEUE_LEN {
            drop(st);
            eprintln!(
                "  [gpui-renku] warning: main dispatcher inbox saturated ({MAX_MAIN_QUEUE_LEN}); dropping command"
            );
            self.discard_main_command(cmd);
            return;
        }
        st.queue.push_back(cmd);
        self.main_channel.notify.notify_one();
    }
}

impl Drop for RenkuDispatcher {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl PlatformDispatcher for RenkuDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main_thread
    }

    fn dispatch(&self, runnable: RunnableVariant, _priority: Priority) {
        let sender = self.bg_tx.lock().clone();
        if let Some(tx) = sender
            && let Err(mpsc::TrySendError::Full(r)) = tx.try_send(runnable)
        {
            // Backpressure without holding `self.bg_tx` mutex while blocking.
            let _ = tx.send(r);
        }
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, _priority: Priority) {
        self.send_main_command(MainCommand::Run(runnable));
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        if duration.is_zero() {
            self.send_main_command(MainCommand::Run(runnable));
            return;
        }
        let clamped = duration.min(MAX_TIMER_DURATION);
        let Some(deadline) = Instant::now().checked_add(clamped) else {
            self.discard_main_command(MainCommand::Run(runnable));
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
        if let Err(err) = thread::Builder::new().name("gpui-rt".into()).spawn(f) {
            eprintln!("  [gpui-renku] warning: failed to spawn gpui-rt thread: {err}");
        }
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
    fn dispatch_after_huge_duration_clamps_without_panic_or_leak() {
        use gpui::BackgroundExecutor;

        let (disp, mut inbox) = RenkuDispatcher::with_inbox();
        let bg = BackgroundExecutor::new(disp.clone());
        let bg2 = bg.clone();
        let _t = bg.spawn(async move {
            bg2.timer(Duration::MAX).await;
        });
        for _ in 0..50 {
            if inbox.pending_timer_count() >= 1 {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(inbox.pending_timer_count(), 1);
        assert_eq!(inbox.drain_main_thread(), 0);
        disp.shutdown();
    }

    #[test]
    fn wait_for_work_wakes_promptly_on_background_enqueue_and_shutdown_joins_workers() {
        use gpui::{BackgroundExecutor, ForegroundExecutor};

        let (disp, mut inbox) = RenkuDispatcher::with_inbox();
        let fg = ForegroundExecutor::new(disp.clone());
        let bg = BackgroundExecutor::new(disp.clone());
        let done = Arc::new(AtomicBool::new(false));
        let done_fg = Arc::clone(&done);

        // Spawn the local foreground task on the main thread awaiting a background task.
        let bg_for_fg = bg.clone();
        fg.spawn(async move {
            bg_for_fg
                .spawn(async move {
                    thread::sleep(Duration::from_millis(15));
                })
                .await;
            done_fg.store(true, Ordering::Release);
        })
        .detach();

        // First poll starts the background task and suspends the foreground task.
        assert!(inbox.drain_main_thread() >= 1);

        let t0 = Instant::now();
        inbox.wait_for_work(Duration::from_secs(2));
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "wait_for_work must wake immediately when main inbox receives work"
        );
        assert!(inbox.drain_main_thread() >= 1);
        assert!(done.load(Ordering::Acquire));
        drop(fg);
        drop(bg);
        disp.shutdown();
        assert!(disp.workers.lock().is_empty());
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
