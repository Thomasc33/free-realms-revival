//! The client as an ordinary Windows process, inside `sandbox.rs` or without it.
use crate::Result;
use std::{
    os::windows::{
        io::{AsRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::Path,
    process::Command,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, TerminateProcess, WaitForSingleObject,
};

pub(super) struct Running {
    process: OwnedHandle,
    job: Option<OwnedHandle>,
}

impl Running {
    pub fn sandboxed(root: &Path, arguments: &[String]) -> Result<Self> {
        let (process, job) = crate::sandbox::start(root, arguments, &root.join(".sandbox"))?;
        Ok(Self { process, job: Some(job) })
    }

    pub fn plain(executable: &Path, root: &Path, arguments: &[String]) -> Result<Self> {
        let child = Command::new(executable)
            .args(arguments)
            .current_dir(root)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW; no shell/batch execution.
            .spawn()
            .map_err(|_| "Could not start the supplied client. Prepared files and backups were preserved.")?;
        Ok(Self { process: child.into(), job: None })
    }

    /// The exit code once it has ended.
    pub fn ended(&mut self) -> std::io::Result<Option<u32>> {
        let (process, mut code) = (self.process.as_raw_handle(), 0);
        // SAFETY: a live process handle this value owns, and a local for the answer.
        match unsafe { WaitForSingleObject(process, 0) } {
            0x102 => Ok(None), // WAIT_TIMEOUT
            0 if unsafe { GetExitCodeProcess(process, &mut code) } != 0 => Ok(Some(code)),
            _ => Err(std::io::Error::last_os_error()),
        }
    }

    /// End a game nobody waits for any more. A job does that by itself.
    pub fn end(self) {
        if self.job.is_none() {
            // SAFETY: a live handle of a process this value started.
            unsafe { TerminateProcess(self.process.as_raw_handle(), 1) };
        }
    }

    #[cfg(test)]
    pub fn id(&self) -> u32 {
        // SAFETY: a live process handle.
        unsafe { windows_sys::Win32::System::Threading::GetProcessId(self.process.as_raw_handle()) }
    }
}
