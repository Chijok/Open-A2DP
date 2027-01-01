//! Binary-exact IOCTL + SetupDi multi-device bridge to OpenA2dp.sys (L2CAP)
//! and \\.\OpenA2dpAudio (PortCls WaveRT PCM capture) v0.29 (native 44.1/48/88.2/96 kHz).

pub const OPENA2DP_MAX_L2CAP_PAYLOAD: usize = 1024;
pub const OPENA2DP_MAX_PCM_CHUNK: usize = 3840;

const FILE_DEVICE_OPENA2DP: u32 = 0x8A2D;
const METHOD_BUFFERED: u32 = 0;
const FILE_ANY_ACCESS: u32 = 0;
const FILE_READ_ACCESS: u32 = 1;
const FILE_WRITE_ACCESS: u32 = 2;

const fn ctl_code(device_type: u32, function: u32, method: u32, access: u32) -> u32 {
    (device_type << 16) | (access << 14) | (function << 2) | method
}

pub const IOCTL_OPENA2DP_GET_DEVICE_INFO: u32 =
    ctl_code(FILE_DEVICE_OPENA2DP, 0x800, METHOD_BUFFERED, FILE_READ_ACCESS);
pub const IOCTL_OPENA2DP_OPEN_L2CAP: u32 =
    ctl_code(FILE_DEVICE_OPENA2DP, 0x801, METHOD_BUFFERED, FILE_ANY_ACCESS);
pub const IOCTL_OPENA2DP_CLOSE_L2CAP: u32 =
    ctl_code(FILE_DEVICE_OPENA2DP, 0x802, METHOD_BUFFERED, FILE_ANY_ACCESS);
pub const IOCTL_OPENA2DP_SEND_L2CAP: u32 =
    ctl_code(FILE_DEVICE_OPENA2DP, 0x803, METHOD_BUFFERED, FILE_WRITE_ACCESS);
pub const IOCTL_OPENA2DP_RECV_L2CAP: u32 =
    ctl_code(FILE_DEVICE_OPENA2DP, 0x804, METHOD_BUFFERED, FILE_READ_ACCESS);
pub const IOCTL_OPENA2DP_READ_PCM: u32 =
    ctl_code(FILE_DEVICE_OPENA2DP, 0x805, METHOD_BUFFERED, FILE_READ_ACCESS);

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct DeviceInfoResp {
    pub bt_address: u64,
    pub name: [u8; 248],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct L2capOpenReq {
    pub bt_address: u64,
    pub psm: u16,
    pub out_mtu: u16,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct L2capOpenResp {
    pub channel_handle: u64,
    pub negotiated_out_mtu: u16,
    pub negotiated_in_mtu: u16,
    pub l2cap_response: u16,
    pub l2cap_response_status: u16,
    pub nt_status: i32,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct L2capCloseReq {
    pub channel_handle: u64,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct L2capSendReq {
    pub channel_handle: u64,
    pub payload_length: u32,
    pub payload: [u8; OPENA2DP_MAX_L2CAP_PAYLOAD],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct L2capRecvReq {
    pub channel_handle: u64,
    pub timeout_ms: u32,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct L2capRecvResp {
    pub payload_length: u32,
    pub payload: [u8; OPENA2DP_MAX_L2CAP_PAYLOAD],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct PcmReadReq {
    pub max_bytes: u32,
    pub timeout_ms: u32,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct PcmReadResp {
    pub bytes_read: u32,
    pub stream_running: u32,
    pub data: [u8; OPENA2DP_MAX_PCM_CHUNK],
}

#[derive(Debug, Clone)]
pub struct BoundDeviceInfo {
    pub bt_address: u64,
    pub name: String,
}

#[cfg(windows)]
pub struct KernelDriverHandle {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for KernelDriverHandle {}
#[cfg(windows)]
unsafe impl Sync for KernelDriverHandle {}

#[cfg(windows)]
impl Drop for KernelDriverHandle {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(windows)]
pub struct AudioCaptureHandle {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for AudioCaptureHandle {}
#[cfg(windows)]
unsafe impl Sync for AudioCaptureHandle {}

#[cfg(windows)]
impl Drop for AudioCaptureHandle {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(windows)]
pub fn enumerate_driver_paths() -> Vec<Vec<u16>> {
    use windows_sys::core::GUID;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
        SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
        SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
    };
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;

    const GUID_OPENA2DP: GUID = GUID {
        data1: 0x7b8a2d01,
        data2: 0x4e5f,
        data3: 0x49a1,
        data4: [0x9c, 0x3b, 0x1d, 0x8e, 0x2f, 0x4a, 0x6b, 0x01],
    };

    let mut paths = Vec::new();
    let dev_info = unsafe {
        SetupDiGetClassDevsW(
            &GUID_OPENA2DP,
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if dev_info == INVALID_HANDLE_VALUE as isize || dev_info == 0 {
        return paths;
    }

    let mut idx: u32 = 0;
    loop {
        let mut if_data: SP_DEVICE_INTERFACE_DATA = unsafe { std::mem::zeroed() };
        if_data.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
        let ok = unsafe {
            SetupDiEnumDeviceInterfaces(
                dev_info,
                std::ptr::null(),
                &GUID_OPENA2DP,
                idx,
                &mut if_data,
            )
        };
        if ok == 0 {
            break;
        }
        idx += 1;

        let mut req_size: u32 = 0;
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &if_data,
                std::ptr::null_mut(),
                0,
                &mut req_size,
                std::ptr::null_mut(),
            );
        }
        if req_size < 8 {
            continue;
        }

        let mut buf = vec![0u8; req_size as usize];
        let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        unsafe {
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &if_data,
                detail,
                req_size,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) != 0
            {
                let path_ptr = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
                let mut len = 0usize;
                while *path_ptr.add(len) != 0 {
                    len += 1;
                }
                let mut wide = std::slice::from_raw_parts(path_ptr, len).to_vec();
                wide.push(0);
                paths.push(wide);
            }
        }
    }

    unsafe { SetupDiDestroyDeviceInfoList(dev_info) };
    paths
}

#[cfg(not(windows))]
pub fn enumerate_driver_paths() -> Vec<Vec<u16>> {
    Vec::new()
}

#[cfg(windows)]
fn raw_ioctl_sync<In, Out>(
    handle: windows_sys::Win32::Foundation::HANDLE,
    code: u32,
    input: Option<&In>,
    output: Option<&mut Out>,
) -> Result<u32, String> {
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::IO::DeviceIoControl;

    let (in_ptr, in_len) = match input {
        Some(v) => (v as *const In as *const std::ffi::c_void, std::mem::size_of::<In>() as u32),
        None => (std::ptr::null(), 0),
    };
    let (out_ptr, out_len) = match output {
        Some(v) => (v as *mut Out as *mut std::ffi::c_void, std::mem::size_of::<Out>() as u32),
        None => (std::ptr::null_mut(), 0),
    };

    let mut returned: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            code,
            in_ptr,
            in_len,
            out_ptr,
            out_len,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        return Err(format!("DeviceIoControl(0x{code:08X}) failed (Win32 error {err})"));
    }
    Ok(returned)
}

/// Concurrent (FILE_FLAG_OVERLAPPED) IOCTL helper so AVRCP recv_l2cap and A2DP audio send_l2cap
/// execute in parallel inside OpenA2dp.sys without serializing on the Windows FileObject lock.
#[cfg(windows)]
struct ThreadEvent(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for ThreadEvent {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
thread_local! {
    static IOCTL_EVENT: ThreadEvent = ThreadEvent(unsafe {
        windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 1, 0, std::ptr::null())
    });
}

#[cfg(windows)]
fn raw_ioctl<In, Out>(
    handle: windows_sys::Win32::Foundation::HANDLE,
    code: u32,
    input: Option<&In>,
    output: Option<&mut Out>,
) -> Result<u32, String> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_IO_PENDING};
    use windows_sys::Win32::System::IO::{DeviceIoControl, GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Threading::ResetEvent;

    let (in_ptr, in_len) = match input {
        Some(v) => (v as *const In as *const std::ffi::c_void, std::mem::size_of::<In>() as u32),
        None => (std::ptr::null(), 0),
    };
    let (out_ptr, out_len) = match output {
        Some(v) => (v as *mut Out as *mut std::ffi::c_void, std::mem::size_of::<Out>() as u32),
        None => (std::ptr::null_mut(), 0),
    };

    let event = IOCTL_EVENT.with(|e| e.0);
    if event.is_null() {
        return Err("Thread-local IOCTL event unavailable".into());
    }
    unsafe { ResetEvent(event) };

    let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
    overlapped.hEvent = event;
    let mut returned: u32 = 0;

    let ok = unsafe {
        DeviceIoControl(
            handle,
            code,
            in_ptr,
            in_len,
            out_ptr,
            out_len,
            &mut returned,
            &mut overlapped,
        )
    };

    if ok != 0 {
        Ok(returned)
    } else {
        let err = unsafe { GetLastError() };
        if err == ERROR_IO_PENDING {
            let wait_ok = unsafe { GetOverlappedResult(handle, &overlapped, &mut returned, 1) };
            if wait_ok != 0 {
                Ok(returned)
            } else {
                let err2 = unsafe { GetLastError() };
                Err(format!("DeviceIoControl(0x{code:08X}) failed (Win32 error {err2})"))
            }
        } else {
            Err(format!("DeviceIoControl(0x{code:08X}) failed (Win32 error {err})"))
        }
    }
}

#[cfg(windows)]
impl KernelDriverHandle {
    pub fn open_path(wide_path: &[u16]) -> Result<Self, String> {
        use windows_sys::Win32::Foundation::{
            GetLastError, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ,
            FILE_SHARE_WRITE, OPEN_EXISTING,
        };

        let handle = unsafe {
            CreateFileW(
                wide_path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            let err = unsafe { GetLastError() };
            return Err(format!("CreateFileW failed (Win32 error {err})"));
        }
        Ok(Self { handle })
    }

    pub fn get_device_info(&self) -> Result<BoundDeviceInfo, String> {
        let mut resp = DeviceInfoResp {
            bt_address: 0,
            name: [0u8; 248],
        };
        raw_ioctl::<(), DeviceInfoResp>(self.handle, IOCTL_OPENA2DP_GET_DEVICE_INFO, None, Some(&mut resp))?;
        let nul = resp.name.iter().position(|&b| b == 0).unwrap_or(resp.name.len());
        let name = String::from_utf8_lossy(&resp.name[..nul]).trim().to_string();
        let bt_address = resp.bt_address;
        Ok(BoundDeviceInfo {
            bt_address,
            name: if name.is_empty() {
                format!("Bluetooth A2DP ({bt_address:012x})")
            } else {
                name
            },
        })
    }

    pub fn open_l2cap(&self, bt_address: u64, psm: u16, out_mtu: u16) -> Result<L2capOpenResp, String> {
        let req = L2capOpenReq {
            bt_address,
            psm,
            out_mtu,
        };
        let mut resp = L2capOpenResp {
            channel_handle: 0,
            negotiated_out_mtu: 0,
            negotiated_in_mtu: 0,
            l2cap_response: 0,
            l2cap_response_status: 0,
            nt_status: 0,
        };
        raw_ioctl(self.handle, IOCTL_OPENA2DP_OPEN_L2CAP, Some(&req), Some(&mut resp))?;
        if resp.channel_handle == 0 {
            let nt = resp.nt_status as u32;
            let r = resp.l2cap_response;
            let rs = resp.l2cap_response_status;
            let reason = match r {
                0x0000 => "Success / local stack rejection",
                0x0001 => "Pending",
                0x0002 => "PSM not supported (0x0002)",
                0x0003 => "Security block (0x0003)",
                0x0004 => "No resources available (0x0004 - channel already open/busy)",
                _ => "Unknown L2CAP response",
            };
            return Err(format!(
                "OpenL2cap(PSM 0x{psm:04X}) failed: nt_status=0x{nt:08X}, l2cap_response=0x{r:04X} ({reason}), l2cap_status=0x{rs:04X}"
            ));
        }
        Ok(resp)
    }

    pub fn close_l2cap(&self, channel_handle: u64) -> Result<(), String> {
        let req = L2capCloseReq { channel_handle };
        raw_ioctl::<L2capCloseReq, ()>(self.handle, IOCTL_OPENA2DP_CLOSE_L2CAP, Some(&req), None)?;
        Ok(())
    }

    pub fn send_l2cap(&self, channel_handle: u64, data: &[u8]) -> Result<(), String> {
        if data.len() > OPENA2DP_MAX_L2CAP_PAYLOAD {
            return Err(format!("L2CAP payload too large ({})", data.len()));
        }
        let mut req = L2capSendReq {
            channel_handle,
            payload_length: data.len() as u32,
            payload: [0u8; OPENA2DP_MAX_L2CAP_PAYLOAD],
        };
        req.payload[..data.len()].copy_from_slice(data);
        raw_ioctl::<L2capSendReq, ()>(self.handle, IOCTL_OPENA2DP_SEND_L2CAP, Some(&req), None)?;
        Ok(())
    }

    pub fn recv_l2cap(&self, channel_handle: u64, timeout_ms: u32) -> Result<Vec<u8>, String> {
        let req = L2capRecvReq {
            channel_handle,
            timeout_ms,
        };
        let mut resp = L2capRecvResp {
            payload_length: 0,
            payload: [0u8; OPENA2DP_MAX_L2CAP_PAYLOAD],
        };
        raw_ioctl(self.handle, IOCTL_OPENA2DP_RECV_L2CAP, Some(&req), Some(&mut resp))?;
        let len = (resp.payload_length as usize).min(OPENA2DP_MAX_L2CAP_PAYLOAD);
        Ok(resp.payload[..len].to_vec())
    }
}

#[cfg(windows)]
impl AudioCaptureHandle {
    pub fn open() -> Result<Self, String> {
        use windows_sys::Win32::Foundation::{
            GetLastError, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };

        let wide: Vec<u16> = "\\\\.\\OpenA2dpAudio\0".encode_utf16().collect();
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "Cannot open \\\\.\\OpenA2dpAudio (Win32 error {err}). Run audio-driver\\build_and_install_audio.ps1 first."
            ));
        }
        Ok(Self { handle })
    }

    /// Reads captured PCM bytes alongside `(running, capture_sample_rate_hz)`.
    /// Backward compatible with older 48 kHz-only OpenA2dpAudio.sys (defaults `0 => 48000`).
    pub fn read_pcm(&self, max_bytes: u32, timeout_ms: u32) -> Result<(Vec<u8>, bool, u32), String> {
        let req = PcmReadReq {
            max_bytes: max_bytes.min(OPENA2DP_MAX_PCM_CHUNK as u32),
            timeout_ms,
        };
        let mut resp = PcmReadResp {
            bytes_read: 0,
            stream_running: 0,
            data: [0u8; OPENA2DP_MAX_PCM_CHUNK],
        };
        raw_ioctl_sync(self.handle, IOCTL_OPENA2DP_READ_PCM, Some(&req), Some(&mut resp))?;
        let len = (resp.bytes_read as usize).min(OPENA2DP_MAX_PCM_CHUNK);
        let flags = resp.stream_running;
        let running = (flags & 1) != 0;
        let raw_hz = flags >> 8;
        let capture_hz = if raw_hz >= 8_000 { raw_hz } else { 48_000 };
        Ok((resp.data[..len].to_vec(), running, capture_hz))
    }
}

#[cfg(not(windows))]
pub struct KernelDriverHandle;
#[cfg(not(windows))]
pub struct AudioCaptureHandle;

#[cfg(not(windows))]
impl KernelDriverHandle {
    pub fn open_path(_wide_path: &[u16]) -> Result<Self, String> { Err("Unsupported OS".into()) }
    pub fn get_device_info(&self) -> Result<BoundDeviceInfo, String> { Err("Unsupported OS".into()) }
    pub fn open_l2cap(&self, _bt_address: u64, _psm: u16, _out_mtu: u16) -> Result<L2capOpenResp, String> { Err("Unsupported OS".into()) }
    pub fn close_l2cap(&self, _channel_handle: u64) -> Result<(), String> { Ok(()) }
    pub fn send_l2cap(&self, _channel_handle: u64, _data: &[u8]) -> Result<(), String> { Err("Unsupported OS".into()) }
    pub fn recv_l2cap(&self, _channel_handle: u64, _timeout_ms: u32) -> Result<Vec<u8>, String> { Err("Unsupported OS".into()) }
}

#[cfg(not(windows))]
impl AudioCaptureHandle {
    pub fn open() -> Result<Self, String> { Err("Unsupported OS".into()) }
    pub fn read_pcm(&self, _max_bytes: u32, _timeout_ms: u32) -> Result<(Vec<u8>, bool, u32), String> { Err("Unsupported OS".into()) }
}
