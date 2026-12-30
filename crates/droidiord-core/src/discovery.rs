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
use crate::{Core, CoreEvent, adb, emulator};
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
        let rx = match daemon.browse(ty) {
            Ok(rx) => rx,
            Err(e) => {
                let _ = daemon.shutdown();
                return Err(Error::Other(format!("mDNS browse {ty}: {e}")));
            }
        };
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

/// Default adb ports of Android emulators and WSA on this PC.
/// shortcut: the first instances only (MuMu steps by 32, BlueStacks and LDPlayer by 2); add more
/// when people run several at once.
const LOCAL_PORTS: &[(u16, &str)] = &[
    (58526, "Windows Subsystem for Android"),
    (6520, "Google Play Games developer emulator"),
    (16384, "MuMu Player"),
    (16416, "MuMu Player 2"),
    (5555, "BlueStacks or LDPlayer"),
    (5557, "BlueStacks or LDPlayer 2"),
    (5559, "BlueStacks or LDPlayer 3"),
    (62001, "Nox Player"),
    (21503, "MEmu"),
];

/// adb already lists the target on this PC's `port`: as `127.0.0.1:port` or `localhost:port`, or,
/// for an SDK emulator, by its console port as `emulator-<port - 1>`.
pub fn listed_locally(port: u16, devices: &[adb::Device]) -> bool {
    let console = format!("emulator-{}", port.saturating_sub(1));
    devices.iter().any(|d| {
        d.serial == console || d.serial == format!("127.0.0.1:{port}") || d.serial == format!("localhost:{port}")
    })
}

/// Emulators and WSA on this PC that accept `adb connect`: the default ports that are open and
/// that adb does not list yet. Only opens and closes a TCP socket per port; ports adb already
/// holds are skipped so a running emulator never sees a stray connection.
pub async fn local_targets(devices: Vec<adb::Device>) -> Vec<DiscoveredDevice> {
    let mut probes = tokio::task::JoinSet::new();
    for &(port, name) in LOCAL_PORTS.iter().filter(|(port, _)| !listed_locally(*port, &devices)) {
        probes.spawn(async move {
            let socket = tokio::net::TcpStream::connect(("127.0.0.1", port));
            let open = tokio::time::timeout(Duration::from_millis(300), socket).await.is_ok_and(|r| r.is_ok());
            open.then(|| DiscoveredDevice {
                name: name.to_string(),
                host: "localhost".to_string(),
                ip: "127.0.0.1".to_string(),
                port,
                kind: "local".to_string(),
            })
        });
    }
    let mut found: Vec<_> = probes.join_all().await.into_iter().flatten().collect();
    found.sort_by_key(|d| d.port);
    found
}

/// Android on this PC that the device list can offer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThisPc {
    /// Emulators and WSA with an open adb port that adb does not list yet.
    pub targets: Vec<DiscoveredDevice>,
    /// Android Virtual Devices of the SDK that are not running.
    pub avds: Vec<String>,
    /// WSA-Next is installed (detected only).
    pub wsa_next: bool,
}

/// Look for Android on this PC: open emulator and WSA ports, stopped AVDs, WSA-Next.
pub async fn this_pc() -> ThisPc {
    let devices = adb::list_devices().await.unwrap_or_default();
    let mut running = Vec::new();
    for device in &devices {
        running.extend(emulator::avd_name(&device.serial).await);
    }
    let (targets, mut avds) = tokio::join!(local_targets(devices), emulator::list_avds());
    avds.retain(|avd| !running.contains(avd));
    ThisPc { targets, avds, wsa_next: wsa_next_installed() }
}

/// WSA-Next (github.com/wesmar/wsa-next) sits in its default folder. We only detect it: it is
/// never downloaded or installed for the user.
pub fn wsa_next_installed() -> bool {
    std::env::var_os("ProgramFiles")
        .is_some_and(|dir| std::path::Path::new(&dir).join("WSA-Next").join("WSA-Next.exe").is_file())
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

    let session_id = core.state().next_generation();
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut slot) = core.state().pairing.lock() {
        *slot = Some(PairingSession { id: session_id, cancel: cancel.clone() });
    }

    let emitter = core.clone();
    let emit = move |stage: PairingStage, message: String, address: Option<String>| {
        if emitter.state().is_pairing_active(session_id) {
            emitter.emit(CoreEvent::Pairing(PairingEvent { stage, message, address }));
            if stage.is_final() {
                emitter.state().finish_pairing(session_id);
            }
        }
    };
    emit(
        PairingStage::Waiting,
        "Scan the code on your phone: Developer options › Wireless debugging › Pair device with QR code".into(),
        None,
    );

    let watcher_name = name.clone();
    let runner = core.clone();
    core.spawn_blocking(move || {
        let daemon = match ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => return emit(PairingStage::Failed, format!("mDNS unavailable: {e}"), None),
        };
        let rx = match daemon.browse(SVC_PAIRING) {
            Ok(r) => r,
            Err(e) => {
                let _ = daemon.shutdown();
                return emit(PairingStage::Failed, format!("mDNS browse failed: {e}"), None);
            }
        };

        // Phase 1: wait (up to 3 min) for the pairing service named after our QR.
        let deadline = Instant::now() + Duration::from_secs(180);
        let mut pair_target: Option<(IpAddr, u16)> = None;
        while Instant::now() < deadline && pair_target.is_none() {
            if cancel.load(Ordering::Relaxed) || !runner.state().is_pairing_active(session_id) {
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
        let pair_addr = std::net::SocketAddr::new(ip, port).to_string();
        emit(PairingStage::Found, format!("Phone found at {pair_addr}, pairing…"), Some(pair_addr.clone()));

        // Phase 2: adb pair on the existing tokio runtime handle.
        let handle = tokio::runtime::Handle::current();
        let pair_password = password.clone();
        let pair_address = pair_addr.clone();
        if let Err(e) = handle.block_on(async move { adb::pair(&pair_address, &pair_password).await }) {
            let _ = daemon.shutdown();
            return emit(PairingStage::Failed, format!("adb pair failed: {e}"), Some(pair_addr));
        }
        emit(PairingStage::Found, "Paired. Looking for the connect port…".into(), Some(pair_addr.clone()));

        // Phase 3: find the matching _adb-tls-connect service (same IP) and connect.
        let mut cancelled = false;
        let connect_port = (|| {
            let rx = daemon.browse(SVC_CONNECT).ok()?;
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                if cancel.load(Ordering::Relaxed) || !runner.state().is_pairing_active(session_id) {
                    cancelled = true;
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

        if cancelled || cancel.load(Ordering::Relaxed) {
            return emit(PairingStage::Cancelled, "Pairing cancelled".into(), None);
        }

        match connect_port {
            Some(cport) => {
                let host = ip.to_string();
                let result = handle.block_on(async move { adb::connect(&host, cport).await });
                let addr = std::net::SocketAddr::new(ip, cport).to_string();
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

    #[test]
    fn local_ports_already_in_adb_are_skipped() {
        let device = |serial: &str| adb::Device {
            serial: serial.to_string(),
            state: "device".to_string(),
            connection: "usb".to_string(),
            model: None,
        };
        let devices = [device("emulator-5554"), device("127.0.0.1:58526"), device("localhost:16384")];
        assert!(listed_locally(5555, &devices));
        assert!(listed_locally(58526, &devices));
        assert!(listed_locally(16384, &devices));
        assert!(!listed_locally(5557, &devices));
        assert!(!listed_locally(6520, &[]));
    }
}
