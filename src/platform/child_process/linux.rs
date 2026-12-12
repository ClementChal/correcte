use std::{
    io,
    process::{Child, Command, ExitStatus},
};

pub(crate) struct ManagedChild {
    child: Child,
}

impl ManagedChild {
    pub(crate) fn spawn(command: &mut Command) -> io::Result<Self> {
        command.spawn().map(|child| Self { child })
    }

    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    pub(crate) fn id(&self) -> u32 {
        self.child.id()
    }

    pub(crate) fn terminate_and_wait(&mut self) -> io::Result<()> {
        if self.child.try_wait()?.is_none()
            && let Err(error) = self.child.kill()
            && self.child.try_wait()?.is_none()
        {
            return Err(error);
        }

        self.child.wait().map(|_| ())
    }
}

impl Drop for ManagedChild {
    fn drop(&mut self) {
        if let Err(error) = self.terminate_and_wait() {
            log::warn!("child_stop_failed error={:?}", error.kind());
        }
    }
}
