//! Active network connection poller (Wi-Fi SSID + signal / Ethernet / cellular,
//! Internet reachability, local IPv4) for the taskbar's network indicator.
//!
//! Cheap by design: one `GetAdaptersAddresses` call, one WLAN query when the
//! active adapter is wireless, and one Network List Manager connectivity read
//! every few seconds on a dedicated background thread.

use std::time::Duration;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST,
    GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::NetworkManagement::WiFi::{
    wlan_interface_state_connected, wlan_intf_opcode_current_connection, WlanCloseHandle,
    WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
    WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO_LIST,
};
use windows::Win32::Networking::NetworkListManager::{
    INetworkListManager, NetworkListManager, NLM_CONNECTIVITY_IPV4_INTERNET,
    NLM_CONNECTIVITY_IPV6_INTERNET,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_UNSPEC, SOCKADDR_IN};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use crate::services::{sleep_interruptible, ComGuard};
use crate::state::{AppState, NetworkKind, NetworkStatus};

const ERROR_SUCCESS: u32 = 0;
const ERROR_BUFFER_OVERFLOW: u32 = 111;
const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
const IF_TYPE_IEEE80211: u32 = 71;
const IF_TYPE_WWANPP: u32 = 243;
const IF_TYPE_WWANPP2: u32 = 244;
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
const IF_TYPE_TUNNEL: u32 = 131;
const IF_TYPE_PPP: u32 = 23;

fn kind_for_if_type(if_type: u32) -> NetworkKind {
    match if_type {
        IF_TYPE_IEEE80211 => NetworkKind::Wifi,
        IF_TYPE_ETHERNET_CSMACD => NetworkKind::Ethernet,
        IF_TYPE_WWANPP | IF_TYPE_WWANPP2 => NetworkKind::Cellular,
        _ => NetworkKind::Other,
    }
}

/// Lower is better: physical links before virtual/VPN ones at equal metric.
fn kind_rank(kind: NetworkKind) -> u32 {
    match kind {
        NetworkKind::Ethernet | NetworkKind::Wifi => 0,
        NetworkKind::Cellular => 1,
        NetworkKind::Other => 2,
        NetworkKind::Disconnected => 3,
    }
}

fn wide_to_string(ptr: windows::core::PWSTR) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { ptr.to_string().unwrap_or_default() }
}

struct Candidate {
    kind: NetworkKind,
    name: String,
    ipv4: String,
    metric: u32,
}

/// Pick the adapter Windows is most likely routing through: up, has a default
/// gateway, lowest IPv4 metric (ties broken toward physical links).
fn active_adapter() -> Option<Candidate> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    let mut buf: Vec<u64> = Vec::new();
    for _ in 0..3 {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        let rc = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                flags,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut size,
            )
        };
        if rc == ERROR_SUCCESS {
            break;
        }
        if rc != ERROR_BUFFER_OVERFLOW {
            return None;
        }
    }

    let mut best: Option<Candidate> = None;
    let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    while !cur.is_null() {
        let a = unsafe { &*cur };
        cur = a.Next;
        if a.OperStatus != IfOperStatusUp
            || a.FirstGatewayAddress.is_null()
            || matches!(
                a.IfType,
                IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL | IF_TYPE_PPP
            )
        {
            continue;
        }
        let kind = kind_for_if_type(a.IfType);
        let mut ipv4 = String::new();
        let mut ua = a.FirstUnicastAddress;
        while !ua.is_null() {
            let u = unsafe { &*ua };
            ua = u.Next;
            let sa = u.Address.lpSockaddr;
            if !sa.is_null() && unsafe { (*sa).sa_family } == AF_INET {
                let sin = unsafe { &*(sa as *const SOCKADDR_IN) };
                let o = unsafe { sin.sin_addr.S_un.S_un_b };
                ipv4 = format!("{}.{}.{}.{}", o.s_b1, o.s_b2, o.s_b3, o.s_b4);
                break;
            }
        }
        let cand = Candidate {
            kind,
            name: wide_to_string(a.FriendlyName),
            ipv4,
            metric: a.Ipv4Metric,
        };
        let better = match &best {
            None => true,
            Some(b) => (cand.metric, kind_rank(cand.kind)) < (b.metric, kind_rank(b.kind)),
        };
        if better {
            best = Some(cand);
        }
    }
    best
}

/// SSID and signal quality (0-100) of the first connected Wi-Fi interface.
fn wifi_connection() -> Option<(String, u8)> {
    unsafe {
        let mut negotiated = 0u32;
        let mut handle = HANDLE::default();
        if WlanOpenHandle(2, None, &mut negotiated, &mut handle) != ERROR_SUCCESS {
            return None;
        }
        let mut result = None;
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(handle, None, &mut list) == ERROR_SUCCESS && !list.is_null() {
            let count = (*list).dwNumberOfItems as usize;
            let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), count);
            for info in items {
                if info.isState != wlan_interface_state_connected {
                    continue;
                }
                let mut size = 0u32;
                let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
                if WlanQueryInterface(
                    handle,
                    &info.InterfaceGuid,
                    wlan_intf_opcode_current_connection,
                    None,
                    &mut size,
                    &mut data,
                    None,
                ) == ERROR_SUCCESS
                    && !data.is_null()
                {
                    let attrs = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
                    let assoc = &attrs.wlanAssociationAttributes;
                    let len = (assoc.dot11Ssid.uSSIDLength as usize).min(32);
                    let ssid = String::from_utf8_lossy(&assoc.dot11Ssid.ucSSID[..len]).into_owned();
                    let signal = assoc.wlanSignalQuality.min(100) as u8;
                    WlanFreeMemory(data);
                    result = Some((ssid, signal));
                    break;
                }
            }
            WlanFreeMemory(list as *const std::ffi::c_void);
        }
        let _ = WlanCloseHandle(handle, None);
        result
    }
}

fn has_internet(nlm: Option<&INetworkListManager>) -> Option<bool> {
    let nlm = nlm?;
    let c = unsafe { nlm.GetConnectivity() }.ok()?;
    Some(c.0 & (NLM_CONNECTIVITY_IPV4_INTERNET.0 | NLM_CONNECTIVITY_IPV6_INTERNET.0) != 0)
}

fn poll(nlm: Option<&INetworkListManager>) -> NetworkStatus {
    let Some(adapter) = active_adapter() else {
        return NetworkStatus::default();
    };
    let mut status = NetworkStatus {
        kind: adapter.kind,
        name: adapter.name,
        signal: 0,
        // Without NLM, a routed adapter is the best guess we have.
        internet: has_internet(nlm).unwrap_or(true),
        ipv4: adapter.ipv4,
    };
    if status.kind == NetworkKind::Wifi {
        if let Some((ssid, signal)) = wifi_connection() {
            if !ssid.is_empty() {
                status.name = ssid;
            }
            status.signal = signal;
        }
    }
    status
}

/// Number of Wi-Fi bars (0..=4) for a 0-100 WLAN signal quality.
pub fn wifi_bars(signal: u8) -> u8 {
    match signal {
        0 => 0,
        1..=29 => 1,
        30..=54 => 2,
        55..=79 => 3,
        _ => 4,
    }
}

/// Human-readable one-liner for tooltips.
pub fn describe(n: &NetworkStatus) -> String {
    let base = match n.kind {
        NetworkKind::Disconnected => return "Not connected".to_string(),
        NetworkKind::Wifi => format!("Wi-Fi: {} ({}%)", n.name, n.signal),
        NetworkKind::Ethernet => format!("Ethernet: {}", n.name),
        NetworkKind::Cellular => format!("Cellular: {}", n.name),
        NetworkKind::Other => format!("Network: {}", n.name),
    };
    let reach = if n.internet { "" } else { " · No Internet" };
    if n.ipv4.is_empty() {
        format!("{base}{reach}")
    } else {
        format!("{base}{reach} · {}", n.ipv4)
    }
}

/// Spawn the network status poller (`nm-network`, 3s interval).
pub fn spawn(state: AppState) {
    let _ = std::thread::Builder::new()
        .name("nm-network".into())
        .spawn(move || {
            let _com = ComGuard::init_mta();
            let nlm: Option<INetworkListManager> =
                unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) }.ok();
            let mut first_sample = true;
            loop {
                let status = poll(nlm.as_ref());
                if let Ok(mut s) = state.lock() {
                    if s.network != status {
                        let prev = s.network.clone();
                        s.network = status.clone();
                        s.dirty_taskbar = true;
                        // Emit a Live Activity toast on real network transitions after initial boot poll
                        if !first_sample && !s.dnd_active {
                            if prev.kind != status.kind || prev.name != status.name {
                                match status.kind {
                                    NetworkKind::Wifi => {
                                        let label = if status.name.is_empty() {
                                            "Wi-Fi".to_string()
                                        } else {
                                            status.name.clone()
                                        };
                                        s.push_notice(
                                            format!("Connected to {label}"),
                                            if status.internet {
                                                format!("Wi-Fi · {}%", status.signal)
                                            } else {
                                                "No Internet".to_string()
                                            },
                                            Some((status.signal as f32 / 100.0).clamp(0.0, 1.0)),
                                            crate::state::NoticeKind::Info,
                                        );
                                    }
                                    NetworkKind::Ethernet => {
                                        s.push_notice(
                                            "Ethernet connected",
                                            if status.name.is_empty() {
                                                status.ipv4.clone()
                                            } else {
                                                status.name.clone()
                                            },
                                            None,
                                            crate::state::NoticeKind::Info,
                                        );
                                    }
                                    NetworkKind::Disconnected => {
                                        s.push_notice(
                                            "Network disconnected",
                                            "No active connection",
                                            None,
                                            crate::state::NoticeKind::Warning,
                                        );
                                    }
                                    _ => {}
                                }
                            } else if prev.internet && !status.internet {
                                s.push_notice(
                                    "Internet lost",
                                    status.name.clone(),
                                    None,
                                    crate::state::NoticeKind::Warning,
                                );
                            } else if !prev.internet && status.internet {
                                s.push_notice(
                                    "Back online",
                                    status.name.clone(),
                                    None,
                                    crate::state::NoticeKind::Success,
                                );
                            }
                        }
                    }
                }
                first_sample = false;
                if sleep_interruptible(&state, Duration::from_secs(3)) {
                    break;
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_and_description() {
        assert_eq!(wifi_bars(0), 0);
        assert_eq!(wifi_bars(45), 2);
        assert_eq!(wifi_bars(100), 4);
        let n = NetworkStatus {
            kind: NetworkKind::Wifi,
            name: "Home".into(),
            signal: 80,
            internet: false,
            ipv4: "192.168.1.5".into(),
        };
        assert_eq!(
            describe(&n),
            "Wi-Fi: Home (80%) · No Internet · 192.168.1.5"
        );
        assert_eq!(describe(&NetworkStatus::default()), "Not connected");
    }

    #[test]
    fn live_poll_does_not_crash() {
        // Smoke test against the real machine; only checks consistency.
        let s = poll(None);
        eprintln!("live network: {}", describe(&s));
        if s.kind == NetworkKind::Disconnected {
            assert!(s.name.is_empty());
        }
    }
}
