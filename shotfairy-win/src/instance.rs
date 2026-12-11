//! `Program`'s single-instance mutex and `SingleInstanceActivation`: a second start asks the
//! running instance to show its strip over the named pipe `ShotFairy.Desktop.Activation.v1.{session}`.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ,
    GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FlushFileBuffers, ReadFile, WriteFile, OPEN_EXISTING, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_MESSAGE, PIPE_WAIT,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};

pub const MUTEX_NAME: &str = "Local\\ShotFairy.Desktop.SingleInstance";
/// Development builds run beside an installed original, so their names differ.
const DEV_SUFFIX: &str = if cfg!(debug_assertions) { ".Dev" } else { "" };
const SHOW_COMMAND: &[u8] = b"SHOW\n";
const ACKNOWLEDGED: u8 = 6;

pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The owned single-instance mutex; released when dropped.
pub struct SingleInstance(HANDLE);

impl SingleInstance {
    /// `None` when another instance already owns the mutex.
    pub fn acquire() -> Option<Self> {
        let name = wide(&format!("{MUTEX_NAME}{DEV_SUFFIX}"));
        let handle = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
        if !handle.is_null() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe { CloseHandle(handle) };
            return None;
        }
        Some(Self(handle))
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

fn pipe_name() -> Vec<u16> {
    let mut session = 0u32;
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    wide(&format!(r"\\.\pipe\ShotFairy.Desktop.Activation.v1.{session}{DEV_SUFFIX}"))
}

/// `SingleInstanceActivation.Start`: serves SHOW requests for the life of the process.
pub fn start_activation_listener(on_show: impl Fn() + Send + 'static) {
    let name = pipe_name();
    let _ = std::thread::Builder::new().name("ShotFairy activation".into()).spawn(move || loop {
        let pipe = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64,
                64,
                0,
                std::ptr::null(),
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        unsafe {
            let connected = ConnectNamedPipe(pipe, std::ptr::null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED;
            if connected {
                let mut command = [0u8; 16];
                let mut read = 0u32;
                let complete = ReadFile(pipe, command.as_mut_ptr(), command.len() as u32, &mut read, std::ptr::null_mut()) != 0;
                if complete && &command[..read as usize] == SHOW_COMMAND {
                    on_show();
                    let mut written = 0u32;
                    WriteFile(pipe, &ACKNOWLEDGED, 1, &mut written, std::ptr::null_mut());
                    FlushFileBuffers(pipe);
                }
            }
            DisconnectNamedPipe(pipe);
            CloseHandle(pipe);
        }
    });
}

/// `SingleInstanceActivation.TryRequestShowAsync`
pub fn request_show(timeout: Duration) -> bool {
    let name = pipe_name();
    let started = Instant::now();
    while started.elapsed() < timeout {
        unsafe {
            let pipe = CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if pipe != INVALID_HANDLE_VALUE {
                let mut written = 0u32;
                let mut answer = 0u8;
                let mut read = 0u32;
                let sent = WriteFile(pipe, SHOW_COMMAND.as_ptr(), SHOW_COMMAND.len() as u32, &mut written, std::ptr::null_mut()) != 0;
                let acknowledged = sent && ReadFile(pipe, &mut answer, 1, &mut read, std::ptr::null_mut()) != 0 && read == 1 && answer == ACKNOWLEDGED;
                CloseHandle(pipe);
                if acknowledged {
                    return true;
                }
            } else {
                match GetLastError() {
                    ERROR_ACCESS_DENIED => return false,
                    ERROR_PIPE_BUSY => {
                        WaitNamedPipeW(name.as_ptr(), 250);
                    }
                    _ => {}
                }
            }
        }
        let remaining = timeout.saturating_sub(started.elapsed());
        std::thread::sleep(remaining.min(Duration::from_millis(60)));
    }
    false
}
