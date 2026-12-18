//! Instant (<0.1 ms) Bluetooth ACL connection state check via BluetoothAPIs.dll!BluetoothGetDeviceInfo.
//! Prevents 5-second L2CAP paging timeouts and Windows Bluetooth Control Center freezes.

#[cfg(windows)]
pub fn is_bt_device_connected(bt_address: u64) -> bool {
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    #[repr(C)]
    struct BluetoothDeviceInfo {
        dw_size: u32,
        address: u64,
        ul_class_of_device: u32,
        f_connected: i32,
        f_remembered: i32,
        f_authenticated: i32,
        st_last_seen: [u16; 8],
        st_last_used: [u16; 8],
        sz_name: [u16; 248],
    }

    type FnBluetoothGetDeviceInfo =
        unsafe extern "system" fn(*mut c_void, *mut BluetoothDeviceInfo) -> u32;

    static FN_PTR: OnceLock<Option<FnBluetoothGetDeviceInfo>> = OnceLock::new();
    let func = *FN_PTR.get_or_init(|| unsafe {
        let wide: Vec<u16> = "BluetoothAPIs.dll\0".encode_utf16().collect();
        let hmod = LoadLibraryW(wide.as_ptr());
        if hmod.is_null() {
            return None;
        }
        let proc = GetProcAddress(hmod, b"BluetoothGetDeviceInfo\0".as_ptr());
        proc.map(|p| std::mem::transmute::<_, FnBluetoothGetDeviceInfo>(p))
    });

    let Some(get_info) = func else {
        return true; // fallback if DLL unavailable
    };

    let mut info = BluetoothDeviceInfo {
        dw_size: std::mem::size_of::<BluetoothDeviceInfo>() as u32,
        address: bt_address,
        ul_class_of_device: 0,
        f_connected: 0,
        f_remembered: 0,
        f_authenticated: 0,
        st_last_seen: [0; 8],
        st_last_used: [0; 8],
        sz_name: [0; 248],
    };

    let rc = unsafe { get_info(ptr::null_mut(), &mut info) };
    rc == 0 && info.f_connected != 0
}

#[cfg(not(windows))]
pub fn is_bt_device_connected(_bt_address: u64) -> bool {
    false
}
