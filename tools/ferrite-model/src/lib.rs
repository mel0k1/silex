









extern crate alloc;

#[cfg(kani)]
#[path = "../../../kernel/src/usb/hid_parse.rs"]
#[allow(dead_code)]
mod hid_parse;

#[cfg(kani)]
#[path = "../../../kernel/src/fs/crc32.rs"]
#[allow(dead_code)]
mod crc32;

#[cfg(kani)]
mod kani_proofs {
    use super::{crc32, hid_parse};

    
    
    
    #[kani::proof]
    #[kani::unwind(34)]
    fn prove_hid_extract_bits_panic_free() {
        let payload: [u8; 8] = kani::any();
        let len: usize = kani::any();
        kani::assume(len <= payload.len());
        let f = hid_parse::HidField {
            bit_off: kani::any(),
            bit_len: kani::any(),
            signed: kani::any(),
        };
        let v = hid_parse::extract_bits(&payload[..len], f);
        let b = hid_parse::extract_bit(&payload[..len], f.bit_off);
        assert!(b <= 1);
        
        let eff_bits = (f.bit_len as usize).clamp(1, 32);
        if !f.signed && eff_bits < 32 {
            assert!(v >= 0);
        }
    }

    
    
    
    #[kani::proof]
    #[kani::unwind(24)]
    fn prove_parse_gzip_header_panic_free_and_in_bounds() {
        let buf: [u8; 20] = kani::any();
        let len: usize = kani::any();
        kani::assume(len <= buf.len());
        if let Some(off) = crc32::parse_gzip_header(&buf[..len]) {
            assert!(off >= 10 && off <= len);
        }
    }

    
    
    #[kani::proof]
    #[kani::unwind(10)]
    fn prove_crc32_chunking_associative() {
        let buf: [u8; 8] = kani::any();
        let len: usize = kani::any();
        let split: usize = kani::any();
        kani::assume(len <= buf.len());
        kani::assume(split <= len);
        let whole = crc32::crc32_update(0, &buf[..len]);
        let part1 = crc32::crc32_update(0, &buf[..split]);
        let part2 = crc32::crc32_update(part1, &buf[split..len]);
        assert_eq!(whole, part2);
    }

    
    #[kani::proof]
    fn prove_dma_ring_wraparound_invariants() {
        const N: usize = 256;
        const MASK: usize = N - 1;
        let head: usize = kani::any();
        let tail: usize = kani::any();
        kani::assume(head < N && tail < N);

        let used = tail.wrapping_sub(head) & MASK;
        let free = MASK - used;
        assert!(used < N);
        assert_eq!(used + free, MASK);

        if free > 0 {
            let next_tail = (tail + 1) & MASK;
            assert!(next_tail < N);
            assert_ne!(next_tail, head);
            let next_used = next_tail.wrapping_sub(head) & MASK;
            assert_eq!(next_used, used + 1);
        }
        if used > 0 {
            let next_head = (head + 1) & MASK;
            assert!(next_head < N);
            let next_used = tail.wrapping_sub(next_head) & MASK;
            assert_eq!(next_used, used - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use loom::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
    use loom::sync::{Arc, Mutex};
    use loom::thread;

    
    
    
    
    
    
    
    
    
    #[test]
    fn watchdog_single_writer_never_false_panics() {
        loom::model(|| {
            const TIMEOUT: u64 = 12;

            let idle_cpus = Arc::new(AtomicU64::new(1 << 2));
            let watchdog_ns = Arc::new(AtomicU64::new(0)); 
            let strike = Arc::new(AtomicU64::new(0));
            let clock = Arc::new(AtomicU64::new(25)); 
            let false_panic = Arc::new(AtomicBool::new(false));

            
            let t_waker = {
                let idle_cpus = Arc::clone(&idle_cpus);
                thread::spawn(move || {
                    idle_cpus.fetch_and(!(1 << 2), Ordering::AcqRel);
                })
            };

            
            let t_ecore = {
                let watchdog_ns = Arc::clone(&watchdog_ns);
                let idle_cpus = Arc::clone(&idle_cpus);
                let clock = Arc::clone(&clock);
                thread::spawn(move || {
                    
                    let was_idle = watchdog_ns.load(Ordering::Relaxed) == 0;
                    if was_idle {
                        let now = clock.load(Ordering::Acquire).max(1);
                        watchdog_ns.store(now, Ordering::Release);
                    }
                    if was_idle {
                        watchdog_ns.store(0, Ordering::Release);
                    }
                    
                    let now = clock.load(Ordering::Acquire).max(1);
                    watchdog_ns.store(now, Ordering::Release);
                    idle_cpus.fetch_and(!(1 << 2), Ordering::AcqRel);
                    
                    watchdog_ns.store(0, Ordering::Release);
                    idle_cpus.fetch_or(1 << 2, Ordering::SeqCst);
                })
            };

            
            for _ in 0..2 {
                let now = clock.load(Ordering::Acquire);
                let last = watchdog_ns.load(Ordering::Acquire);
                if last == 0 {
                    strike.store(0, Ordering::Relaxed);
                    continue;
                }
                if now.saturating_sub(last) > TIMEOUT {
                    let last2 = watchdog_ns.load(Ordering::Acquire);
                    if last2 == 0 || now.saturating_sub(last2) <= TIMEOUT {
                        strike.store(0, Ordering::Relaxed);
                        continue;
                    }
                    if strike.load(Ordering::Relaxed) != last2 {
                        strike.store(last2, Ordering::Relaxed);
                    } else {
                        false_panic.store(true, Ordering::Release);
                    }
                }
            }

            t_waker.join().unwrap();
            t_ecore.join().unwrap();
            assert!(!false_panic.load(Ordering::Acquire), "false HARD LOCKUP on healthy idle wakeup");
        });
    }

    #[test]
    fn watchdog_two_strike_catches_real_hang_and_heals_missed_tick() {
        loom::model(|| {
            const TIMEOUT: u64 = 12;

            
            let wd_hung = Arc::new(AtomicU64::new(10));
            let strike = Arc::new(AtomicU64::new(0));
            let mut panicked = false;
            for tick in [25u64, 27u64] {
                let last = wd_hung.load(Ordering::Acquire);
                if last != 0 && tick.saturating_sub(last) > TIMEOUT {
                    if strike.load(Ordering::Relaxed) != last {
                        strike.store(last, Ordering::Relaxed);
                    } else {
                        panicked = true;
                    }
                }
            }
            assert!(panicked, "real hard lockup must panic on strike 2");

            
            let wd_healed = Arc::new(AtomicU64::new(10));
            let nudge = Arc::new(AtomicBool::new(false));
            let t_target = {
                let wd_healed = Arc::clone(&wd_healed);
                let nudge = Arc::clone(&nudge);
                thread::spawn(move || {
                    while !nudge.load(Ordering::Acquire) {
                        thread::yield_now();
                    }
                    wd_healed.store(26, Ordering::Release);
                })
            };
            let strike_b = AtomicU64::new(0);
            let mut panicked_b = false;
            
            let last = wd_healed.load(Ordering::Acquire);
            if last != 0 && 25u64.saturating_sub(last) > TIMEOUT {
                strike_b.store(last, Ordering::Relaxed);
                nudge.store(true, Ordering::Release);
            }
            t_target.join().unwrap();
            
            let last = wd_healed.load(Ordering::Acquire);
            if last != 0 && 27u64.saturating_sub(last) > TIMEOUT {
                if strike_b.load(Ordering::Relaxed) == last {
                    panicked_b = true;
                }
            }
            assert!(!panicked_b, "healed CPU must not panic on strike 2");
        });
    }

    
    
    
    
    
    #[test]
    fn tlb_shootdown_idempotent_mask_all_targets_ack() {
        let mut b = loom::model::Builder::new();
        b.preemption_bound = Some(3);
        b.check(|| {
            let sd_lock = Arc::new(Mutex::new(()));
            let sd_gen = Arc::new(AtomicU64::new(0));
            let sd_pending = Arc::new(AtomicU64::new(0));
            let cpu1_flushed_gen = Arc::new(AtomicU64::new(0));
            let cpu2_flushed_gen = Arc::new(AtomicU64::new(0));

            let _g = sd_lock.lock().unwrap();
            sd_gen.store(42, Ordering::Release);
            sd_pending.store((1 << 1) | (1 << 2), Ordering::SeqCst);
            loom::sync::atomic::fence(Ordering::SeqCst); 

            
            
            let spawn_target = |cpu_bit: u64,
                                flushed: Arc<AtomicU64>,
                                sd_gen: Arc<AtomicU64>,
                                sd_pending: Arc<AtomicU64>,
                                deliveries: usize| {
                thread::spawn(move || {
                    for _ in 0..deliveries {
                        let g = sd_gen.load(Ordering::Acquire);
                        flushed.store(g, Ordering::Release);
                        sd_pending.fetch_and(!cpu_bit, Ordering::AcqRel);
                    }
                })
            };

            let t1 = spawn_target(
                1 << 1,
                Arc::clone(&cpu1_flushed_gen),
                Arc::clone(&sd_gen),
                Arc::clone(&sd_pending),
                2,
            );
            let t2 = spawn_target(
                1 << 2,
                Arc::clone(&cpu2_flushed_gen),
                Arc::clone(&sd_gen),
                Arc::clone(&sd_pending),
                1,
            );

            while sd_pending.load(Ordering::Acquire) != 0 {
                thread::yield_now();
            }
            
            assert_eq!(cpu1_flushed_gen.load(Ordering::Acquire), 42);
            assert_eq!(cpu2_flushed_gen.load(Ordering::Acquire), 42);

            drop(_g);
            t1.join().unwrap();
            t2.join().unwrap();
        });
    }

    
    
    
    
    
    #[test]
    fn idle_loop_dekker_no_lost_wakeup() {
        loom::model(|| {
            let rq = Arc::new(Mutex::new(0usize));
            let rq_nonempty = Arc::new(AtomicU64::new(0));
            let polling_cpus = Arc::new(AtomicU64::new(0));
            let need_resched = Arc::new(AtomicBool::new(false));
            let ipi_delivered = Arc::new(AtomicBool::new(false));
            let parked_without_ipi = Arc::new(AtomicBool::new(false));

            
            let t_waker = {
                let rq = Arc::clone(&rq);
                let rq_nonempty = Arc::clone(&rq_nonempty);
                let polling_cpus = Arc::clone(&polling_cpus);
                let need_resched = Arc::clone(&need_resched);
                let ipi_delivered = Arc::clone(&ipi_delivered);
                thread::spawn(move || {
                    {
                        let mut q = rq.lock().unwrap();
                        *q += 1;
                        if *q == 1 {
                            rq_nonempty.fetch_or(1, Ordering::Release);
                        }
                    }
                    
                    need_resched.store(true, Ordering::SeqCst);
                    if (polling_cpus.load(Ordering::SeqCst) & 1) == 0 {
                        ipi_delivered.store(true, Ordering::SeqCst);
                    }
                })
            };

            
            let t_idle = {
                let rq = Arc::clone(&rq);
                let rq_nonempty = Arc::clone(&rq_nonempty);
                let polling_cpus = Arc::clone(&polling_cpus);
                let need_resched = Arc::clone(&need_resched);
                let ipi_delivered = Arc::clone(&ipi_delivered);
                let parked_without_ipi = Arc::clone(&parked_without_ipi);
                thread::spawn(move || {
                    polling_cpus.fetch_or(1, Ordering::SeqCst);
                    let woke = need_resched.load(Ordering::Acquire)
                        || (rq_nonempty.load(Ordering::Acquire) & 1) != 0;
                    polling_cpus.fetch_and(!1, Ordering::SeqCst);
                    if woke {
                        return;
                    }
                    
                    let empty = {
                        let q = rq.lock().unwrap();
                        *q == 0 && !need_resched.load(Ordering::SeqCst)
                    };
                    if empty && !ipi_delivered.load(Ordering::SeqCst) {
                        parked_without_ipi.store(true, Ordering::SeqCst);
                    }
                })
            };

            t_waker.join().unwrap();
            t_idle.join().unwrap();

            
            if parked_without_ipi.load(Ordering::SeqCst) {
                assert!(
                    ipi_delivered.load(Ordering::SeqCst),
                    "lost wakeup: idle CPU entered hlt with queued task and no IPI"
                );
            }
        });
    }

    
    
    
    
    
    #[test]
    fn sleep_mutex_dekker_mutual_exclusion_and_no_lost_wakeup() {
        let mut b = loom::model::Builder::new();
        b.preemption_bound = Some(3);
        b.check(|| {
            let locked = Arc::new(AtomicBool::new(false));
            let waiters = Arc::new(AtomicU32::new(0));
            let wake_gen = Arc::new(AtomicU32::new(0));
            let active_owners = Arc::new(AtomicUsize::new(0));
            let completed = Arc::new(AtomicUsize::new(0));

            let spawn_worker = |locked: Arc<AtomicBool>,
                                waiters: Arc<AtomicU32>,
                                wake_gen: Arc<AtomicU32>,
                                active_owners: Arc<AtomicUsize>,
                                completed: Arc<AtomicUsize>| {
                thread::spawn(move || {
                    
                    loop {
                        if locked
                            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                            .is_ok()
                        {
                            break;
                        }
                        waiters.fetch_add(1, Ordering::SeqCst);
                        let seen_gen = wake_gen.load(Ordering::SeqCst);
                        if locked
                            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                            .is_ok()
                        {
                            waiters.fetch_sub(1, Ordering::Release);
                            break;
                        }
                        
                        
                        while wake_gen.load(Ordering::SeqCst) == seen_gen
                            && locked.load(Ordering::SeqCst)
                        {
                            thread::yield_now();
                        }
                        waiters.fetch_sub(1, Ordering::Release);
                    }

                    
                    assert_eq!(active_owners.fetch_add(1, Ordering::SeqCst), 0);
                    completed.fetch_add(1, Ordering::Relaxed);
                    assert_eq!(active_owners.fetch_sub(1, Ordering::SeqCst), 1);

                    
                    locked.store(false, Ordering::SeqCst);
                    if waiters.load(Ordering::SeqCst) != 0 {
                        wake_gen.fetch_add(1, Ordering::SeqCst);
                    }
                })
            };

            let t1 = spawn_worker(
                Arc::clone(&locked),
                Arc::clone(&waiters),
                Arc::clone(&wake_gen),
                Arc::clone(&active_owners),
                Arc::clone(&completed),
            );
            let t2 = spawn_worker(
                Arc::clone(&locked),
                Arc::clone(&waiters),
                Arc::clone(&wake_gen),
                Arc::clone(&active_owners),
                Arc::clone(&completed),
            );

            t1.join().unwrap();
            t2.join().unwrap();
            assert_eq!(completed.load(Ordering::SeqCst), 2);
        });
    }

    
    
    
    
    
    
    
    #[derive(Debug)]
    struct FilterNode {
        id: u32,
        prev: Option<Arc<FilterNode>>,
        live_counter: Arc<AtomicUsize>,
    }
    impl Drop for FilterNode {
        fn drop(&mut self) {
            self.live_counter.fetch_sub(1, Ordering::SeqCst);
        }
    }
    fn is_descendant_of(mut cur: Option<&Arc<FilterNode>>, anc: Option<&Arc<FilterNode>>) -> bool {
        let Some(a) = anc else { return true };
        while let Some(n) = cur {
            if Arc::ptr_eq(n, a) {
                return true;
            }
            cur = n.prev.as_ref();
        }
        false
    }

    #[test]
    fn seccomp_tsync_append_only_no_uaf() {
        loom::model(|| {
            let proc_inner = Arc::new(Mutex::new(()));
            let t0_seccomp: Arc<Mutex<Option<Arc<FilterNode>>>> = Arc::new(Mutex::new(None));
            let t1_seccomp: Arc<Mutex<Option<Arc<FilterNode>>>> = Arc::new(Mutex::new(None));
            let live_filters = Arc::new(AtomicUsize::new(0));
            let installed_count = Arc::new(AtomicUsize::new(0));

            
            let th0 = {
                let proc_inner = Arc::clone(&proc_inner);
                let t0_seccomp = Arc::clone(&t0_seccomp);
                let t1_seccomp = Arc::clone(&t1_seccomp);
                let live_filters = Arc::clone(&live_filters);
                let installed_count = Arc::clone(&installed_count);
                thread::spawn(move || {
                    let _pi = proc_inner.lock().unwrap();
                    let prev = t0_seccomp.lock().unwrap().clone();
                    let sib = t1_seccomp.lock().unwrap().clone();
                    if !is_descendant_of(prev.as_ref(), sib.as_ref()) {
                        return Err("ESRCH");
                    }
                    live_filters.fetch_add(1, Ordering::SeqCst);
                    installed_count.fetch_add(1, Ordering::SeqCst);
                    let new_flt = Arc::new(FilterNode {
                        id: 1,
                        prev,
                        live_counter: Arc::clone(&live_filters),
                    });
                    *t0_seccomp.lock().unwrap() = Some(Arc::clone(&new_flt));
                    *t1_seccomp.lock().unwrap() = Some(new_flt);
                    Ok(())
                })
            };

            
            let th1 = {
                let proc_inner = Arc::clone(&proc_inner);
                let t1_seccomp = Arc::clone(&t1_seccomp);
                let live_filters = Arc::clone(&live_filters);
                let installed_count = Arc::clone(&installed_count);
                thread::spawn(move || {
                    let _pi = proc_inner.lock().unwrap();
                    let prev = t1_seccomp.lock().unwrap().clone();
                    live_filters.fetch_add(1, Ordering::SeqCst);
                    installed_count.fetch_add(1, Ordering::SeqCst);
                    let new_flt = Arc::new(FilterNode {
                        id: 2,
                        prev,
                        live_counter: Arc::clone(&live_filters),
                    });
                    *t1_seccomp.lock().unwrap() = Some(new_flt);
                })
            };

            let r0 = th0.join().unwrap();
            th1.join().unwrap();

            
            assert_eq!(
                live_filters.load(Ordering::SeqCst),
                installed_count.load(Ordering::SeqCst),
                "a published seccomp filter was freed while threads were alive!"
            );

            
            let t1_head = t1_seccomp.lock().unwrap().clone().expect("t1 must have filter");
            assert_eq!(t1_head.id, 2);
            match r0 {
                Ok(()) => {
                    
                    assert_eq!(t1_head.prev.as_ref().map(|n| n.id), Some(1));
                }
                Err("ESRCH") => {
                    
                    assert!(t1_head.prev.is_none());
                    assert!(t0_seccomp.lock().unwrap().is_none());
                }
                Err(_) => unreachable!(),
            }
        });
    }

    
    
    
    
    
    
    
    #[test]
    fn lazy_br_rwlock_reader_writer_exclusion() {
        let mut b = loom::model::Builder::new();
        b.preemption_bound = Some(3);
        b.check(|| {
            let writer = Arc::new(AtomicU32::new(0));
            let slot0 = Arc::new(AtomicU32::new(0));
            let in_reader = Arc::new(AtomicUsize::new(0));
            let in_writer = Arc::new(AtomicUsize::new(0));

            let t_reader = {
                let writer = Arc::clone(&writer);
                let slot0 = Arc::clone(&slot0);
                let in_reader = Arc::clone(&in_reader);
                let in_writer = Arc::clone(&in_writer);
                thread::spawn(move || {
                    loop {
                        while writer.load(Ordering::Acquire) != 0 {
                            thread::yield_now();
                        }
                        slot0.fetch_add(1, Ordering::SeqCst);
                        loom::sync::atomic::fence(Ordering::SeqCst);
                        if writer.load(Ordering::SeqCst) == 0 {
                            break;
                        }
                        slot0.fetch_sub(1, Ordering::SeqCst);
                    }
                    in_reader.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(in_writer.load(Ordering::SeqCst), 0, "reader overlapped writer!");
                    in_reader.fetch_sub(1, Ordering::SeqCst);
                    slot0.fetch_sub(1, Ordering::Release);
                })
            };

            let t_writer = {
                let writer = Arc::clone(&writer);
                let slot0 = Arc::clone(&slot0);
                let in_reader = Arc::clone(&in_reader);
                let in_writer = Arc::clone(&in_writer);
                thread::spawn(move || {
                    while writer
                        .compare_exchange(0, 1, Ordering::SeqCst, Ordering::Relaxed)
                        .is_err()
                    {
                        thread::yield_now();
                    }
                    loom::sync::atomic::fence(Ordering::SeqCst);
                    while slot0.load(Ordering::SeqCst) != 0 {
                        thread::yield_now();
                    }
                    in_writer.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(in_reader.load(Ordering::SeqCst), 0, "writer overlapped reader!");
                    in_writer.fetch_sub(1, Ordering::SeqCst);
                    writer.store(0, Ordering::Release);
                })
            };

            t_reader.join().unwrap();
            t_writer.join().unwrap();
        });
    }

    
    
    
    
    
    
    #[test]
    fn sleep_rwlock_reader_writer_exclusion_and_no_lost_wakeup() {
        let mut b = loom::model::Builder::new();
        b.preemption_bound = Some(3);
        b.check(|| {
            const WRITER: u32 = u32::MAX;
            let state = Arc::new(AtomicU32::new(0));
            let waiting_writers = Arc::new(AtomicU32::new(0));
            let waiters = Arc::new(AtomicU32::new(0));
            let wake_gen = Arc::new(AtomicU32::new(0));
            let active_readers = Arc::new(AtomicUsize::new(0));
            let active_writers = Arc::new(AtomicUsize::new(0));
            let done = Arc::new(AtomicUsize::new(0));

            let t_reader = {
                let state = Arc::clone(&state);
                let waiting_writers = Arc::clone(&waiting_writers);
                let waiters = Arc::clone(&waiters);
                let wake_gen = Arc::clone(&wake_gen);
                let active_readers = Arc::clone(&active_readers);
                let active_writers = Arc::clone(&active_writers);
                let done = Arc::clone(&done);
                thread::spawn(move || {
                    let try_read = || -> bool {
                        let s = state.load(Ordering::Acquire);
                        s < WRITER - 1
                            && waiting_writers.load(Ordering::Acquire) == 0
                            && state
                                .compare_exchange(s, s + 1, Ordering::Acquire, Ordering::Relaxed)
                                .is_ok()
                    };
                    loop {
                        if try_read() {
                            break;
                        }
                        waiters.fetch_add(1, Ordering::SeqCst);
                        loom::sync::atomic::fence(Ordering::SeqCst);
                        let seen = wake_gen.load(Ordering::SeqCst);
                        if try_read() {
                            waiters.fetch_sub(1, Ordering::Release);
                            break;
                        }
                        while wake_gen.load(Ordering::SeqCst) == seen
                            && (state.load(Ordering::SeqCst) == WRITER
                                || waiting_writers.load(Ordering::SeqCst) != 0)
                        {
                            thread::yield_now();
                        }
                        waiters.fetch_sub(1, Ordering::Release);
                    }
                    active_readers.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(active_writers.load(Ordering::SeqCst), 0);
                    active_readers.fetch_sub(1, Ordering::SeqCst);
                    done.fetch_add(1, Ordering::Relaxed);
                    let prev = state.fetch_sub(1, Ordering::SeqCst);
                    loom::sync::atomic::fence(Ordering::SeqCst);
                    if prev == 1 && waiters.load(Ordering::SeqCst) != 0 {
                        wake_gen.fetch_add(1, Ordering::SeqCst);
                    }
                })
            };

            let t_writer = {
                let state = Arc::clone(&state);
                let waiting_writers = Arc::clone(&waiting_writers);
                let waiters = Arc::clone(&waiters);
                let wake_gen = Arc::clone(&wake_gen);
                let active_readers = Arc::clone(&active_readers);
                let active_writers = Arc::clone(&active_writers);
                let done = Arc::clone(&done);
                thread::spawn(move || {
                    loop {
                        if state
                            .compare_exchange(0, WRITER, Ordering::Acquire, Ordering::Relaxed)
                            .is_ok()
                        {
                            break;
                        }
                        waiting_writers.fetch_add(1, Ordering::SeqCst);
                        waiters.fetch_add(1, Ordering::SeqCst);
                        loom::sync::atomic::fence(Ordering::SeqCst);
                        let seen = wake_gen.load(Ordering::SeqCst);
                        if state
                            .compare_exchange(0, WRITER, Ordering::Acquire, Ordering::Relaxed)
                            .is_ok()
                        {
                            waiting_writers.fetch_sub(1, Ordering::SeqCst);
                            waiters.fetch_sub(1, Ordering::Release);
                            break;
                        }
                        while wake_gen.load(Ordering::SeqCst) == seen
                            && state.load(Ordering::SeqCst) != 0
                        {
                            thread::yield_now();
                        }
                        waiting_writers.fetch_sub(1, Ordering::SeqCst);
                        waiters.fetch_sub(1, Ordering::Release);
                    }
                    assert_eq!(active_writers.fetch_add(1, Ordering::SeqCst), 0);
                    assert_eq!(active_readers.load(Ordering::SeqCst), 0);
                    assert_eq!(active_writers.fetch_sub(1, Ordering::SeqCst), 1);
                    done.fetch_add(1, Ordering::Relaxed);
                    state.store(0, Ordering::SeqCst);
                    loom::sync::atomic::fence(Ordering::SeqCst);
                    if waiters.load(Ordering::SeqCst) != 0 {
                        wake_gen.fetch_add(1, Ordering::SeqCst);
                    }
                })
            };

            t_reader.join().unwrap();
            t_writer.join().unwrap();
            assert_eq!(done.load(Ordering::SeqCst), 2);
        });
    }

    
    
    
    
    
    
    
    #[test]
    fn per_cpu_lockfree_tlb_shootdown_mutual_initiators() {
        let mut b = loom::model::Builder::new();
        b.preemption_bound = Some(3);
        b.check(|| {
            let slot_gen = Arc::new([AtomicU64::new(0), AtomicU64::new(0)]);
            let slot_ack = Arc::new([AtomicU64::new(0), AtomicU64::new(0)]);
            let cpu_work = Arc::new([AtomicU64::new(0), AtomicU64::new(0)]);
            let flushed_gen = Arc::new([AtomicU64::new(0), AtomicU64::new(0)]);

            let run_cpu = |me: usize,
                           peer: usize,
                           my_gen: u64,
                           slot_gen: Arc<[AtomicU64; 2]>,
                           slot_ack: Arc<[AtomicU64; 2]>,
                           cpu_work: Arc<[AtomicU64; 2]>,
                           flushed_gen: Arc<[AtomicU64; 2]>| {
                thread::spawn(move || {
                    let peer_bit = 1u64 << peer;
                    let me_bit = 1u64 << me;
                    
                    slot_gen[me].store(my_gen, Ordering::Relaxed);
                    slot_ack[me].store(peer_bit, Ordering::Release);
                    cpu_work[peer].fetch_or(me_bit, Ordering::SeqCst);
                    loom::sync::atomic::fence(Ordering::SeqCst);

                    
                    loop {
                        
                        let mut w = cpu_work[me].swap(0, Ordering::AcqRel);
                        while w != 0 {
                            let src = w.trailing_zeros() as usize;
                            w &= w - 1;
                            if (slot_ack[src].load(Ordering::Acquire) & me_bit) != 0 {
                                let g = slot_gen[src].load(Ordering::Acquire);
                                flushed_gen[me].store(g, Ordering::Release);
                                slot_ack[src].fetch_and(!me_bit, Ordering::AcqRel);
                            }
                        }
                        if slot_ack[me].load(Ordering::Acquire) == 0 {
                            break;
                        }
                        thread::yield_now();
                    }
                    
                    assert_eq!(flushed_gen[peer].load(Ordering::Acquire), my_gen);
                })
            };

            let t0 = run_cpu(
                0,
                1,
                101,
                Arc::clone(&slot_gen),
                Arc::clone(&slot_ack),
                Arc::clone(&cpu_work),
                Arc::clone(&flushed_gen),
            );
            let t1 = run_cpu(
                1,
                0,
                202,
                Arc::clone(&slot_gen),
                Arc::clone(&slot_ack),
                Arc::clone(&cpu_work),
                Arc::clone(&flushed_gen),
            );
            t0.join().unwrap();
            t1.join().unwrap();
        });
    }
}
