
use alloc::collections::VecDeque;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use crate::errno::*;
use crate::sync::SpinLock;
use super::{current_arc, sched, Task, State};



pub struct WaitQueue {
    q: SpinLock<VecDeque<Arc<Task>>>,
    waiters: AtomicU32,
    generation: AtomicU64,
    has_watchers: AtomicBool,
    watchers: SpinLock<Vec<(Weak<crate::syscall::poll::Epoll>, i32)>>,
}

impl WaitQueue {
    pub const fn new() -> Self {
        Self {
            q: SpinLock::new(VecDeque::new()),
            waiters: AtomicU32::new(0),
            generation: AtomicU64::new(0),
            has_watchers: AtomicBool::new(false),
            watchers: SpinLock::new(Vec::new()),
        }
    }
    #[inline] pub fn generation(&self) -> u64 { self.generation.load(Ordering::Acquire) }
    pub fn add_epoll(&self, ep: &Arc<crate::syscall::poll::Epoll>, fd: i32) {
        let mut w = self.watchers.lock();
        let ptr = Arc::as_ptr(ep);
        w.retain(|(e, f)| e.strong_count() > 0 && !(e.as_ptr() == ptr && *f == fd));
        w.push((Arc::downgrade(ep), fd));
        self.has_watchers.store(true, Ordering::Release);
    }
    pub fn remove_epoll(&self, ep: &crate::syscall::poll::Epoll, fd: i32) {
        if !self.has_watchers.load(Ordering::Acquire) { return }
        let mut w = self.watchers.lock();
        let ptr = ep as *const crate::syscall::poll::Epoll;
        w.retain(|(e, f)| e.strong_count() > 0 && !(e.as_ptr() == ptr && *f == fd));
        if w.is_empty() { self.has_watchers.store(false, Ordering::Release); }
    }
    #[inline(always)]
    fn notify_watchers(&self) {
        if self.has_watchers.load(Ordering::Acquire) {
            self.notify_watchers_slow();
        }
    }
    #[cold]
    #[inline(never)]
    fn notify_watchers_slow(&self) {
        let mut live_stack: [Option<(Arc<crate::syscall::poll::Epoll>, i32)>; 4] = [const { None }; 4];
        let mut nlive = 0usize;
        let mut live_heap: Vec<(Arc<crate::syscall::poll::Epoll>, i32)> = Vec::new();
        {
            let mut w = self.watchers.lock();
            w.retain(|(e, fd)| {
                if let Some(ep) = e.upgrade() {
                    if nlive < live_stack.len() {
                        live_stack[nlive] = Some((ep, *fd));
                        nlive += 1;
                    } else {
                        live_heap.push((ep, *fd));
                    }
                    true
                } else {
                    false
                }
            });
            if w.is_empty() { self.has_watchers.store(false, Ordering::Release); }
        }
        for slot in &mut live_stack[..nlive] {
            if let Some((ep, fd)) = slot.take() {
                ep.notify_ready(fd);
            }
        }
        for (ep, fd) in live_heap {
            ep.notify_ready(fd);
        }
    }
    pub fn add(&self, t: &Arc<Task>) {
        {
            let mut q = self.q.lock();
            if !q.iter().any(|x| Arc::ptr_eq(x, t)) {
                q.push_back(t.clone());
                self.waiters.store(q.len() as u32, Ordering::Release);
            }
        }
        
        
        core::sync::atomic::fence(Ordering::SeqCst);
    }
    pub fn remove(&self, t: &Arc<Task>) {
        if self.waiters.load(Ordering::Acquire) == 0 { return }
        let mut q = self.q.lock();
        q.retain(|x| !Arc::ptr_eq(x, t));
        self.waiters.store(q.len() as u32, Ordering::Release);
    }
    #[inline]
    pub fn wake_all(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.notify_watchers();
        if self.waiters.load(Ordering::Acquire) == 0 { return }
        let mut q = self.q.lock();
        let len = q.len();
        if len == 0 {
            self.waiters.store(0, Ordering::Release);
            return;
        }
        if len == 1 {
            
            if let Some(t) = q.pop_front() {
                self.waiters.store(0, Ordering::Release);
                drop(q);
                sched::wake(&t);
            }
            return;
        }
        let v: VecDeque<Arc<Task>> = core::mem::take(&mut *q);
        self.waiters.store(0, Ordering::Release);
        drop(q);
        for t in v { sched::wake(&t); }
    }
    #[inline]
    pub fn wake_one(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.notify_watchers();
        if self.waiters.load(Ordering::Acquire) == 0 { return }
        let mut q = self.q.lock();
        let t = q.pop_front();
        self.waiters.store(q.len() as u32, Ordering::Release);
        drop(q);
        if let Some(t) = t { sched::wake(&t); }
    }
    pub fn is_empty(&self) -> bool { self.waiters.load(Ordering::Acquire) == 0 }
}


impl alloc::task::Wake for WaitQueue {
    fn wake(self: Arc<Self>) { self.wake_all() }
    fn wake_by_ref(self: &Arc<Self>) { self.wake_all() }
}



pub fn wait_until<R>(wqs: &[&WaitQueue], deadline: Option<u64>, mut cond: impl FnMut() -> Option<R>) -> KResult<R> {
    crate::sync::might_sleep("wait_until");
    
    if let Some(r) = cond() { return Ok(r) }
    let cur = current_arc();
    let (timed_out, timer) = match deadline {
        Some(d) => {
            let flag = Arc::new(core::sync::atomic::AtomicBool::new(false));
            let flag_cb = flag.clone();
            let t = cur.clone();
            let key = crate::time::add_timer(d, alloc::boxed::Box::new(move || {
                flag_cb.store(true, core::sync::atomic::Ordering::Release);
                sched::wake(&t);
            }));
            (Some(flag), Some(key))
        }
        None => (None, None),
    };
    let mut spins = 0;
    let r = loop {
        if spins > 0 { crate::prof::add(crate::prof::P::Respin, 0); }
        spins += 1;
        cur.set_state(State::Sleeping);
        for w in wqs { w.add(&cur); }
        if let Some(r) = cond() { break Ok(r) }
        if cur.signal_pending() { break Err(ERESTARTSYS) }
        if timed_out.as_ref().map(|f| f.load(core::sync::atomic::Ordering::Acquire)).unwrap_or(false) { break Err(ETIMEDOUT) }
        { let _s = crate::prof::span(crate::prof::P::Blocked); sched::schedule(); }
    };
    cur.finish_wait();
    for w in wqs { w.remove(&cur); }
    if let Some(k) = timer { crate::time::cancel_timer(k); }
    r
}




pub fn wait_uninterruptible<R>(wqs: &[&WaitQueue], mut cond: impl FnMut() -> Option<R>) -> R {
    crate::sync::might_sleep("wait_uninterruptible");
    if let Some(r) = cond() { return r }
    let cur = current_arc();
    let r = loop {
        cur.set_state(State::Sleeping);
        for w in wqs { w.add(&cur); }
        if let Some(r) = cond() { break r }
        sched::schedule();
    };
    cur.finish_wait();
    for w in wqs { w.remove(&cur); }
    r
}




pub fn wait_uninterruptible_until<R>(wqs: &[&WaitQueue], deadline: u64, mut cond: impl FnMut() -> Option<R>) -> Option<R> {
    crate::sync::might_sleep("wait_uninterruptible_until");
    if let Some(r) = cond() { return Some(r) }
    if crate::time::now() >= deadline { return None }
    let cur = current_arc();
    let flag = Arc::new(core::sync::atomic::AtomicBool::new(false));
    let flag_cb = flag.clone();
    let t = cur.clone();
    let key = crate::time::add_timer(deadline, alloc::boxed::Box::new(move || {
        flag_cb.store(true, core::sync::atomic::Ordering::Release);
        sched::wake(&t);
    }));
    let r = loop {
        cur.set_state(State::Sleeping);
        for w in wqs { w.add(&cur); }
        if let Some(r) = cond() { break Some(r) }
        if flag.load(core::sync::atomic::Ordering::Acquire) { break None }
        sched::schedule();
    };
    cur.finish_wait();
    for w in wqs { w.remove(&cur); }
    crate::time::cancel_timer(key);
    r
}

pub fn sleep_until(deadline: u64) -> KResult<()> {
    static NOBODY: WaitQueue = WaitQueue::new();
    match wait_until(&[&NOBODY], Some(deadline), || if crate::time::now() >= deadline { Some(()) } else { None }) {
        Ok(()) | Err(ETIMEDOUT) => Ok(()),
        Err(e) => Err(e),
    }
}



pub fn sleep_until_uninterruptible(deadline: u64) {
    static NOBODY: WaitQueue = WaitQueue::new();
    let _ = wait_uninterruptible_until(&[&NOBODY], deadline, || {
        if crate::time::now() >= deadline { Some(()) } else { None }
    });
}
