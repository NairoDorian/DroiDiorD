//! LAN device discovery (mDNS) and Android 11+ QR-code wireless pairing.
//!
//! Android's *Wireless debugging* advertises two Bonjour services on the LAN:
//!   - `_adb-tls-connect._tcp`: the port `adb connect ip:port` should target.
//!   - `_adb-tls-pairing._tcp`: present only while the phone shows "Pair device
//!     with QR code"; its instance name is the `S:` field of the QR payload.
//!
//! The QR payload is `WIFI:T:ADB;S:<name>;P:<password>;;`. When the phone scans
//! it, it advertises `_adb-tls-pairing._tcp` under `<name>`; we then run
//! `adb pair ip:port <password>`, find the device's `_adb-tls-connect` port and
//! `adb connect` to it. Zero typing. (The mechanism escrcpy, scrcpy-gui and
//! Scrcpy-Manager-UI use, reimplemented on `mdns-sd`.)

use crate::error::{Error, Result};
use crate::state::PairingSession;
use crate::{Core, CoreEvent, adb};
use mdns_sd::{ServiceDaemon, ServiceEvent};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const SVC_CONNECT: &str = "_adb-tls-connect._tcp.local.";
const SVC_PAIRING: &str = "_adb-tls-pairing._tcp.local.";
/// Legacy `_adb._tcp` (some vendors and emulators advertise it).
const SVC_LEGACY: &str = "_adb._tcp.local.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredDevice {
    /// Service instance name (usually `adb-<serial>-<random>`).
    pub name: String,
    pub host: String,
    pub ip: String,
    pub port: u16,
    /// "connect" | "pairing" | "legacy"
    pub kind: String,
}

/// A QR code to show, for one pairing flow.
#[derive(Debug, Clone, PartialEq)]
pub struct QrPairing {
    /// The name embedded in the QR (also the mDNS instance name to wait for).
    pub name: String,
    /// The QR payload (`WIFI:T:ADB;S:…;P:…;;`), for the "show as text" fallback.
    pub payload: String,
    /// Square module matrix, row-major, `true` = dark.
    pub modules: Vec<bool>,
    /// Modules per side.
    pub width: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingStage {
    Waiting,
    Found,
    Paired,
    Connected,
    Failed,
    Cancelled,
}

impl PairingStage {
    /// The flow is over: no more events will follow.
    pub fn is_final(self) -> bool {
        matches!(self, Self::Connected | Self::Failed | Self::Cancelled | Self::Paired)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PairingEvent {
    pub stage: PairingStage,
    pub message: String,
    pub address: Option<String>,
}

fn pick_ipv4(addrs: impl IntoIterator<Item = IpAddr>) -> Option<IpAddr> {
    let mut v6 = None;
    for ip in addrs {
        match ip {
            IpAddr::V4(_) => return Some(ip),
            IpAddr::V6(_) => v6 = Some(ip),
        }
    }
    v6
}

fn kind_of(ty_domain: &str) -> &'static str {
    if ty_domain.starts_with("_adb-tls-connect") {
        "connect"
    } else if ty_domain.starts_with("_adb-tls-pairing") {
        "pairing"
    } else {
        "legacy"
    }
}

/// Browse `types` for `timeout` and return everything resolved. Blocking.
fn browse_blocking(types: &[&str], timeout: Duration) -> Result<Vec<DiscoveredDevice>> {
    let daemon = ServiceDaemon::new().map_err(|e| Error::Other(format!("mDNS: {e}")))?;
    let mut receivers = Vec::new();
    for ty in types {
        let rx = daemon.browse(ty).map_err(|e| Error::Other(format!("mDNS browse {ty}: {e}")))?;
        receivers.push(rx);
    }

    let deadline = Instant::now() + timeout;
    let mut found: HashMap<String, DiscoveredDevice> = HashMap::new();
    while Instant::now() < deadline {
        for rx in &receivers {
            while let Ok(event) = rx.try_recv() {
                let ServiceEvent::ServiceResolved(info) = event else { continue };
                let Some(ip) = pick_ipv4(info.addresses.iter().map(|a| a.to_ip_addr())) else { continue };
                let name = info.fullname.split('.').next().unwrap_or(&info.fullname).to_string();
                let kind = kind_of(&info.ty_domain).to_string();
                let key = format!("{kind}|{ip}:{}", info.port);
                found.entry(key).or_insert(DiscoveredDevice {
                    name,
                    host: info.host.trim_end_matches('.').to_string(),
                    ip: ip.to_string(),
                    port: info.port,
                    kind,
                });
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    for ty in types {
        let _ = daemon.stop_browse(ty);
    }
    let _ = daemon.shutdown();

    let mut list: Vec<_> = found.into_values().collect();
    list.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.name.cmp(&b.name)));
    Ok(list)
}

/// Scan the LAN for devices with Wireless debugging on. Must run on the core runtime.
pub async fn discover(timeout: Duration) -> Result<Vec<DiscoveredDevice>> {
    let timeout = timeout.clamp(Duration::from_millis(500), Duration::from_secs(30));
    tokio::task::spawn_blocking(move || browse_blocking(&[SVC_CONNECT, SVC_LEGACY], timeout))
        .await
        .map_err(|e| Error::Other(format!("discovery task: {e}")))?
}

fn random_token(len: usize) -> String {
    use rand::RngExt;
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghjkmnpqrstuvwxyz23456789";
    let mut rng = rand::rng();
    (0..len).map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char).collect()
}

/// The QR module matrix for `payload`.
pub fn qr_modules(payload: &str) -> Result<(Vec<bool>, usize)> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(payload.as_bytes(), EcLevel::M)
        .map_err(|e| Error::Other(format!("QR encode: {e}")))?;
    let width = code.width();
    let modules = code.to_colors().into_iter().map(|c| c == Color::Dark).collect();
    Ok((modules, width))
}

/// Start a QR pairing flow: returns the QR to show and runs a background
/// watcher that pairs and connects once the phone scans it. Progress arrives
/// as [`CoreEvent::Pairing`]. Only one flow runs at a time.
pub fn start_qr_pairing(core: &Core) -> Result<QrPairing> {
    core.state().cancel_pairing();

    let name = format!("{}-{}", brand::NAME, random_token(6));
    let password = random_token(10);
    let payload = format!("WIFI:T:ADB;S:{name};P:{password};;");
    let (modules, width) = qr_modules(&payload)?;

    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut slot) = core.state().pairing.lock() {
        *slot = Some(PairingSession { name: name.clone(), cancel: cancel.clone() });
    }

    let emitter = core.clone();
    let emit = move |stage: PairingStage, message: String, address: Option<String>| {
        emitter.emit(CoreEvent::Pairing(PairingEvent { stage, message, address }));
    };
    emit(
        PairingStage::Waiting,
        "Scan the code on your phone: Developer options › Wireless debugging › Pair device with QR code".into(),
        None,
    );

    let watcher_name = name.clone();
    let runner = core.clone();
    core.spawn_blocking(move || {
        let _keep_runtime = runner;
        let daemon = match ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => return emit(PairingStage::Failed, format!("mDNS unavailable: {e}"), None),
        };
        let rx = match daemon.browse(SVC_PAIRING) {
            Ok(r) => r,
            Err(e) => return emit(PairingStage::Failed, format!("mDNS browse failed: {e}"), None),
        };

        // Phase 1: wait (up to 3 min) for the pairing service named after our QR.
        let deadline = Instant::now() + Duration::from_secs(180);
        let mut pair_target: Option<(IpAddr, u16)> = None;
        while Instant::now() < deadline && pair_target.is_none() {
            if cancel.load(Ordering::Relaxed) {
                let _ = daemon.shutdown();
                return emit(PairingStage::Cancelled, "Pairing cancelled".into(), None);
            }
            if let Ok(ServiceEvent::ServiceResolved(info)) = rx.recv_timeout(Duration::from_millis(300)) {
                let instance = info.fullname.split('.').next().unwrap_or("");
                if instance == watcher_name
                    && let Some(ip) = pick_ipv4(info.addresses.iter().map(|a| a.to_ip_addr()))
                {
                    pair_target = Some((ip, info.port));
                }
            }
        }
        let _ = daemon.stop_browse(SVC_PAIRING);

        let Some((ip, port)) = pair_target else {
            let _ = daemon.shutdown();
            return emit(PairingStage::Failed, "Timed out waiting for the phone to scan the QR code".into(), None);
        };
        let pair_addr = format!("{ip}:{port}");
        emit(PairingStage::Found, format!("Phone found at {pair_addr}, pairing…"), Some(pair_addr.clone()));

        // Phase 2: adb pair. We are on a blocking thread, so a local runtime is fine.
        let block_on = |future: std::pin::Pin<Box<dyn std::future::Future<Output = Result<String>> + Send>>| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| Error::Other(format!("runtime: {e}")))
                .and_then(|rt| rt.block_on(future))
        };
        let pair_password = password.clone();
        let pair_address = pair_addr.clone();
        if let Err(e) = block_on(Box::pin(async move { adb::pair(&pair_address, &pair_password).await })) {
            let _ = daemon.shutdown();
            return emit(PairingStage::Failed, format!("adb pair failed: {e}"), Some(pair_addr));
        }
        emit(PairingStage::Found, "Paired. Looking for the connect port…".into(), Some(pair_addr.clone()));

        // Phase 3: find the matching _adb-tls-connect service (same IP) and connect.
        let connect_port = (|| {
            let rx = daemon.browse(SVC_CONNECT).ok()?;
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                if let Ok(ServiceEvent::ServiceResolved(info)) = rx.recv_timeout(Duration::from_millis(300))
                    && info.addresses.iter().any(|a| a.to_ip_addr() == ip)
                {
                    return Some(info.port);
                }
            }
            None
        })();
        let _ = daemon.stop_browse(SVC_CONNECT);
        let _ = daemon.shutdown();

        match connect_port {
            Some(cport) => {
                let host = ip.to_string();
                let result = block_on(Box::pin(async move { adb::connect(&host, cport).await }));
                let addr = format!("{ip}:{cport}");
                match result {
                    Ok(msg) => emit(PairingStage::Connected, msg, Some(addr)),
                    Err(e) => emit(PairingStage::Failed, format!("Paired, but connect failed: {e}"), Some(addr)),
                }
            }
            None => emit(
                PairingStage::Paired,
                format!("Paired with {ip}. Enter the connect port shown on the phone's Wireless debugging screen."),
                Some(ip.to_string()),
            ),
        }
    });

    Ok(QrPairing { name, payload, modules, width })
}

/// Abort the current QR pairing flow, if any.
pub fn cancel_qr_pairing(core: &Core) {
    core.state().cancel_pairing();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_matrix_is_square() {
        let (modules, width) = qr_modules("WIFI:T:ADB;S:pair-abc123;P:secretpass;;").unwrap();
        assert!(width >= 21);
        assert_eq!(modules.len(), width * width);
        assert!(modules.iter().any(|m| *m));
    }

    #[test]
    fn prefers_ipv4() {
        let v6: IpAddr = "fe80::1".parse().unwrap();
        let v4: IpAddr = "192.168.1.9".parse().unwrap();
        assert_eq!(pick_ipv4([v6, v4]), Some(v4));
        assert_eq!(pick_ipv4([v6]), Some(v6));
    }
}
