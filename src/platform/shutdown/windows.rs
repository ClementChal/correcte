use std::io;

pub(crate) struct ShutdownSignal;

impl ShutdownSignal {
    pub(crate) fn install() -> io::Result<Self> {
        Ok(Self)
    }

    pub(crate) fn is_requested(&self) -> bool {
        false
    }
}
