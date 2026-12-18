//! Bidirectional AVRCP 1.4+ Absolute Volume & Media Key (PASS THROUGH) handler over L2CAP PSM 0x0017.
//! Runs fully concurrently with audio streaming thanks to FILE_FLAG_OVERLAPPED in ioctl.rs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use tracing::{info, warn};

use crate::endpoint_name::{get_endpoint_volume, set_endpoint_volume};
use crate::ioctl::KernelDriverHandle;

const PSM_AVCTP: u16 = 0x0017;

pub struct AvrcpVolumeSync {
    stop_flag: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

fn build_set_absolute_volume(tx_label: u8, vol_7bit: u8) -> [u8; 14] {
    [
        (tx_label & 0x0F) << 4,
        0x11,
        0x0E,
        0x00, // CONTROL
        0x48, // Panel subunit
        0x00, // VENDOR DEPENDENT
        0x00, 0x19, 0x58, // Bluetooth SIG Company ID
        0x50, // SetAbsoluteVolume
        0x00,
        0x00, 0x01,
        vol_7bit & 0x7F,
    ]
}

fn build_register_volume_notification(tx_label: u8) -> [u8; 18] {
    [
        (tx_label & 0x0F) << 4,
        0x11,
        0x0E,
        0x03, // NOTIFY
        0x48,
        0x00,
        0x00, 0x19, 0x58,
        0x31, // RegisterNotification
        0x00,
        0x00, 0x05,
        0x0D, // EVENT_VOLUME_CHANGED
        0x00, 0x00, 0x00, 0x00,
    ]
}

#[cfg(windows)]
fn send_media_vk(vk: u16) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    };
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    unsafe {
        SendInput(2, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(not(windows))]
fn send_media_vk(_vk: u16) {}

pub fn send_media_pause() {
    send_media_vk(0xB3);
}

fn handle_incoming_avrcp_command(driver: &KernelDriverHandle, handle: u64, buf: &[u8]) {
    // AVCTP Command: bit 1 of byte 0 is 0 (CR=0)
    if buf.len() < 6 || (buf[0] & 0x02) != 0 || buf[1] != 0x11 || buf[2] != 0x0E {
        return;
    }

    let ctype = buf[3] & 0x0F;
    let opcode = buf[5];

    // 1. AV/C PASS THROUGH (0x7C) — Play, Pause, Stop, Next, Prev, Vol+/Vol-
    if opcode == 0x7C && buf.len() >= 7 {
        let released = (buf[6] & 0x80) != 0;
        let op_id = buf[6] & 0x7F;

        if !released {
            let vk = match op_id {
                0x44 | 0x46 => Some(0xB3u16), // PLAY / PAUSE -> VK_MEDIA_PLAY_PAUSE
                0x45 => Some(0xB2u16),        // STOP -> VK_MEDIA_STOP
                0x4B => Some(0xB0u16),        // FORWARD -> VK_MEDIA_NEXT_TRACK
                0x4C => Some(0xB1u16),        // BACKWARD -> VK_MEDIA_PREV_TRACK
                0x41 => Some(0xAFu16),        // VOLUME_UP -> VK_VOLUME_UP
                0x42 => Some(0xAEu16),        // VOLUME_DOWN -> VK_VOLUME_DOWN
                _ => None,
            };
            if let Some(key) = vk {
                send_media_vk(key);
                info!("AVRCP PASS THROUGH op=0x{op_id:02X} -> Windows media key 0x{key:02X}");
            }
        }

        let mut resp = buf.to_vec();
        resp[0] = (buf[0] & 0xF0) | 0x02; // AVCTP Response
        resp[3] = 0x09; // ACCEPTED
        let _ = driver.send_l2cap(handle, &resp);
        return;
    }

    // 2. Vendor Dependent (0x00) — GetCapabilities (0x10)
    if opcode == 0x00 && buf.len() >= 14 && buf[6] == 0x00 && buf[7] == 0x19 && buf[8] == 0x58 {
        let pdu_id = buf[9];
        if pdu_id == 0x10 && ctype == 0x01 {
            let cap_id = buf[13];
            if cap_id == 0x03 {
                // EVENTS_SUPPORTED: PLAYBACK_STATUS_CHANGED (0x02), VOLUME_CHANGED (0x0D)
                let resp: [u8; 17] = [
                    (buf[0] & 0xF0) | 0x02,
                    0x11,
                    0x0E,
                    0x0C, // STABLE
                    buf[4],
                    0x00,
                    0x00, 0x19, 0x58,
                    0x10,
                    0x00,
                    0x00, 0x04,
                    0x03,
                    0x02,
                    0x02,
                    0x0D,
                ];
                let _ = driver.send_l2cap(handle, &resp);
            } else if cap_id == 0x02 {
                let resp: [u8; 18] = [
                    (buf[0] & 0xF0) | 0x02,
                    0x11,
                    0x0E,
                    0x0C,
                    buf[4],
                    0x00,
                    0x00, 0x19, 0x58,
                    0x10,
                    0x00,
                    0x00, 0x05,
                    0x02,
                    0x01,
                    0x00, 0x19, 0x58,
                ];
                let _ = driver.send_l2cap(handle, &resp);
            }
        }
    }
}

impl AvrcpVolumeSync {
    pub fn start(driver: Arc<KernelDriverHandle>, bt_address: u64) -> Option<Self> {
        let open_resp = match driver.open_l2cap(bt_address, PSM_AVCTP, 512) {
            Ok(r) => r,
            Err(e) => {
                warn!("AVRCP Absolute Volume (PSM 0x0017) unavailable: {e}");
                return None;
            }
        };
        let avrcp_handle = open_resp.channel_handle;
        info!(
            "AVRCP Absolute Volume + Media Keys channel opened (PSM 0x0017, handle=0x{:X})",
            avrcp_handle
        );

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_tx = Arc::clone(&stop_flag);
        let alive = Arc::new(AtomicBool::new(true));
        let alive_tx = Arc::clone(&alive);

        let worker = thread::spawn(move || {
            let mut tx_label: u8 = 1;
            let mut last_vol: Option<u8> = None;

            let reg_pkt = build_register_volume_notification(tx_label);
            tx_label = (tx_label + 1) & 0x0F;
            let _ = driver.send_l2cap(avrcp_handle, &reg_pkt);

            while !stop_tx.load(Ordering::Relaxed) {
                match driver.recv_l2cap(avrcp_handle, 120) {
                    Ok(buf) => {
                        if buf.len() >= 15
                            && (buf[0] & 0x02) != 0
                            && buf[1] == 0x11
                            && buf[2] == 0x0E
                            && buf[9] == 0x31
                            && buf[13] == 0x0D
                        {
                            let ctype = buf[3] & 0x0F;
                            let hw_vol = buf[14] & 0x7F;
                            if ctype == 0x0F || ctype == 0x0D {
                                if last_vol != Some(hw_vol) {
                                    let scalar = (hw_vol as f32) / 127.0;
                                    set_endpoint_volume(scalar, hw_vol == 0);
                                    last_vol = Some(hw_vol);
                                    info!(
                                        "AVRCP volume synced from headphones -> Windows: {}%",
                                        (scalar * 100.0).round() as u32
                                    );
                                }
                                if ctype == 0x0D {
                                    let re_reg = build_register_volume_notification(tx_label);
                                    tx_label = (tx_label + 1) & 0x0F;
                                    let _ = driver.send_l2cap(avrcp_handle, &re_reg);
                                }
                            }
                        } else {
                            handle_incoming_avrcp_command(&driver, avrcp_handle, &buf);
                        }
                    }
                    Err(e) => {
                        if !e.contains("error 121") && !e.contains("error 258") {
                            warn!("AVRCP channel closed (headphones disconnected): {e}");
                            alive_tx.store(false, Ordering::Relaxed);
                            break;
                        }
                    }
                }

                if let Some((scalar, muted)) = get_endpoint_volume() {
                    let win_vol = if muted {
                        0u8
                    } else {
                        (scalar * 127.0).round().clamp(0.0, 127.0) as u8
                    };
                    if last_vol != Some(win_vol) {
                        let pkt = build_set_absolute_volume(tx_label, win_vol);
                        tx_label = (tx_label + 1) & 0x0F;
                        if let Err(e) = driver.send_l2cap(avrcp_handle, &pkt) {
                            warn!("AVRCP SetAbsoluteVolume failed (headphones disconnected): {e}");
                            alive_tx.store(false, Ordering::Relaxed);
                            break;
                        }
                        last_vol = Some(win_vol);
                    }
                }
            }

            let _ = driver.close_l2cap(avrcp_handle);
            alive_tx.store(false, Ordering::Relaxed);
            info!("AVRCP Absolute Volume sync stopped");
        });

        Some(Self {
            stop_flag,
            alive,
            worker: Some(worker),
        })
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        self.alive.store(false, Ordering::Relaxed);
    }
}

impl Drop for AvrcpVolumeSync {
    fn drop(&mut self) {
        self.stop();
    }
}
