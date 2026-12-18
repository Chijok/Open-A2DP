use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

use a2dp_ipc::{IpcRequest, IpcResponse, DEFAULT_TCP_FALLBACK};

pub fn send_request(req: &IpcRequest) -> Result<IpcResponse, String> {
    let mut stream = TcpStream::connect_timeout(
        &DEFAULT_TCP_FALLBACK.parse().unwrap(),
        Duration::from_millis(500),
    )
    .map_err(|e| format!("Service offline ({e})"))?;

    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let payload = serde_json::to_string(req).map_err(|e| e.to_string())?;
    writeln!(stream, "{payload}").map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    serde_json::from_str::<IpcResponse>(&line).map_err(|e| format!("Bad IPC response: {e}"))
}
