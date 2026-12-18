#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod audio_stream;
mod avdtp_session;
mod avrcp_volume;
mod bt_state;
mod config;
mod driver_bridge;
mod endpoint_name;
mod ioctl;

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use a2dp_codecs::linked_native_backends;
use a2dp_ipc::{IpcRequest, IpcResponse, DEFAULT_TCP_FALLBACK};
use driver_bridge::DriverBridge;
use tracing::{debug, info, warn};

struct DualLogWriter {
    file: Option<Arc<Mutex<File>>>,
}

impl Write for DualLogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = io::stdout().write_all(buf);
        if let Some(ref f) = self.file {
            if let Ok(mut guard) = f.lock() {
                let _ = guard.write_all(buf);
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let _ = io::stdout().flush();
        if let Some(ref f) = self.file {
            if let Ok(mut guard) = f.lock() {
                let _ = guard.flush();
            }
        }
        Ok(())
    }
}

fn open_log_file() -> Option<Arc<Mutex<File>>> {
    let dir = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("OpenA2DP");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("service.log");
    OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .ok()
        .map(|f| Arc::new(Mutex::new(f)))
}

#[cfg(windows)]
fn attach_parent_console_if_present() {
    unsafe {
        let _ = windows_sys::Win32::System::Console::AttachConsole(
            windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
        );
    }
}

#[cfg(not(windows))]
fn attach_parent_console_if_present() {}

fn handle_client(stream: TcpStream, bridge: Arc<Mutex<DriverBridge>>) {
    let peer = stream.peer_addr().ok();
    let mut writer = match stream.try_clone() {
        Ok(s) => s,
        Err(e) => {
            warn!("Failed to clone stream: {e}");
            return;
        }
    };
    let reader = BufReader::new(stream);

    for line in reader.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<IpcRequest>(&line) {
            Ok(req) => process_request(req, &bridge),
            Err(e) => IpcResponse::Error {
                message: format!("Invalid JSON request: {e}"),
            },
        };
        if let Ok(encoded) = serde_json::to_string(&response) {
            let _ = writeln!(writer, "{encoded}");
            let _ = writer.flush();
        }
    }
    debug!("Client disconnected: {:?}", peer);
}

fn process_request(req: IpcRequest, bridge: &Arc<Mutex<DriverBridge>>) -> IpcResponse {
    let mut guard = bridge.lock().unwrap();
    match req {
        IpcRequest::GetStatus => IpcResponse::ServiceStatus {
            running: true,
            driver_connected: guard.is_driver_connected(),
            mock_mode: guard.is_mock(),
        },
        IpcRequest::ListDevices => IpcResponse::Devices {
            devices: guard.list_devices(),
        },
        IpcRequest::ApplySettings(settings) => match guard.apply_settings(settings) {
            Ok((message, reconfigured_live)) => IpcResponse::Applied {
                message,
                reconfigured_live,
            },
            Err(message) => IpcResponse::Error { message },
        },
        IpcRequest::RunDiagnostics { address } => IpcResponse::Diagnostics {
            summary: guard.run_diagnostics(&address),
        },
    }
}

fn main() {
    attach_parent_console_if_present();
    let log_file = open_log_file();
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || DualLogWriter {
            file: log_file.clone(),
        })
        .init();

    let mock_mode = std::env::args().any(|a| a == "--mock");
    let bridge = Arc::new(Mutex::new(DriverBridge::new(mock_mode)));

    // Fast, zero-freeze background monitor (1.5s interval, uses BluetoothGetDeviceInfo — zero RF paging)
    if !mock_mode {
        let watchdog_bridge = Arc::clone(&bridge);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(1500));
            if let Ok(mut guard) = watchdog_bridge.lock() {
                guard.poll_auto_reconnect();
            }
        });
    }

    let listener = match TcpListener::bind(DEFAULT_TCP_FALLBACK) {
        Ok(l) => l,
        Err(e) => {
            warn!("Failed to bind OpenA2DP IPC listener on {}: {e} (another instance already running?)", DEFAULT_TCP_FALLBACK);
            return;
        }
    };
    info!(
        "OpenA2DP service listening on {} (mock_mode={}, driver_connected={})",
        DEFAULT_TCP_FALLBACK,
        mock_mode,
        bridge.lock().unwrap().is_driver_connected()
    );
    info!("Codec backends: {}", linked_native_backends().join(", "));

    for stream in listener.incoming().flatten() {
        let bridge_cloned = Arc::clone(&bridge);
        std::thread::spawn(move || handle_client(stream, bridge_cloned));
    }
}
