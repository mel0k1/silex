










use crate::{
    rand::Rand,
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub(crate) struct TrickleTimer {
    i_min: u32,
    i_max: u32,
    k: usize,

    i: Duration,
    t: Duration,
    t_exp: Instant,
    i_exp: Instant,
    counter: usize,
}

impl TrickleTimer {
    
    
    
    
    
    
    
    
    
    
    pub(crate) fn default(now: Instant, rand: &mut Rand) -> Self {
        use super::consts::{
            DEFAULT_DIO_INTERVAL_DOUBLINGS, DEFAULT_DIO_INTERVAL_MIN,
            DEFAULT_DIO_REDUNDANCY_CONSTANT,
        };

        Self::new(
            DEFAULT_DIO_INTERVAL_MIN,
            DEFAULT_DIO_INTERVAL_MIN + DEFAULT_DIO_INTERVAL_DOUBLINGS,
            DEFAULT_DIO_REDUNDANCY_CONSTANT,
            now,
            rand,
        )
    }

    
    pub(crate) fn new(i_min: u32, i_max: u32, k: usize, now: Instant, rand: &mut Rand) -> Self {
        let mut timer = Self {
            i_min,
            i_max,
            k,
            i: Duration::ZERO,
            t: Duration::ZERO,
            t_exp: Instant::ZERO,
            i_exp: Instant::ZERO,
            counter: 0,
        };

        timer.i = Duration::from_millis(2u32.pow(timer.i_min) as u64);
        timer.i_exp = now + timer.i;
        timer.counter = 0;

        timer.set_t(now, rand);

        timer
    }

    
    
    pub(crate) fn poll(&mut self, now: Instant, rand: &mut Rand) -> bool {
        let can_transmit = self.can_transmit() && self.t_expired(now);

        if can_transmit {
            self.set_t(now, rand);
        }

        if self.i_expired(now) {
            self.expire(now, rand);
        }

        can_transmit
    }

    
    
    pub(crate) fn poll_at(&self) -> Instant {
        self.t_exp.min(self.i_exp)
    }

    
    
    pub(crate) fn hear_consistent(&mut self) {
        self.counter += 1;
    }

    
    
    pub(crate) fn hear_inconsistency(&mut self, now: Instant, rand: &mut Rand) {
        let i = Duration::from_millis(2u32.pow(self.i_min) as u64);
        if self.i > i {
            self.reset(i, now, rand);
        }
    }

    
    
    pub(crate) fn can_transmit(&self) -> bool {
        self.k != 0 && self.counter < self.k
    }

    
    fn expire(&mut self, now: Instant, rand: &mut Rand) {
        let max_interval = Duration::from_millis(2u32.pow(self.i_max) as u64);
        let i = if self.i >= max_interval {
            max_interval
        } else {
            self.i + self.i
        };

        self.reset(i, now, rand);
    }

    pub(crate) fn reset(&mut self, i: Duration, now: Instant, rand: &mut Rand) {
        self.i = i;
        self.i_exp = now + self.i;
        self.counter = 0;
        self.set_t(now, rand);
    }

    pub(crate) const fn max_expiration(&self) -> Duration {
        Duration::from_millis(2u32.pow(self.i_max) as u64)
    }

    pub(crate) const fn min_expiration(&self) -> Duration {
        Duration::from_millis(2u32.pow(self.i_min) as u64)
    }

    fn set_t(&mut self, now: Instant, rand: &mut Rand) {
        let t = Duration::from_micros(
            self.i.total_micros() / 2
                + (rand.rand_u32() as u64
                    % (self.i.total_micros() - self.i.total_micros() / 2 + 1)),
        );

        self.t = t;
        self.t_exp = now + t;
    }

    fn t_expired(&self, now: Instant) -> bool {
        now >= self.t_exp
    }

    fn i_expired(&self, now: Instant) -> bool {
        now >= self.i_exp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trickle_timer_intervals() {
        let mut rand = Rand::new(1234);
        let mut now = Instant::ZERO;
        let mut trickle = TrickleTimer::default(now, &mut rand);

        let mut previous_i = trickle.i;

        while now <= Instant::from_secs(100_000) {
            trickle.poll(now, &mut rand);

            if now < Instant::ZERO + trickle.max_expiration() {
                
                assert!(trickle.i / 2 < trickle.t);
                assert!(trickle.i > trickle.t);
            }

            if previous_i != trickle.i {
                
                assert_eq!(previous_i * 2, trickle.i);
                assert_eq!(trickle.counter, 0);
                previous_i = trickle.i;
            }

            now += Duration::from_millis(100);
        }
    }

    #[test]
    fn trickle_timer_hear_inconsistency() {
        let mut rand = Rand::new(1234);
        let mut now = Instant::ZERO;
        let mut trickle = TrickleTimer::default(now, &mut rand);

        trickle.counter = 1;

        while now <= Instant::from_secs(10_000) {
            trickle.poll(now, &mut rand);

            if now < trickle.i_exp && now < Instant::ZERO + trickle.min_expiration() {
                assert_eq!(trickle.counter, 1);
            } else {
                
                assert_eq!(trickle.counter, 0);
            }

            if now == Instant::from_secs(10) {
                
                trickle.counter = 1;

                assert_eq!(trickle.counter, 1);

                trickle.hear_inconsistency(now, &mut rand);

                assert_eq!(trickle.counter, 0);
                assert_eq!(trickle.i, trickle.min_expiration());
            }

            now += Duration::from_millis(100);
        }
    }

    #[test]
    fn trickle_timer_hear_consistency() {
        let mut rand = Rand::new(1234);
        let mut now = Instant::ZERO;
        let mut trickle = TrickleTimer::default(now, &mut rand);

        trickle.counter = 1;

        let mut transmit_counter = 0;

        while now <= Instant::from_secs(10_000) {
            trickle.hear_consistent();

            if trickle.poll(now, &mut rand) {
                transmit_counter += 1;
            }

            if now == Instant::from_secs(10_000) {
                use super::super::consts::{
                    DEFAULT_DIO_INTERVAL_DOUBLINGS, DEFAULT_DIO_REDUNDANCY_CONSTANT,
                };
                assert!(!trickle.poll(now, &mut rand));
                assert!(trickle.counter > DEFAULT_DIO_REDUNDANCY_CONSTANT);
                
                
                assert_eq!(transmit_counter, 0);
            }

            now += Duration::from_millis(100);
        }
    }
}
