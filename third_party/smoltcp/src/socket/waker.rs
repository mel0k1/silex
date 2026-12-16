use core::task::Waker;


#[derive(Debug)]
pub struct WakerRegistration {
    waker: Option<Waker>,
}

impl WakerRegistration {
    pub const fn new() -> Self {
        Self { waker: None }
    }

    
    pub fn register(&mut self, w: &Waker) {
        match self.waker {
            
            
            
            Some(ref w2) if (w2.will_wake(w)) => {}
            
            
            
            
            _ => self.waker = Some(w.clone()),
        }
    }

    
    
    
    pub fn wake(&mut self) {
        if let Some(w) = &self.waker { w.wake_by_ref() }
    }
}
