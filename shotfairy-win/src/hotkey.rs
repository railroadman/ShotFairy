//! `WindowsGlobalHotkeyService`: `RegisterHotKey` on a dedicated thread whose message queue
//! receives `WM_HOTKEY`. Registration calls are marshalled to that thread.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;

use shotfairy_core::hotkeys::HotkeyGesture;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_APP, WM_HOTKEY, WM_QUIT};

use crate::error::last_error;
use crate::{WinError, WinResult};

const WM_COMMAND_READY: u32 = WM_APP + 1;

enum Command {
    Register { id: String, gesture: HotkeyGesture, reply: Sender<WinResult<()>> },
    Unregister { id: String },
}

pub struct GlobalHotkeyService {
    thread_id: u32,
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl GlobalHotkeyService {
    /// Starts the hotkey thread. `on_pressed` runs on that thread with the registered id.
    pub fn start(on_pressed: impl Fn(&str) + Send + 'static) -> WinResult<Self> {
        let (commands, receiver) = channel();
        let (ready_tx, ready_rx) = channel();
        let thread = std::thread::Builder::new()
            .name("ShotFairy hotkeys".into())
            .spawn(move || run(receiver, ready_tx, on_pressed))?;
        let thread_id = ready_rx.recv().map_err(|_| WinError::InvalidOperation("The hotkey thread did not start.".into()))?;
        Ok(Self { thread_id, commands, thread: Some(thread) })
    }

    pub fn register(&self, id: &str, gesture: HotkeyGesture) -> WinResult<()> {
        if id.trim().is_empty() {
            return Err(WinError::InvalidOperation("A hotkey id is required.".into()));
        }
        let (reply, response) = channel();
        self.send(Command::Register { id: id.to_owned(), gesture, reply })?;
        response.recv().map_err(|_| WinError::InvalidOperation("The hotkey thread stopped.".into()))?
    }

    pub fn unregister(&self, id: &str) {
        let _ = self.send(Command::Unregister { id: id.to_owned() });
    }

    fn send(&self, command: Command) -> WinResult<()> {
        self.commands.send(command).map_err(|_| WinError::InvalidOperation("The hotkey thread stopped.".into()))?;
        if unsafe { PostThreadMessageW(self.thread_id, WM_COMMAND_READY, 0, 0) } == 0 {
            return Err(last_error("Could not reach the hotkey thread."));
        }
        Ok(())
    }
}

impl Drop for GlobalHotkeyService {
    fn drop(&mut self) {
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(receiver: Receiver<Command>, ready: Sender<u32>, on_pressed: impl Fn(&str)) {
    let mut ids_by_name: HashMap<String, i32> = HashMap::new();
    let mut names_by_id: HashMap<i32, String> = HashMap::new();
    let mut next_id = 0x4000;
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        // Creates the thread's message queue before anyone posts to it.
        PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let _ = ready.send(GetCurrentThreadId());
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            match message.message {
                WM_HOTKEY => {
                    if let Some(name) = names_by_id.get(&(message.wParam as i32)) {
                        on_pressed(name);
                    }
                }
                WM_COMMAND_READY => {
                    while let Ok(command) = receiver.try_recv() {
                        match command {
                            Command::Register { id, gesture, reply } => {
                                let result = if ids_by_name.contains_key(&id) {
                                    Err(WinError::InvalidOperation(format!("Hotkey '{id}' is already registered.")))
                                } else if RegisterHotKey(std::ptr::null_mut(), next_id, gesture.modifiers.0, gesture.virtual_key as u32) == 0 {
                                    Err(last_error(format!("Could not register global hotkey '{id}'.")))
                                } else {
                                    ids_by_name.insert(id.clone(), next_id);
                                    names_by_id.insert(next_id, id);
                                    next_id += 1;
                                    Ok(())
                                };
                                let _ = reply.send(result);
                            }
                            Command::Unregister { id } => {
                                if let Some(number) = ids_by_name.remove(&id) {
                                    names_by_id.remove(&number);
                                    UnregisterHotKey(std::ptr::null_mut(), number);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        for number in names_by_id.keys() {
            UnregisterHotKey(std::ptr::null_mut(), *number);
        }
    }
}
