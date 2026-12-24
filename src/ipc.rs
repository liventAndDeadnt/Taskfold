use std::sync::{Mutex, OnceLock};
use windows::core::HSTRING;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_PIPE_CONNECTED, HANDLE, HWND, LPARAM,
    WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_INBOUND,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, PostMessageW, ASFW_ANY, WM_APP,
};

pub const PIPE_NAME: &str = r"\\.\pipe\Taskfold_IPC_v1";
const SINGLE_INSTANCE_MUTEX: &str = r"Local\Taskfold_SingleInstance_v1";
pub const WM_TASKFOLD_IPC: u32 = WM_APP + 101;

/// Holds the named OS mutex ensuring only one Taskfold daemon (and one System Tray icon) can ever exist.
pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

/// Attempts to claim single-instance ownership for the Taskfold daemon.
/// Returns `None` if another Taskfold daemon instance is already running.
pub fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    unsafe {
        let name = HSTRING::from(SINGLE_INSTANCE_MUTEX);
        let handle = CreateMutexW(None, false, &name).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(SingleInstanceGuard { handle })
    }
}

#[derive(Debug, Clone)]
pub enum IpcCommand {
    OpenGroup { group_id: String, x: i32, y: i32 },
    ShowManager { group_id: Option<String> },
    Quit,
}

impl IpcCommand {
    pub fn encode(&self) -> String {
        match self {
            IpcCommand::OpenGroup { group_id, x, y } => format!("OPEN\t{}\t{}\t{}", x, y, group_id),
            IpcCommand::ShowManager { group_id } => match group_id {
                Some(id) => format!("MANAGE\t{}", id),
                None => "MANAGE".to_string(),
            },
            IpcCommand::Quit => "QUIT".to_string(),
        }
    }

    pub fn decode(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let mut parts = trimmed.splitn(4, '\t');
        let tag = parts.next()?;
        match tag {
            "OPEN" => {
                let x = parts.next()?.parse::<i32>().ok()?;
                let y = parts.next()?.parse::<i32>().ok()?;
                let group_id = parts.next()?.to_string();
                Some(IpcCommand::OpenGroup { group_id, x, y })
            }
            "MANAGE" => {
                let group_id = parts
                    .next()
                    .map(|s| s.to_string())
                    .filter(|s| !s.is_empty());
                Some(IpcCommand::ShowManager { group_id })
            }
            "QUIT" => Some(IpcCommand::Quit),
            _ => None,
        }
    }
}

static IPC_QUEUE: OnceLock<Mutex<Vec<IpcCommand>>> = OnceLock::new();

fn queue() -> &'static Mutex<Vec<IpcCommand>> {
    IPC_QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn drain_commands() -> Vec<IpcCommand> {
    if let Ok(mut q) = queue().lock() {
        std::mem::take(&mut *q)
    } else {
        Vec::new()
    }
}

/// Attempts to send a command to an already-running Taskfold daemon.
/// Returns true if delivered successfully in a few milliseconds.
pub fn send_command(cmd: &IpcCommand) -> bool {
    send_command_to_pipe(PIPE_NAME, cmd, 3, false)
}

/// Extended retry send used when we already know another daemon owns the single-instance mutex
/// (e.g., it is mid-startup or rotating its Named Pipe instance).
pub fn send_command_with_retry(cmd: &IpcCommand) -> bool {
    send_command_to_pipe(PIPE_NAME, cmd, 20, true)
}

fn send_command_to_pipe(
    pipe_path: &str,
    cmd: &IpcCommand,
    attempts: usize,
    wait_if_missing: bool,
) -> bool {
    let payload = cmd.encode();
    let pipe_name = HSTRING::from(pipe_path);

    unsafe {
        for attempt in 0..attempts {
            // Server creates PIPE_ACCESS_INBOUND (client -> server only), so client MUST open write-only!
            let handle = CreateFileW(
                &pipe_name,
                FILE_GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            );

            match handle {
                Ok(h) if !h.is_invalid() => {
                    let mut written: u32 = 0;
                    let ok = WriteFile(h, Some(payload.as_bytes()), Some(&mut written), None)
                        .is_ok()
                        && written == payload.len() as u32;
                    let _ = FlushFileBuffers(h);
                    let _ = CloseHandle(h);
                    if ok {
                        let _ = AllowSetForegroundWindow(ASFW_ANY);
                    }
                    return ok;
                }
                _ => {
                    if WaitNamedPipeW(&pipe_name, 80).as_bool() {
                        continue;
                    }
                    if wait_if_missing && attempt + 1 < attempts {
                        std::thread::sleep(std::time::Duration::from_millis(35));
                    } else {
                        break;
                    }
                }
            }
        }
    }
    false
}

/// Spawns a lightweight background thread listening on the Named Pipe and waking up the main UI HWND.
pub fn start_server(target_hwnd: HWND) {
    let hwnd_raw = target_hwnd.0 as isize;
    std::thread::spawn(move || {
        let pipe_name = HSTRING::from(PIPE_NAME);
        let mut buf = [0u8; 4096];

        loop {
            unsafe {
                let pipe = CreateNamedPipeW(
                    &pipe_name,
                    PIPE_ACCESS_INBOUND,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    PIPE_UNLIMITED_INSTANCES,
                    4096,
                    4096,
                    0,
                    None,
                );

                if pipe.is_invalid() {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    continue;
                }

                let connected =
                    ConnectNamedPipe(pipe, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED;

                if connected {
                    let mut total = Vec::new();
                    loop {
                        let mut read_bytes: u32 = 0;
                        let res = ReadFile(pipe, Some(&mut buf), Some(&mut read_bytes), None);
                        if res.is_ok() && read_bytes > 0 {
                            total.extend_from_slice(&buf[..read_bytes as usize]);
                            if total.len() >= 4096 {
                                break;
                            }
                        } else {
                            break;
                        }
                    }

                    if let Ok(text) = String::from_utf8(total) {
                        if let Some(cmd) = IpcCommand::decode(&text) {
                            if let Ok(mut q) = queue().lock() {
                                q.push(cmd);
                            }
                            let _ = PostMessageW(
                                HWND(hwnd_raw as *mut _),
                                WM_TASKFOLD_IPC,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                    let _ = DisconnectNamedPipe(pipe);
                }

                let _ = CloseHandle(pipe);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ipc_roundtrip() {
        let cmd = IpcCommand::OpenGroup {
            group_id: "dev-tools-1a2b3".into(),
            x: 640,
            y: 1050,
        };
        let encoded = cmd.encode();
        match IpcCommand::decode(&encoded).unwrap() {
            IpcCommand::OpenGroup { group_id, x, y } => {
                assert_eq!(group_id, "dev-tools-1a2b3");
                assert_eq!(x, 640);
                assert_eq!(y, 1050);
            }
            _ => panic!("wrong decoded variant"),
        }
    }

    #[test]
    fn test_named_pipe_inbound_client_write_delivery() {
        let test_pipe = format!(r"\\.\pipe\Taskfold_IPC_test_{}", std::process::id());
        let pipe_for_srv = test_pipe.clone();

        let srv = std::thread::spawn(move || unsafe {
            let name = HSTRING::from(pipe_for_srv.as_str());
            let pipe = CreateNamedPipeW(
                &name,
                PIPE_ACCESS_INBOUND,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                4096,
                4096,
                0,
                None,
            );
            assert!(!pipe.is_invalid());
            let connected =
                ConnectNamedPipe(pipe, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED;
            assert!(connected);

            let mut buf = [0u8; 256];
            let mut read = 0u32;
            let _ = ReadFile(pipe, Some(&mut buf), Some(&mut read), None);
            let _ = DisconnectNamedPipe(pipe);
            let _ = CloseHandle(pipe);
            String::from_utf8_lossy(&buf[..read as usize]).to_string()
        });

        let sent = send_command_to_pipe(
            &test_pipe,
            &IpcCommand::OpenGroup {
                group_id: "quick-apps".into(),
                x: 500,
                y: 900,
            },
            15,
            true,
        );
        assert!(
            sent,
            "client should connect and write to PIPE_ACCESS_INBOUND server"
        );

        let received = srv.join().unwrap();
        match IpcCommand::decode(&received).expect("valid IPC payload") {
            IpcCommand::OpenGroup { group_id, x, y } => {
                assert_eq!(group_id, "quick-apps");
                assert_eq!(x, 500);
                assert_eq!(y, 900);
            }
            other => panic!("unexpected decoded command: {other:?}"),
        }
    }
}
