use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(crate) struct ShutdownSignal {
    requested: Arc<AtomicBool>,
    registration: signal_hook::SigId,
}

impl ShutdownSignal {
    pub(crate) fn install() -> io::Result<Self> {
        let requested = Arc::new(AtomicBool::new(false));
        let registration =
            signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&requested))?;
        Ok(Self {
            requested,
            registration,
        })
    }

    pub(crate) fn is_requested(&self) -> bool {
        self.requested.load(Ordering::Relaxed)
    }
}

impl Drop for ShutdownSignal {
    fn drop(&mut self) {
        signal_hook::low_level::unregister(self.registration);
    }
}
