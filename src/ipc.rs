use std::sync::{Mutex, OnceLock};
use windows::core::HSTRING;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_PIPE_CONNECTED, HWND, LPARAM, WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_INBOUND,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const PIPE_NAME: &str = r"\\.\pipe\Taskfold_IPC_v1";
pub const WM_TASKFOLD_IPC: u32 = WM_APP + 101;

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
    let payload = cmd.encode();
    let pipe_name = HSTRING::from(PIPE_NAME);

    unsafe {
        // Brief retry in case the server is rotating pipe instances
        for _ in 0..3 {
            let handle = CreateFileW(
                &pipe_name,
                FILE_GENERIC_WRITE.0 | FILE_GENERIC_READ.0,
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
                    let _ = CloseHandle(h);
                    return ok;
                }
                _ => {
                    if !WaitNamedPipeW(&pipe_name, 80).as_bool() {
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
}
