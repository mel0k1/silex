




use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::sync::{Arc, Weak};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use crate::fs::{self, FdTable};
use crate::sync::{LazyBrRwLock, Once, SpinLock};
use super::{current, process::Process, sched, wait::WaitQueue, FsCtx, State, Task};

type Job = Box<dyn FnOnce() + Send + 'static>;

static KTHREAD_PROC: Once<Arc<Process>> = Once::new();
static WORK_QUEUE: SpinLock<VecDeque<Job>> = SpinLock::new(VecDeque::new());
static WORK_WAIT: WaitQueue = WaitQueue::new();
static WORKER_READY: AtomicBool = AtomicBool::new(false);
static JOBS_RUN: AtomicUsize = AtomicUsize::new(0);

extern "C" fn kthread_runner(raw: u64) -> ! {
    let job: Box<Job> = unsafe { Box::from_raw(raw as *mut Job) };
    job();
    let t = current();
    t.set_state(State::Dead);
    loop {
        sched::schedule();
    }
}



pub fn spawn<F: FnOnce() + Send + 'static>(name: &str, f: F) {
    let proc = KTHREAD_PROC.get().clone();
    let kmm = super::process::KERNEL_MM.get().clone();
    let fdt = Arc::new(LazyBrRwLock::new(FdTable::new()));
    let fs_ctx = Arc::new(SpinLock::new(FsCtx::new_root(fs::root())));
    let tid = super::alloc_tid();
    let task = Task::new(tid, proc, kmm, fdt, fs_ctx);
    {
        let mut comm = task.comm.lock();
        let bytes = name.as_bytes();
        let n = bytes.len().min(15);
        comm[..n].copy_from_slice(&bytes[..n]);
        comm[n] = 0;
    }
    let boxed: Box<Job> = Box::new(Box::new(f));
    let raw = Box::into_raw(boxed) as u64;
    task.prime_kthread(kthread_runner, raw);
    sched::wake(&task);
}



pub fn enqueue<F: FnOnce() + Send + 'static>(f: F) {
    WORK_QUEUE.lock().push_back(Box::new(f));
    WORK_WAIT.wake_one();
}


pub fn jobs_completed() -> usize {
    JOBS_RUN.load(Ordering::Relaxed)
}

pub fn ready() -> bool {
    WORKER_READY.load(Ordering::Acquire)
}

fn kworker_loop() {
    WORKER_READY.store(true, Ordering::Release);
    loop {
        let job = super::wait::wait_uninterruptible(&[&WORK_WAIT], || WORK_QUEUE.lock().pop_front());
        job();
        JOBS_RUN.fetch_add(1, Ordering::Relaxed);
    }
}



pub fn init() {
    let proc = Process::new(0, Weak::new(), 0, 0);
    KTHREAD_PROC.set(proc);
    spawn("kworker", kworker_loop);
}
