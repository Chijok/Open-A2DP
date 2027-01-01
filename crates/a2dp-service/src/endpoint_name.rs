//! Manages the Windows "OpenA2DP Audio" Core Audio endpoint:
//!   - Auto-hide (disable) when Bluetooth headphones are physically disconnected
//!   - Auto-show (enable), rename to active headphones' name, set Headphones icon & default output
//!   - Auto-switch Windows endpoint sample rate (44.1 / 48 / 88.2 / 96 kHz) via IPolicyConfig::SetDeviceFormat
//!   - Read/write Windows endpoint volume & mute via IAudioEndpointVolume

#[cfg(windows)]
mod win_impl {
    use std::ffi::c_void;
    use std::ptr;
    use tracing::{info, warn};
    use windows_sys::core::GUID;
    use windows_sys::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID {
        data1: 0xBCDE0395,
        data2: 0xE52F,
        data3: 0x467C,
        data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
    };
    const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID {
        data1: 0xA95664D2,
        data2: 0x9614,
        data3: 0x4F35,
        data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
    };
    const CLSID_POLICY_CONFIG: GUID = GUID {
        data1: 0x870AF99C,
        data2: 0x171D,
        data3: 0x4F9E,
        data4: [0xAF, 0x0D, 0xE6, 0x3D, 0xF4, 0x0C, 0x2B, 0xC9],
    };
    const IID_IPOLICY_CONFIG: GUID = GUID {
        data1: 0xF8679F50,
        data2: 0x850A,
        data3: 0x41CF,
        data4: [0x9C, 0x72, 0x43, 0x0F, 0x29, 0x02, 0x90, 0xC8],
    };
    const IID_IAUDIO_ENDPOINT_VOLUME: GUID = GUID {
        data1: 0x5CDF2C82,
        data2: 0x841E,
        data3: 0x4546,
        data4: [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A],
    };
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID = GUID {
        data1: 0x00000003,
        data2: 0x0000,
        data3: 0x0010,
        data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
    };

    #[repr(C, packed)]
    #[derive(Clone, Copy)]
    struct WaveFormatEx {
        w_format_tag: u16,
        n_channels: u16,
        n_samples_per_sec: u32,
        n_avg_bytes_per_sec: u32,
        n_block_align: u16,
        w_bits_per_sample: u16,
        cb_size: u16,
    }

    #[repr(C, packed)]
    #[derive(Clone, Copy)]
    struct WaveFormatExtensible {
        format: WaveFormatEx,
        w_valid_bits_per_sample: u16,
        dw_channel_mask: u32,
        sub_format: GUID,
    }

    #[repr(C)]
    struct PropertyKey {
        fmtid: GUID,
        pid: u32,
    }

    const PKEY_DEVICE_INTERFACE_FRIENDLY_NAME: PropertyKey = PropertyKey {
        fmtid: GUID {
            data1: 0x026E516E,
            data2: 0xB814,
            data3: 0x414B,
            data4: [0x83, 0xCD, 0x85, 0x6D, 0x6F, 0xEF, 0x48, 0x22],
        },
        pid: 2,
    };

    const PKEY_DEVICE_DESC: PropertyKey = PropertyKey {
        fmtid: GUID {
            data1: 0xA45C254E,
            data2: 0xDF1C,
            data3: 0x4EFD,
            data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
        },
        pid: 2,
    };

    const PKEY_DEVICE_CLASS_ICON_PATH: PropertyKey = PropertyKey {
        fmtid: GUID {
            data1: 0x259ABFFC,
            data2: 0x50A7,
            data3: 0x47CE,
            data4: [0xAF, 0x08, 0x68, 0xC9, 0xA7, 0xD7, 0x33, 0x66],
        },
        pid: 12,
    };

    #[repr(C)]
    struct PropVariant {
        vt: u16,
        r1: u16,
        r2: u16,
        r3: u16,
        ptr_val: *const u16,
        pad: usize,
    }

    const VT_LPWSTR: u16 = 31;
    const E_RENDER: u32 = 0;
    const DEVICE_STATE_ACTIVE: u32 = 1;
    const DEVICE_STATE_DISABLED: u32 = 2;
    const STGM_READ: u32 = 0;

    unsafe fn com_release(obj: *mut c_void) {
        if !obj.is_null() {
            let vtbl = *(obj as *const *const *const c_void);
            let release: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
            release(obj);
        }
    }

    unsafe fn wide_to_string(ptr: *const u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }

    /// Enumerates ALL OpenA2DP Audio render endpoints (active or disabled) and calls `f(device, endpoint_id, friendly_desc)`.
    fn for_each_opena2dp_endpoint<F: FnMut(*mut c_void, *const u16, &str)>(
        state_mask: u32,
        mut f: F,
    ) {
        unsafe {
            let hr_init = CoInitializeEx(ptr::null(), COINIT_MULTITHREADED as u32);
            let did_init = hr_init >= 0;

            let mut enumerator: *mut c_void = ptr::null_mut();
            if CoCreateInstance(
                &CLSID_MM_DEVICE_ENUMERATOR,
                ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut enumerator,
            ) >= 0
                && !enumerator.is_null()
            {
                let enum_vtbl = *(enumerator as *const *const *const c_void);
                let enum_endpoints: extern "system" fn(
                    *mut c_void,
                    u32,
                    u32,
                    *mut *mut c_void,
                ) -> i32 = std::mem::transmute(*enum_vtbl.add(3));

                let mut collection: *mut c_void = ptr::null_mut();
                if enum_endpoints(enumerator, E_RENDER, state_mask, &mut collection) >= 0
                    && !collection.is_null()
                {
                    let col_vtbl = *(collection as *const *const *const c_void);
                    let get_count: extern "system" fn(*mut c_void, *mut u32) -> i32 =
                        std::mem::transmute(*col_vtbl.add(3));
                    let get_item: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                        std::mem::transmute(*col_vtbl.add(4));

                    let mut count: u32 = 0;
                    if get_count(collection, &mut count) >= 0 {
                        for i in 0..count {
                            let mut device: *mut c_void = ptr::null_mut();
                            if get_item(collection, i, &mut device) < 0 || device.is_null() {
                                continue;
                            }

                            let dev_vtbl = *(device as *const *const *const c_void);
                            let open_store: extern "system" fn(
                                *mut c_void,
                                u32,
                                *mut *mut c_void,
                            ) -> i32 = std::mem::transmute(*dev_vtbl.add(4));
                            let get_id: extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
                                std::mem::transmute(*dev_vtbl.add(5));

                            let mut is_opena2dp = false;
                            let mut desc_str = String::new();
                            let mut store: *mut c_void = ptr::null_mut();
                            if open_store(device, STGM_READ, &mut store) >= 0 && !store.is_null() {
                                let st_vtbl = *(store as *const *const *const c_void);
                                let get_val: extern "system" fn(
                                    *mut c_void,
                                    *const PropertyKey,
                                    *mut PropVariant,
                                ) -> i32 = std::mem::transmute(*st_vtbl.add(5));

                                let mut pv: PropVariant = std::mem::zeroed();
                                if get_val(store, &PKEY_DEVICE_INTERFACE_FRIENDLY_NAME, &mut pv)
                                    >= 0
                                    && pv.vt == VT_LPWSTR
                                    && !pv.ptr_val.is_null()
                                {
                                    if wide_to_string(pv.ptr_val).contains("OpenA2DP") {
                                        is_opena2dp = true;
                                    }
                                    CoTaskMemFree(pv.ptr_val as *const c_void);
                                }
                                if is_opena2dp {
                                    let mut pv_desc: PropVariant = std::mem::zeroed();
                                    if get_val(store, &PKEY_DEVICE_DESC, &mut pv_desc) >= 0
                                        && pv_desc.vt == VT_LPWSTR
                                        && !pv_desc.ptr_val.is_null()
                                    {
                                        desc_str = wide_to_string(pv_desc.ptr_val);
                                        CoTaskMemFree(pv_desc.ptr_val as *const c_void);
                                    }
                                }
                                com_release(store);
                            }

                            if is_opena2dp {
                                let mut id_ptr: *mut u16 = ptr::null_mut();
                                if get_id(device, &mut id_ptr) >= 0 && !id_ptr.is_null() {
                                    f(device, id_ptr, &desc_str);
                                    CoTaskMemFree(id_ptr as *const c_void);
                                }
                            }
                            com_release(device);
                        }
                    }
                    com_release(collection);
                }
                com_release(enumerator);
            }

            if did_init {
                CoUninitialize();
            }
        }
    }

    /// Finds the first OpenA2DP Audio render endpoint (active or disabled) and runs `f(device, endpoint_id)`.
    fn with_opena2dp_endpoint<R, F: FnOnce(*mut c_void, *const u16) -> R>(
        state_mask: u32,
        f: F,
    ) -> Option<R> {
        unsafe {
            let hr_init = CoInitializeEx(ptr::null(), COINIT_MULTITHREADED as u32);
            let did_init = hr_init >= 0;

            let mut result = None;
            let mut enumerator: *mut c_void = ptr::null_mut();
            if CoCreateInstance(
                &CLSID_MM_DEVICE_ENUMERATOR,
                ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut enumerator,
            ) >= 0
                && !enumerator.is_null()
            {
                let enum_vtbl = *(enumerator as *const *const *const c_void);
                let enum_endpoints: extern "system" fn(
                    *mut c_void,
                    u32,
                    u32,
                    *mut *mut c_void,
                ) -> i32 = std::mem::transmute(*enum_vtbl.add(3));

                let mut collection: *mut c_void = ptr::null_mut();
                if enum_endpoints(enumerator, E_RENDER, state_mask, &mut collection) >= 0
                    && !collection.is_null()
                {
                    let col_vtbl = *(collection as *const *const *const c_void);
                    let get_count: extern "system" fn(*mut c_void, *mut u32) -> i32 =
                        std::mem::transmute(*col_vtbl.add(3));
                    let get_item: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                        std::mem::transmute(*col_vtbl.add(4));

                    let mut count: u32 = 0;
                    if get_count(collection, &mut count) >= 0 {
                        for i in 0..count {
                            let mut device: *mut c_void = ptr::null_mut();
                            if get_item(collection, i, &mut device) < 0 || device.is_null() {
                                continue;
                            }

                            let dev_vtbl = *(device as *const *const *const c_void);
                            let open_store: extern "system" fn(
                                *mut c_void,
                                u32,
                                *mut *mut c_void,
                            ) -> i32 = std::mem::transmute(*dev_vtbl.add(4));
                            let get_id: extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
                                std::mem::transmute(*dev_vtbl.add(5));

                            let mut is_opena2dp = false;
                            let mut store: *mut c_void = ptr::null_mut();
                            if open_store(device, STGM_READ, &mut store) >= 0 && !store.is_null() {
                                let st_vtbl = *(store as *const *const *const c_void);
                                let get_val: extern "system" fn(
                                    *mut c_void,
                                    *const PropertyKey,
                                    *mut PropVariant,
                                ) -> i32 = std::mem::transmute(*st_vtbl.add(5));

                                let mut pv: PropVariant = std::mem::zeroed();
                                if get_val(store, &PKEY_DEVICE_INTERFACE_FRIENDLY_NAME, &mut pv)
                                    >= 0
                                    && pv.vt == VT_LPWSTR
                                    && !pv.ptr_val.is_null()
                                {
                                    if wide_to_string(pv.ptr_val).contains("OpenA2DP") {
                                        is_opena2dp = true;
                                    }
                                    CoTaskMemFree(pv.ptr_val as *const c_void);
                                }
                                com_release(store);
                            }

                            if is_opena2dp {
                                let mut id_ptr: *mut u16 = ptr::null_mut();
                                if get_id(device, &mut id_ptr) >= 0 && !id_ptr.is_null() {
                                    result = Some(f(device, id_ptr));
                                    CoTaskMemFree(id_ptr as *const c_void);
                                }
                                com_release(device);
                                break;
                            }
                            com_release(device);
                        }
                    }
                    com_release(collection);
                }
                com_release(enumerator);
            }

            if did_init {
                CoUninitialize();
            }
            result
        }
    }

    /// Switches the active Windows "OpenA2DP Audio" endpoint format to `sample_rate_hz`
    /// (44100 / 48000 / 88200 / 96000 Hz, 16-bit stereo) so WASAPI Shared Mode matches
    /// the Bluetooth codec rate 1:1 with zero resampling.
    pub fn set_endpoint_sample_rate(sample_rate_hz: u32) -> bool {
        if !matches!(sample_rate_hz, 44_100 | 48_000 | 88_200 | 96_000) {
            return false;
        }
        with_opena2dp_endpoint(DEVICE_STATE_ACTIVE, |_device, id_ptr| unsafe {
            let mut policy: *mut c_void = ptr::null_mut();
            if CoCreateInstance(
                &CLSID_POLICY_CONFIG,
                ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IPOLICY_CONFIG,
                &mut policy,
            ) < 0
                || policy.is_null()
            {
                return false;
            }

            let vtbl = *(policy as *const *const *const c_void);
            // IPolicyConfig vtable: 3 = GetMixFormat, 4 = GetDeviceFormat, 6 = SetDeviceFormat
            let get_mix_fmt: extern "system" fn(
                *mut c_void,
                *const u16,
                *mut *mut WaveFormatEx,
            ) -> i32 = std::mem::transmute(*vtbl.add(3));
            let get_dev_fmt: extern "system" fn(
                *mut c_void,
                *const u16,
                i32,
                *mut *mut WaveFormatEx,
            ) -> i32 = std::mem::transmute(*vtbl.add(4));
            let set_dev_fmt: extern "system" fn(
                *mut c_void,
                *const u16,
                *const WaveFormatEx,
                *const WaveFormatEx,
            ) -> i32 = std::mem::transmute(*vtbl.add(6));

            let mut cur_dev_fmt: *mut WaveFormatEx = ptr::null_mut();
            let got_dev = get_dev_fmt(policy, id_ptr, 0, &mut cur_dev_fmt) >= 0 && !cur_dev_fmt.is_null();
            if got_dev {
                let cur_rate = ptr::addr_of!((*cur_dev_fmt).n_samples_per_sec).read_unaligned();
                if cur_rate == sample_rate_hz {
                    CoTaskMemFree(cur_dev_fmt as *const c_void);
                    com_release(policy);
                    return true;
                }
                let blk = ptr::addr_of!((*cur_dev_fmt).n_block_align).read_unaligned() as u32;
                ptr::addr_of_mut!((*cur_dev_fmt).n_samples_per_sec).write_unaligned(sample_rate_hz);
                ptr::addr_of_mut!((*cur_dev_fmt).n_avg_bytes_per_sec)
                    .write_unaligned(sample_rate_hz.saturating_mul(blk.max(4)));
            }

            let mut cur_mix_fmt: *mut WaveFormatEx = ptr::null_mut();
            let got_mix = get_mix_fmt(policy, id_ptr, &mut cur_mix_fmt) >= 0 && !cur_mix_fmt.is_null();
            if got_mix {
                let blk = ptr::addr_of!((*cur_mix_fmt).n_block_align).read_unaligned() as u32;
                ptr::addr_of_mut!((*cur_mix_fmt).n_samples_per_sec).write_unaligned(sample_rate_hz);
                ptr::addr_of_mut!((*cur_mix_fmt).n_avg_bytes_per_sec)
                    .write_unaligned(sample_rate_hz.saturating_mul(blk.max(8)));
            }

            let fallback_dev = WaveFormatEx {
                w_format_tag: 1, // WAVE_FORMAT_PCM
                n_channels: 2,
                n_samples_per_sec: sample_rate_hz,
                n_avg_bytes_per_sec: sample_rate_hz * 4,
                n_block_align: 4,
                w_bits_per_sample: 16,
                cb_size: 0,
            };
            let fallback_mix = WaveFormatExtensible {
                format: WaveFormatEx {
                    w_format_tag: 0xFFFE, // WAVE_FORMAT_EXTENSIBLE
                    n_channels: 2,
                    n_samples_per_sec: sample_rate_hz,
                    n_avg_bytes_per_sec: sample_rate_hz * 8,
                    n_block_align: 8,
                    w_bits_per_sample: 32,
                    cb_size: 22,
                },
                w_valid_bits_per_sample: 32,
                dw_channel_mask: 0x3, // SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT
                sub_format: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
            };

            let dev_ptr: *const WaveFormatEx = if got_dev { cur_dev_fmt } else { &fallback_dev };
            let mix_ptr: *const WaveFormatEx = if got_mix {
                cur_mix_fmt
            } else {
                &fallback_mix as *const WaveFormatExtensible as *const WaveFormatEx
            };

            let hr = set_dev_fmt(policy, id_ptr, dev_ptr, mix_ptr);
            if got_dev {
                CoTaskMemFree(cur_dev_fmt as *const c_void);
            }
            if got_mix {
                CoTaskMemFree(cur_mix_fmt as *const c_void);
            }
            com_release(policy);

            if hr >= 0 {
                info!(
                    "Switched Windows endpoint format to {} Hz (native 1:1 passthrough)",
                    sample_rate_hz
                );
                true
            } else {
                warn!(
                    "Could not switch Windows endpoint format to {} Hz (HRESULT=0x{:08X} — update OpenA2dpAudio.sys for native rate; using resampler fallback)",
                    sample_rate_hz,
                    hr as u32
                );
                false
            }
        })
        .unwrap_or(false)
    }

    /// Shows (enables) the Windows audio endpoint, renames it to the headphones' Bluetooth name,
    /// sets the built-in Windows Headphones icon, and selects it as the active default output.
    pub fn activate_endpoint_for_device(device_name: &str) {
        let clean_name = device_name.trim();
        if clean_name.is_empty() {
            return;
        }
        let target_lc = clean_name.to_lowercase();
        let mut matched_any = false;
        for_each_opena2dp_endpoint(DEVICE_STATE_ACTIVE | DEVICE_STATE_DISABLED, |_dev, _id, desc| {
            if !desc.is_empty() && desc.to_lowercase().contains(&target_lc) {
                matched_any = true;
            }
        });

        let mut activated_one = false;
        for_each_opena2dp_endpoint(DEVICE_STATE_ACTIVE | DEVICE_STATE_DISABLED, |_dev, id_ptr, desc| unsafe {
            let mut policy: *mut c_void = ptr::null_mut();
            if CoCreateInstance(
                &CLSID_POLICY_CONFIG,
                ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IPOLICY_CONFIG,
                &mut policy,
            ) < 0
                || policy.is_null()
            {
                warn!("CoCreateInstance(IPolicyConfig) failed");
                return;
            }

            let vtbl = *(policy as *const *const *const c_void);
            let set_prop: extern "system" fn(
                *mut c_void,
                *const u16,
                i32,
                *const PropertyKey,
                *const PropVariant,
            ) -> i32 = std::mem::transmute(*vtbl.add(12));
            let set_default: extern "system" fn(*mut c_void, *const u16, u32) -> i32 =
                std::mem::transmute(*vtbl.add(13));
            let set_visible: extern "system" fn(*mut c_void, *const u16, i32) -> i32 =
                std::mem::transmute(*vtbl.add(14));

            let is_target = if matched_any {
                !desc.is_empty() && desc.to_lowercase().contains(&target_lc)
            } else {
                !activated_one
            };

            if is_target && !activated_one {
                activated_one = true;
                let _ = set_visible(policy, id_ptr, 1);

                let mut wide_name: Vec<u16> = clean_name.encode_utf16().collect();
                wide_name.push(0);
                let name_pv = PropVariant {
                    vt: VT_LPWSTR,
                    r1: 0,
                    r2: 0,
                    r3: 0,
                    ptr_val: wide_name.as_ptr(),
                    pad: 0,
                };
                let _ = set_prop(policy, id_ptr, 0, &PKEY_DEVICE_DESC, &name_pv);

                let mut icon_w: Vec<u16> = "%windir%\\System32\\mmres.dll,-3015\0"
                    .encode_utf16()
                    .collect();
                let icon_pv = PropVariant {
                    vt: VT_LPWSTR,
                    r1: 0,
                    r2: 0,
                    r3: 0,
                    ptr_val: icon_w.as_mut_ptr(),
                    pad: 0,
                };
                let _ = set_prop(policy, id_ptr, 0, &PKEY_DEVICE_CLASS_ICON_PATH, &icon_pv);

                let mut iface_w: Vec<u16> = "OpenA2DP Audio\0".encode_utf16().collect();
                let iface_pv = PropVariant {
                    vt: VT_LPWSTR,
                    r1: 0,
                    r2: 0,
                    r3: 0,
                    ptr_val: iface_w.as_mut_ptr(),
                    pad: 0,
                };
                let _ = set_prop(policy, id_ptr, 0, &PKEY_DEVICE_INTERFACE_FRIENDLY_NAME, &iface_pv);

                let _ = set_default(policy, id_ptr, 0); // eConsole
                let _ = set_default(policy, id_ptr, 1); // eMultimedia
                let _ = set_default(policy, id_ptr, 2); // eCommunications
                info!("Activated Windows audio output '{}' (visible + default)", clean_name);
            } else {
                let _ = set_visible(policy, id_ptr, 0);
            }

            com_release(policy);
        });
    }

    /// Hides (disables) the Windows audio endpoint when headphones are physically disconnected
    /// so it disappears from the sound output selector and Windows falls back to speakers.
    pub fn hide_endpoint() {
        let mut hidden_count: u32 = 0;
        for_each_opena2dp_endpoint(DEVICE_STATE_ACTIVE, |_dev, id_ptr, _desc| unsafe {
            let mut policy: *mut c_void = ptr::null_mut();
            if CoCreateInstance(
                &CLSID_POLICY_CONFIG,
                ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IPOLICY_CONFIG,
                &mut policy,
            ) < 0
                || policy.is_null()
            {
                return;
            }
            let vtbl = *(policy as *const *const *const c_void);
            let set_visible: extern "system" fn(*mut c_void, *const u16, i32) -> i32 =
                std::mem::transmute(*vtbl.add(14));
            if set_visible(policy, id_ptr, 0) >= 0 {
                hidden_count += 1;
            }
            com_release(policy);
        });
        if hidden_count > 0 {
            info!("Hid {hidden_count} Windows audio output endpoint(s) (no Bluetooth headphones connected)");
        }
    }

    /// Reads current Windows master volume scalar (0.0..=1.0) and mute state on our endpoint.
    pub fn get_endpoint_volume() -> Option<(f32, bool)> {
        with_opena2dp_endpoint(DEVICE_STATE_ACTIVE, |device, _id| unsafe {
            let dev_vtbl = *(device as *const *const *const c_void);
            let activate: extern "system" fn(
                *mut c_void,
                *const GUID,
                u32,
                *mut c_void,
                *mut *mut c_void,
            ) -> i32 = std::mem::transmute(*dev_vtbl.add(3));

            let mut vol_if: *mut c_void = ptr::null_mut();
            if activate(
                device,
                &IID_IAUDIO_ENDPOINT_VOLUME,
                CLSCTX_ALL,
                ptr::null_mut(),
                &mut vol_if,
            ) < 0
                || vol_if.is_null()
            {
                return None;
            }

            let vtbl = *(vol_if as *const *const *const c_void);
            let get_scalar: extern "system" fn(*mut c_void, *mut f32) -> i32 =
                std::mem::transmute(*vtbl.add(9));
            let get_mute: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(*vtbl.add(15));

            let mut scalar: f32 = 1.0;
            let mut muted: i32 = 0;
            let ok = get_scalar(vol_if, &mut scalar) >= 0 && get_mute(vol_if, &mut muted) >= 0;
            com_release(vol_if);
            if ok {
                Some((scalar.clamp(0.0, 1.0), muted != 0))
            } else {
                None
            }
        })
        .flatten()
    }

    /// Sets Windows master volume scalar (0.0..=1.0) and mute state on our endpoint.
    pub fn set_endpoint_volume(scalar: f32, mute: bool) -> bool {
        with_opena2dp_endpoint(DEVICE_STATE_ACTIVE, |device, _id| unsafe {
            let dev_vtbl = *(device as *const *const *const c_void);
            let activate: extern "system" fn(
                *mut c_void,
                *const GUID,
                u32,
                *mut c_void,
                *mut *mut c_void,
            ) -> i32 = std::mem::transmute(*dev_vtbl.add(3));

            let mut vol_if: *mut c_void = ptr::null_mut();
            if activate(
                device,
                &IID_IAUDIO_ENDPOINT_VOLUME,
                CLSCTX_ALL,
                ptr::null_mut(),
                &mut vol_if,
            ) < 0
                || vol_if.is_null()
            {
                return false;
            }

            let vtbl = *(vol_if as *const *const *const c_void);
            let set_scalar: extern "system" fn(*mut c_void, f32, *const GUID) -> i32 =
                std::mem::transmute(*vtbl.add(7));
            let set_mute: extern "system" fn(*mut c_void, i32, *const GUID) -> i32 =
                std::mem::transmute(*vtbl.add(14));

            let ok1 = set_scalar(vol_if, scalar.clamp(0.0, 1.0), ptr::null()) >= 0;
            let ok2 = set_mute(vol_if, if mute { 1 } else { 0 }, ptr::null()) >= 0;
            com_release(vol_if);
            ok1 && ok2
        })
        .unwrap_or(false)
    }
}

#[cfg(windows)]
pub use win_impl::{
    activate_endpoint_for_device, get_endpoint_volume, hide_endpoint, set_endpoint_sample_rate,
    set_endpoint_volume,
};

#[cfg(not(windows))]
pub fn activate_endpoint_for_device(_device_name: &str) {}
#[cfg(not(windows))]
pub fn hide_endpoint() {}
#[cfg(not(windows))]
pub fn get_endpoint_volume() -> Option<(f32, bool)> { None }
#[cfg(not(windows))]
pub fn set_endpoint_volume(_scalar: f32, _mute: bool) -> bool { false }
#[cfg(not(windows))]
pub fn set_endpoint_sample_rate(_sample_rate_hz: u32) -> bool { false }
