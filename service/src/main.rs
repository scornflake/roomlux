//! roomlux: dim a laptop screen to suit the light around it.
//!
//! The light level comes from the laptop's ambient light sensor (Linux IIO) or, for
//! laptops without one, from a lux sensor in Home Assistant. Optionally the dimming
//! applies only while the laptop is in one room, judged by the signal strength of
//! that room's Wi-Fi access point. roomlux also does the idle dim, told by the Omarchy
//! bar widget when you step away, so only one program ever moves the backlight and
//! every change can fade.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::net::{SocketAddr, ToSocketAddrs};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

const USAGE: &str = "roomlux: dim the screen to suit the light around it

  roomlux status                    what the service sees (JSON)
  roomlux toggle                    turn light-based dimming on or off
  roomlux set KEY VALUE             change a setting; the service applies it at once
  roomlux calibrate dark|bright     take the current light level as dark or bright
  roomlux calibrate room            take the current Wi-Fi signal as the edge of the room
  roomlux token [--clear]           save a Home Assistant token read from stdin, or delete it
  roomlux sensors                   list Home Assistant light sensors (JSON)
  roomlux als                       list the laptop's own light sensors (JSON)
  roomlux wifi                      list nearby access points (JSON)
  roomlux live                      update quickly for the next 30 s (the widget uses this)
  roomlux idle | active             sent by the bar widget when you step away and come back
  roomlux run                       the service

Settings: enabled, source (sensor|homeassistant), sensor_name, ha_url, allow_http, lux_entity,
room_only, room_ap, room_signal, dark_lux, bright_lux, min_brightness, max_brightness,
fade_seconds, show_level, idle_dim, idle_after, idle_level, idle_fade_seconds, wake_fade_seconds, poll_seconds,
idle_poll_seconds, wifi_check_seconds, lux_smoothing_seconds, confirm_checks,
min_step_percent";

/// How long `roomlux live` keeps quick updates going; the widget renews it while open
const LIVE_SECONDS: u64 = 30;
/// Pause between Wi-Fi scans while live (a scan itself takes about 2 s)
const LIVE_SCAN_GAP: f64 = 1.5;
/// Light poll interval while live
const LIVE_LUX_SECONDS: f64 = 2.0;
/// `calibrate room` puts the edge of the room this far below the signal where you stand
const ROOM_EDGE_MARGIN: i64 = 5;

/// Update rates shared with the worker threads. For Wi-Fi, SLOW means no scanning.
const SLOW: u8 = 0;
const FAST: u8 = 1;
const LIVE: u8 = 2;

// ---------- Paths ----------
/// A directory from the environment. Without it roomlux stops rather than fall back to a
/// shared place like /tmp, where someone else could plant files for it to use.
fn env_dir(var: &str) -> PathBuf {
    match std::env::var_os(var) {
        Some(v) if Path::new(&v).is_absolute() => PathBuf::from(v),
        _ => {
            eprintln!("roomlux: {var} isn't set; run roomlux from your desktop session");
            std::process::exit(1)
        }
    }
}
fn home() -> PathBuf {
    env_dir("HOME")
}
fn conf_dir() -> PathBuf {
    home().join(".config/roomlux")
}
fn conf_path() -> PathBuf {
    conf_dir().join("config.json")
}
fn token_path() -> PathBuf {
    conf_dir().join("ha-token")
}
/// Where the status, PID and idle mark live. The commands send signals to the PID they
/// find here, so the directory must be yours alone.
fn run_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = env_dir("XDG_RUNTIME_DIR");
        match fs::metadata(&dir) {
            Ok(m) if m.is_dir() && m.uid() == unsafe { libc_getuid() } && m.mode() & 0o022 == 0 => dir,
            _ => {
                eprintln!("roomlux: {} isn't a private directory of yours, so roomlux won't use it", dir.display());
                std::process::exit(1)
            }
        }
    })
    .clone()
}
fn status_path() -> PathBuf {
    run_dir().join("roomlux.json")
}
fn pid_path() -> PathBuf {
    run_dir().join("roomlux.pid")
}
fn state_path() -> PathBuf {
    run_dir().join("roomlux.state")
}
fn live_path() -> PathBuf {
    run_dir().join("roomlux.live")
}
fn stay_awake_path() -> PathBuf {
    home().join(".local/state/omarchy/indicators/stay-awake")
}
const IIO_DIR: &str = "/sys/bus/iio/devices";

fn log(msg: impl AsRef<str>) {
    // journald adds timestamps; keep the line short
    println!("{}", msg.as_ref());
}

fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

/// Like write_atomic, but the file is never readable by anyone else, not even briefly.
fn write_secret(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    fs::rename(tmp, path)
}

/// Text from outside (network names, Home Assistant names) without control
/// characters, cut to a sensible length.
fn clean_text(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

// ---------- Config ----------
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    enabled: bool,
    /// "sensor" (the laptop's ambient light sensor) or "homeassistant"
    source: String,
    /// Which IIO device to use when there are several; empty picks the first
    sensor_name: String,
    ha_url: String,
    /// Send the token to a plain http address. Off unless you choose it: over http the
    /// token crosses the network unencrypted.
    allow_http: bool,
    lux_entity: String,
    /// Apply only while the laptop is in the room with `room_ap`
    room_only: bool,
    /// BSSID of the access point in that room
    room_ap: String,
    /// Signal (0-100, as NetworkManager reports it) from which the laptop counts as in the room
    room_signal: i64,
    /// At or below this the room is dark: the screen goes to min_brightness
    dark_lux: f64,
    /// At or above this the room is bright: the screen goes to max_brightness
    bright_lux: f64,
    /// Screen brightness in the dark, in percent
    min_brightness: f64,
    /// Screen brightness in the light, in percent; also where the screen sits when roomlux
    /// isn't dimming. Starts at the brightness the screen had when roomlux first ran.
    max_brightness: f64,
    /// Fade for light-driven changes
    fade_seconds: f64,
    /// Show the screen's level next to the bulb in the bar
    show_level: bool,
    /// Dim when idle (the Omarchy bar widget watches for idle and calls `roomlux idle`)
    idle_dim: bool,
    /// Seconds without input before the idle dim (used by the widget's idle watch)
    idle_after: f64,
    idle_level: f64,
    idle_fade_seconds: f64,
    wake_fade_seconds: f64,
    /// Light poll while dimming is active
    poll_seconds: f64,
    /// Light poll otherwise, to keep the widget current
    idle_poll_seconds: f64,
    wifi_check_seconds: f64,
    lux_smoothing_seconds: f64,
    min_step_percent: f64,
    /// Scans in a row needed to enter or leave the room
    confirm_checks: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: true,
            source: "sensor".into(),
            sensor_name: String::new(),
            ha_url: "https://homeassistant.local:8123".into(),
            allow_http: false,
            lux_entity: String::new(),
            room_only: false,
            room_ap: String::new(),
            room_signal: 60,
            dark_lux: 10.0,
            bright_lux: 1000.0,
            min_brightness: 10.0,
            max_brightness: 100.0,
            fade_seconds: 5.0,
            show_level: true,
            idle_dim: true,
            idle_after: 120.0,
            idle_level: 10.0,
            idle_fade_seconds: 2.0,
            wake_fade_seconds: 0.4,
            poll_seconds: 5.0,
            idle_poll_seconds: 60.0,
            wifi_check_seconds: 60.0,
            lux_smoothing_seconds: 30.0,
            min_step_percent: 3.0,
            confirm_checks: 2,
        }
    }
}

fn load_conf() -> Config {
    match fs::read_to_string(conf_path()) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
            log(format!("config unreadable, using defaults: {e}"));
            Config::default()
        }),
        Err(_) => Config::default(),
    }
}

fn conf_mtime() -> Option<SystemTime> {
    fs::metadata(conf_path()).and_then(|m| m.modified()).ok()
}

/// The screen brightness for a light level: Screen in the dark at or below dark_lux,
/// Screen in the light at or above bright_lux, and in between on a log scale (eyes judge
/// light by ratios).
fn level_for(lux: f64, c: &Config) -> f64 {
    let hi = c.max_brightness.clamp(1.0, 100.0);
    let lo = c.min_brightness.clamp(1.0, hi);
    let dark = c.dark_lux.max(0.1);
    let bright = c.bright_lux.max(dark * 1.01);
    let t = ((lux.max(0.01).ln() - dark.ln()) / (bright.ln() - dark.ln())).clamp(0.0, 1.0);
    lo + (hi - lo) * t
}

/// A brightness set by hand (brightness keys, Omarchy's display slider). It's held until
/// the light moves the screen's level by HOLD_POINTS, or a setting changes.
#[derive(Clone, Copy)]
struct Manual {
    pct: f64,
    /// Where the light had the screen when it was set
    against: f64,
}
const HOLD_POINTS: f64 = 10.0;

// ---------- Wi-Fi ----------
#[derive(Clone, Debug, PartialEq)]
struct Ap {
    bssid: String,
    ssid: String,
    freq: i64,
    signal: i64,
    connected: bool,
}

fn valid_bssid(s: &str) -> bool {
    s.len() == 17 && s.split(':').count() == 6 && s.split(':').all(|o| o.len() == 2 && o.chars().all(|c| c.is_ascii_hexdigit()))
}

/// One line of `nmcli -t` output: fields are separated by ':', and a ':' or '\'
/// inside a field is escaped with '\'.
fn split_terse(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    fields.last_mut().unwrap().push(n);
                }
            }
            ':' => fields.push(String::new()),
            _ => fields.last_mut().unwrap().push(c),
        }
    }
    fields
}

/// Parses `nmcli -t -f IN-USE,BSSID,SIGNAL,FREQ,SSID dev wifi list`, strongest first.
fn parse_aps(text: &str) -> Vec<Ap> {
    let mut by_bssid: HashMap<String, Ap> = HashMap::new();
    for line in text.lines() {
        let f = split_terse(line);
        if f.len() < 5 {
            continue;
        }
        let bssid = f[1].to_ascii_uppercase();
        let Ok(signal) = f[2].trim().parse::<i64>() else { continue };
        if !valid_bssid(&bssid) {
            continue;
        }
        let ap = Ap {
            freq: f[3].split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(0),
            ssid: clean_text(&f[4], 32),
            signal: signal.clamp(0, 100),
            connected: f[0].trim() == "*",
            bssid: bssid.clone(),
        };
        match by_bssid.get(&bssid) {
            Some(old) if old.signal >= ap.signal => {}
            _ => {
                by_bssid.insert(bssid, ap);
            }
        }
    }
    let mut aps: Vec<Ap> = by_bssid.into_values().collect();
    aps.sort_by(|a, b| b.signal.cmp(&a.signal).then(a.bssid.cmp(&b.bssid)));
    aps
}

fn wifi_scan(rescan: bool) -> Result<Vec<Ap>, String> {
    let out = Command::new("nmcli")
        .args(["-t", "-f", "IN-USE,BSSID,SIGNAL,FREQ,SSID", "dev", "wifi", "list", "--rescan"])
        .arg(if rescan { "yes" } else { "auto" })
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("can't run nmcli: {e}"))?;
    if !out.status.success() {
        return Err(clean_text(String::from_utf8_lossy(&out.stderr).trim(), 200));
    }
    Ok(parse_aps(&String::from_utf8_lossy(&out.stdout)))
}

fn band(freq: i64) -> &'static str {
    match freq {
        f if f >= 5925 => "6 GHz",
        f if f >= 4900 => "5 GHz",
        f if f > 0 => "2.4 GHz",
        _ => "",
    }
}

/// One radio often broadcasts several networks. Vendors vary the first bytes of the
/// address per network, so group by channel and the last two bytes.
fn group_aps(aps: &[Ap]) -> Vec<Vec<&Ap>> {
    let key = |a: &Ap| (a.freq, a.bssid[12..].to_string());
    let mut groups: Vec<Vec<&Ap>> = Vec::new();
    for ap in aps {
        match groups.iter_mut().find(|g| key(g[0]) == key(ap)) {
            Some(g) => g.push(ap),
            None => groups.push(vec![ap]),
        }
    }
    groups
}

/// The networks on the same radio as `room_ap`. The one you're connected to can report a
/// stale signal while its siblings are measured afresh by each scan, so the room check
/// uses the strongest of them.
fn room_radio<'a>(aps: &'a [Ap], room_ap: &str) -> Vec<&'a Ap> {
    if !valid_bssid(room_ap) {
        return Vec::new();
    }
    let tail = &room_ap[12..];
    let freq = aps.iter().find(|a| a.bssid == room_ap).map(|a| a.freq);
    aps.iter().filter(|a| &a.bssid[12..] == tail && freq.is_none_or(|f| a.freq == f)).collect()
}

fn group_json(g: &[&Ap]) -> Value {
    let mut names: Vec<&str> = Vec::new();
    for a in g {
        if !a.ssid.is_empty() && !names.contains(&a.ssid.as_str()) {
            names.push(&a.ssid);
        }
    }
    json!({
        "bssid": g[0].bssid,
        "bssids": g.iter().map(|a| a.bssid.as_str()).collect::<Vec<_>>(),
        "short": &g[0].bssid[12..],
        "name": clean_text(&names.join(", "), 64),
        "band": band(g[0].freq),
        "signal": g.iter().map(|a| a.signal).max().unwrap_or(0),
        "connected": g.iter().any(|a| a.connected),
    })
}

// ---------- Light: the laptop's own sensor ----------
struct Reading {
    lux: f64,
    /// The sensor or entity it came from
    from: String,
}

struct Als {
    name: String,
    value: PathBuf,
    scale: f64,
    offset: f64,
}

fn read_f64(p: &Path) -> Option<f64> {
    fs::read_to_string(p).ok()?.trim().parse().ok()
}

/// A light switched on or off: the light changed by at least this factor
const SWITCH_RATIO: f64 = 3.0;

/// The next light average, kept on a log scale as eyes judge light by ratios, so the
/// screen dims as quickly as it brightens. A jump of SWITCH_RATIO or more seen twice
/// in a row is a light switched on or off, and is taken at once; seen once it may be
/// a passing shadow, so it's ignored. `jump` remembers the direction of the last one.
fn smooth_lux(avg: f64, jump: &mut i8, lux: f64, dt: f64, tau: f64) -> f64 {
    let ln = |v: f64| v.max(0.1).ln();
    let diff = ln(lux) - ln(avg);
    let dir: i8 = if diff >= SWITCH_RATIO.ln() {
        1
    } else if diff <= -SWITCH_RATIO.ln() {
        -1
    } else {
        0
    };
    if dir == 0 {
        *jump = 0;
        let a = 1.0 - (-dt / tau.max(1.0)).exp();
        (ln(avg) + a * diff).exp()
    } else if *jump == dir {
        *jump = 0;
        lux
    } else {
        *jump = dir;
        avg
    }
}

/// The first IIO device with an illuminance channel (or the one named `want`).
fn find_als(base: &Path, want: &str) -> Option<Als> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(base).ok()?.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        let id = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let name = fs::read_to_string(dir.join("name")).map(|s| clean_text(s.trim(), 64)).unwrap_or_default();
        if !want.is_empty() && want != name && want != id {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        let mut files: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|f| f.starts_with("in_illuminance"))
            .collect();
        files.sort();
        // A processed (_input) channel is already in lux; a raw one needs scale and offset.
        let pick = files.iter().find(|f| f.ends_with("_input")).or_else(|| files.iter().find(|f| f.ends_with("_raw")));
        let Some(file) = pick else { continue };
        let (scale, offset) = match file.strip_suffix("_raw") {
            Some(stem) => {
                let num = |suffix: &str, default: f64| {
                    [format!("{stem}{suffix}"), format!("in_illuminance{suffix}")]
                        .iter()
                        .find_map(|n| read_f64(&dir.join(n)))
                        .unwrap_or(default)
                };
                (num("_scale", 1.0), num("_offset", 0.0))
            }
            None => (1.0, 0.0),
        };
        return Some(Als { name: if name.is_empty() { id } else { name }, value: dir.join(file), scale, offset });
    }
    None
}

/// Every IIO device with an illuminance channel, with its current reading.
fn list_als(base: &Path) -> Vec<Value> {
    let Ok(entries) = fs::read_dir(base) else { return Vec::new() };
    let mut ids: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    ids.sort();
    ids.iter()
        .filter_map(|id| {
            let als = find_als(base, id)?;
            let lux = read_f64(&als.value).map(|v| ((v + als.offset) * als.scale).max(0.0));
            Some(json!({"id": id, "name": als.name, "lux": lux}))
        })
        .collect()
}

fn read_als(base: &Path, want: &str) -> Result<Reading, String> {
    let als = find_als(base, want).ok_or_else(|| {
        if want.is_empty() {
            "no ambient light sensor found on this laptop".to_string()
        } else {
            format!("light sensor {want} not found")
        }
    })?;
    let v = read_f64(&als.value).ok_or_else(|| format!("can't read {}", als.value.display()))?;
    Ok(Reading { lux: ((v + als.offset) * als.scale).max(0.0), from: als.name })
}

// ---------- Light: Home Assistant ----------
/// homeassistant.local goes through mDNS, and a lookup can stall for seconds while
/// one address family never answers. Look a name up once, reuse it for ten minutes,
/// and fall back to the last good answer if a fresh lookup fails.
#[derive(Clone, Default)]
struct DnsCache(Arc<Mutex<HashMap<String, DnsEntry>>>);

/// When the lookup was made (None once expired) and what it returned
type DnsEntry = (Option<Instant>, Vec<SocketAddr>);

const DNS_TTL: Duration = Duration::from_secs(600);

impl DnsCache {
    fn resolve(&self, netloc: &str) -> io::Result<Vec<SocketAddr>> {
        if let Some((Some(t), addrs)) = self.0.lock().unwrap().get(netloc) {
            if t.elapsed() < DNS_TTL {
                return Ok(addrs.clone());
            }
        }
        let fresh = netloc.to_socket_addrs().map(|a| a.collect::<Vec<_>>());
        let mut cache = self.0.lock().unwrap();
        match fresh {
            Ok(addrs) if !addrs.is_empty() => {
                cache.insert(netloc.to_string(), (Some(Instant::now()), addrs.clone()));
                Ok(addrs)
            }
            other => match cache.get(netloc) {
                Some((_, stale)) if !stale.is_empty() => Ok(stale.clone()),
                _ => other.and_then(|_| Err(io::Error::new(io::ErrorKind::NotFound, "no addresses"))),
            },
        }
    }
    /// After a failed request: look up again next time (but keep the old answer as a fallback).
    fn expire(&self) {
        for entry in self.0.lock().unwrap().values_mut() {
            entry.0 = None;
        }
    }
}

fn ha_agent() -> (ureq::Agent, DnsCache) {
    let dns = DnsCache::default();
    let resolver = dns.clone();
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(8))
        .resolver(move |netloc: &str| resolver.resolve(netloc))
        .build();
    (agent, dns)
}

fn read_token() -> String {
    fs::read_to_string(token_path()).unwrap_or_default().trim().to_string()
}

fn valid_entity(s: &str) -> bool {
    let part = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    s.len() <= 255 && s.split_once('.').is_some_and(|(domain, name)| part(domain) && part(name))
}

fn ha_get(agent: &ureq::Agent, conf: &Config, token: &str, path: &str) -> Result<ureq::Response, String> {
    if token.is_empty() {
        return Err("no Home Assistant token saved".into());
    }
    if conf.ha_url.starts_with("http://") && !conf.allow_http {
        return Err("the address is plain http, which would send the token unencrypted: use an https address, or allow plain http".into());
    }
    let url = format!("{}{path}", conf.ha_url.trim_end_matches('/'));
    agent.get(&url).set("Authorization", &format!("Bearer {token}")).call().map_err(|e| match e {
        ureq::Error::Status(401 | 403, _) => "Home Assistant didn't accept the token".to_string(),
        ureq::Error::Status(404, _) => "not found in Home Assistant".to_string(),
        ureq::Error::Status(code, _) => format!("Home Assistant answered {code}"),
        ureq::Error::Transport(t) if t.to_string().to_lowercase().contains("certificate") => {
            "can't reach Home Assistant: its https certificate isn't trusted".to_string()
        }
        ureq::Error::Transport(t) => {
            use ureq::ErrorKind as K;
            let why = match t.kind() {
                K::Dns => "couldn't find its address",
                K::ConnectionFailed => "nothing answered",
                K::InvalidUrl => "the address isn't a web address",
                K::UnknownScheme => "use an https:// address",
                K::Io => "the connection dropped",
                _ => "network error",
            };
            format!("can't reach Home Assistant: {why}")
        }
    })
}

/// The most one sensor's answer may be. A lux sensor's is a few hundred bytes;
/// the cap stops a misbehaving server filling the service's memory.
const HA_STATE_LIMIT: u64 = 64 << 10;
/// The most the list of every entity may be. Big installs run to a few MB, and
/// it's read one entity at a time, keeping only the light sensors.
const HA_STATES_LIMIT: u64 = 32 << 20;

/// Reads a Home Assistant answer, refusing one over `limit` bytes.
fn ha_json<T: serde::de::DeserializeOwned>(body: impl Read, limit: u64) -> Result<T, String> {
    let mut body = io::BufReader::new(body.take(limit));
    serde_json::from_reader(&mut body).map_err(|e| {
        if e.is_eof() && body.get_ref().limit() == 0 {
            let size = if limit >= 1 << 20 { format!("{} MB", limit >> 20) } else { format!("{} KB", limit >> 10) };
            format!("Home Assistant's answer is over {size}, too large to read")
        } else {
            format!("unexpected answer from Home Assistant: {e}")
        }
    })
}

/// The parts of a Home Assistant entity roomlux uses. The rest of its answer
/// is skipped over as it's read, never stored.
#[derive(Deserialize, Default, Debug)]
#[serde(default)]
struct HaState {
    #[serde(deserialize_with = "text")]
    entity_id: Option<String>,
    #[serde(deserialize_with = "text")]
    state: Option<String>,
    attributes: HaAttributes,
}

#[derive(Deserialize, Default, Debug)]
#[serde(default)]
struct HaAttributes {
    #[serde(deserialize_with = "text")]
    friendly_name: Option<String>,
    #[serde(deserialize_with = "text")]
    device_class: Option<String>,
    #[serde(deserialize_with = "text")]
    unit_of_measurement: Option<String>,
}

impl HaState {
    fn is_lux_sensor(&self) -> bool {
        let a = &self.attributes;
        self.entity_id.as_deref().is_some_and(valid_entity)
            && (a.device_class.as_deref() == Some("illuminance")
                || matches!(a.unit_of_measurement.as_deref(), Some("lx" | "lux")))
    }
}

/// A text field, or None when it holds anything else, which is skipped over
/// rather than stored.
fn text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    use serde::de::{Error, IgnoredAny, MapAccess, SeqAccess, Visitor};
    struct Text;
    impl<'de> Visitor<'de> for Text {
        type Value = Option<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("any value")
        }
        fn visit_str<E: Error>(self, s: &str) -> Result<Self::Value, E> {
            Ok(Some(s.to_string()))
        }
        fn visit_string<E: Error>(self, s: String) -> Result<Self::Value, E> {
            Ok(Some(s))
        }
        fn visit_bool<E: Error>(self, _: bool) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_i64<E: Error>(self, _: i64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_u64<E: Error>(self, _: u64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_f64<E: Error>(self, _: f64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
            while a.next_element::<IgnoredAny>()?.is_some() {}
            Ok(None)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
            while a.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
            Ok(None)
        }
    }
    d.deserialize_any(Text)
}

/// The light sensors in a list of entities, read one entity at a time so only
/// the sensors are kept, however many other entities Home Assistant has.
struct LuxSensors(Vec<HaState>);

impl<'de> Deserialize<'de> for LuxSensors {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct List;
        impl<'de> serde::de::Visitor<'de> for List {
            type Value = LuxSensors;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a list of entities")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> Result<LuxSensors, A::Error> {
                let mut found = Vec::new();
                while let Some(s) = a.next_element::<HaState>()? {
                    if s.is_lux_sensor() && found.len() < 1000 {
                        found.push(s);
                    }
                }
                Ok(LuxSensors(found))
            }
        }
        d.deserialize_seq(List)
    }
}

fn read_ha(agent: &ureq::Agent, conf: &Config, token: &str) -> Result<Reading, String> {
    if conf.lux_entity.is_empty() {
        return Err("no Home Assistant sensor chosen".into());
    }
    let resp = ha_get(agent, conf, token, &format!("/api/states/{}", conf.lux_entity))
        .map_err(|e| if e.starts_with("not found") { format!("Home Assistant has no {}", conf.lux_entity) } else { e })?;
    let state = ha_json::<HaState>(resp.into_reader(), HA_STATE_LIMIT)?.state.unwrap_or_default();
    let lux = state.parse::<f64>().map_err(|_| format!("the sensor reads {:?}", clean_text(&state, 30)))?;
    Ok(Reading { lux: lux.max(0.0), from: conf.lux_entity.clone() })
}

/// Light sensors in Home Assistant: anything measuring illuminance.
fn ha_sensors(agent: &ureq::Agent, conf: &Config, token: &str) -> Result<Vec<Value>, String> {
    sensor_list(ha_get(agent, conf, token, "/api/states")?.into_reader())
}

fn sensor_list(body: impl Read) -> Result<Vec<Value>, String> {
    let LuxSensors(found) = ha_json(body, HA_STATES_LIMIT)?;
    let mut out: Vec<Value> = found
        .into_iter()
        .map(|s| {
            let id = s.entity_id.unwrap_or_default();
            let name = clean_text(s.attributes.friendly_name.as_deref().unwrap_or(&id), 60);
            let lux = s.state.and_then(|x| x.parse::<f64>().ok());
            json!({"entity_id": id, "name": name, "lux": lux})
        })
        .collect();
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    out.truncate(100);
    Ok(out)
}

fn read_lux(agent: &ureq::Agent, conf: &Config) -> Result<Reading, String> {
    if conf.source == "homeassistant" {
        read_ha(agent, conf, &read_token())
    } else {
        read_als(Path::new(IIO_DIR), &conf.sensor_name)
    }
}

// ---------- Backlight ----------
struct Backlight {
    path: PathBuf,
    max: i64,
}

impl Backlight {
    fn new() -> Self {
        let base = Path::new("/sys/class/backlight");
        let mut devs: Vec<PathBuf> = fs::read_dir(base).expect("no backlight").flatten().map(|e| e.path()).collect();
        devs.sort();
        let path = devs.into_iter().next().expect("no backlight device");
        let max = read_int(&path.join("max_brightness")).max(1);
        Backlight { path, max }
    }
    fn get(&self) -> i64 {
        read_int(&self.path.join("brightness"))
    }
    /// Goes through brightnessctl, which asks logind: the sysfs file is root-only.
    fn set(&self, raw: f64) -> i64 {
        let raw = (raw.round() as i64).clamp(1, self.max);
        let _ = Command::new("brightnessctl")
            .args(["-q", "set", &raw.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        raw
    }
    fn pct(&self, raw: i64) -> f64 {
        100.0 * raw as f64 / self.max as f64
    }
    fn raw(&self, pct: f64) -> i64 {
        (self.max as f64 * pct / 100.0).round() as i64
    }
}

fn read_int(p: &Path) -> i64 {
    fs::read_to_string(p).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

// ---------- Service ----------
enum Event {
    Idle(bool),
    /// A setting, the token or live mode changed: wake now instead of on the next tick
    Reload,
    Wifi(Result<Vec<Ap>, String>),
    Lux(Result<Reading, String>),
    Quit,
}

struct Fade {
    from: f64,
    to: i64,
    start: Instant,
    secs: f64,
}

fn kick(k: &Option<Sender<()>>) {
    if let Some(k) = k {
        let _ = k.send(());
    }
}

struct Service {
    bl: Backlight,
    conf: Config,
    mtime: Option<SystemTime>,
    lux_rate: Arc<AtomicU8>,
    wifi_rate: Arc<AtomicU8>,
    lux_kick: Option<Sender<()>>,
    wifi_kick: Option<Sender<()>>,
    /// The widget is open: scan and read light quickly
    live: bool,
    // room
    scanned: bool,
    aps: Vec<Ap>,
    wifi_error: Option<String>,
    signal: Option<i64>,
    in_room: bool,
    pending: Option<bool>,
    streak: u32,
    /// Take the next judgement without waiting for confirmation (start, settings changed)
    adopt_next: bool,
    // light
    lux: Option<f64>,
    lux_avg: Option<f64>,
    lux_at: Option<Instant>,
    lux_jump: i8,
    lux_ok: Option<bool>,
    lux_error: Option<String>,
    lux_from: String,
    // brightness
    expected: i64,
    manual: Option<Manual>,
    fade: Option<Fade>,
    idle_requested: bool,
    idle: bool,
    last_status: Option<Value>,
    last_write: Instant,
}

impl Service {
    fn new() -> Self {
        let bl = Backlight::new();
        let cur = bl.get();
        init_max_brightness(bl.pct(cur));
        let conf = load_conf();
        Service {
            mtime: conf_mtime(),
            conf,
            lux_rate: Arc::new(AtomicU8::new(SLOW)),
            wifi_rate: Arc::new(AtomicU8::new(SLOW)),
            lux_kick: None,
            wifi_kick: None,
            live: false,
            scanned: false,
            aps: Vec::new(),
            wifi_error: None,
            signal: None,
            in_room: false,
            pending: None,
            streak: 0,
            adopt_next: true,
            lux: None,
            lux_avg: None,
            lux_at: None,
            lux_jump: 0,
            lux_ok: None,
            lux_error: None,
            lux_from: String::new(),
            expected: cur,
            manual: None,
            fade: None,
            idle_requested: false,
            idle: false,
            last_status: None,
            last_write: Instant::now(),
            bl,
        }
    }

    /// Whether the light should be applied here: anywhere, or only in the room.
    fn here(&self) -> bool {
        !self.conf.room_only || self.in_room
    }

    fn on_wifi(&mut self, result: Result<Vec<Ap>, String>) {
        match result {
            Ok(aps) => {
                self.aps = aps;
                self.scanned = true;
                self.wifi_error = None;
            }
            Err(e) => {
                if self.wifi_error.as_ref() != Some(&e) {
                    log(format!("wifi scan failed: {e}"));
                }
                self.wifi_error = Some(e);
            }
        }
        self.judge_room();
    }

    fn judge_room(&mut self) {
        if self.conf.room_ap.is_empty() {
            self.signal = None;
            self.in_room = false;
            return;
        }
        if !self.scanned {
            return;
        }
        let s = room_radio(&self.aps, &self.conf.room_ap).iter().map(|a| a.signal).max().unwrap_or(0);
        self.signal = Some(s);
        let here = s >= self.conf.room_signal;
        if self.adopt_next || !self.conf.room_only {
            if self.conf.room_only && here != self.in_room {
                log(format!("{} (signal {s})", if here { "in the room" } else { "not in the room" }));
            }
            self.adopt_next = false;
            self.in_room = here;
            self.pending = None;
            self.streak = 0;
            return;
        }
        if here != self.in_room {
            self.streak = if self.pending == Some(here) { self.streak + 1 } else { 1 };
            self.pending = Some(here);
            if self.streak >= self.conf.confirm_checks.max(1) {
                self.in_room = here;
                self.pending = None;
                self.streak = 0;
                log(format!("{} (signal {s})", if here { "entered the room" } else { "left the room" }));
            }
        } else {
            self.pending = None;
            self.streak = 0;
        }
    }

    fn lux_wanted_fast(&self) -> bool {
        self.conf.enabled && self.here() && !self.idle
    }

    /// Keep the worker threads' rates in step, and wake one when it should speed up.
    fn update_rates(&mut self) {
        let lux = if self.live { LIVE } else if self.lux_wanted_fast() { FAST } else { SLOW };
        let wifi = if self.live { LIVE } else if self.conf.room_only { FAST } else { SLOW };
        if self.lux_rate.swap(lux, Ordering::Relaxed) < lux {
            kick(&self.lux_kick);
        }
        if self.wifi_rate.swap(wifi, Ordering::Relaxed) < wifi {
            kick(&self.wifi_kick);
        }
    }

    fn on_lux(&mut self, result: Result<Reading, String>) {
        match result {
            Ok(r) => {
                self.lux_avg = Some(match (self.lux_avg, self.lux_at) {
                    (Some(avg), Some(at)) if self.lux_wanted_fast() => {
                        let tau = self.conf.lux_smoothing_seconds;
                        let next = smooth_lux(avg, &mut self.lux_jump, r.lux, at.elapsed().as_secs_f64(), tau);
                        if next == r.lux && (next.max(0.1) / avg.max(0.1)).ln().abs() >= SWITCH_RATIO.ln() {
                            log(format!("light switched: {} → {} lx", fmt_lux(avg), fmt_lux(next)));
                        }
                        next
                    }
                    _ => {
                        self.lux_jump = 0;
                        r.lux
                    }
                });
                self.lux_at = Some(Instant::now());
                if self.lux_ok != Some(true) || self.lux_from != r.from {
                    log(format!("light from {}: {:.1} lx", r.from, r.lux));
                }
                self.lux_ok = Some(true);
                self.lux = Some(r.lux);
                self.lux_from = r.from;
                self.lux_error = None;
            }
            Err(e) => {
                if self.lux_error.as_ref() != Some(&e) {
                    log(format!("no light reading: {e}"));
                }
                self.lux_ok = Some(false);
                self.lux = None;
                self.lux_error = Some(e);
            }
        }
    }

    /// The screen's level for the light now, when light-based dimming is active
    fn light_level(&self) -> Option<f64> {
        let c = &self.conf;
        if !(c.enabled && self.here() && self.lux_ok == Some(true)) {
            return None;
        }
        Some(level_for(self.lux_avg?, c))
    }

    /// Where the light puts the screen: its level, or Screen in the light when dimming is
    /// off, the laptop is away from the room, or there's no reading
    fn light_target(&self) -> f64 {
        self.light_level().unwrap_or(self.conf.max_brightness.clamp(1.0, 100.0))
    }

    fn target_pct(&self) -> f64 {
        self.manual.map_or_else(|| self.light_target(), |m| m.pct)
    }

    fn start_fade(&mut self, to: i64, secs: f64) {
        let cur = self.bl.get();
        if secs <= 0.0 || (to - cur).abs() <= 1 {
            self.expected = self.bl.set(to as f64);
            self.fade = None;
        } else {
            self.fade = Some(Fade { from: cur as f64, to, start: Instant::now(), secs });
        }
    }

    fn step_fade(&mut self) {
        if let Some(f) = &self.fade {
            let t = (f.start.elapsed().as_secs_f64() / f.secs).min(1.0);
            let e = t * t * (3.0 - 2.0 * t); // smoothstep: gentle start and finish
            let value = f.from + (f.to as f64 - f.from) * e;
            self.expected = self.bl.set(value);
            if t >= 1.0 {
                self.fade = None;
            }
        }
    }

    fn reload_if_changed(&mut self) {
        let m = conf_mtime();
        if m == self.mtime {
            return;
        }
        self.mtime = m;
        let old = std::mem::replace(&mut self.conf, load_conf());
        let c = &self.conf;
        log(format!(
            "config: {}, light from {}, {}, screen {}% to {}%, dark {} lx, bright {} lx",
            if c.enabled { "on" } else { "off" },
            if c.source == "homeassistant" { "Home Assistant" } else { "the laptop's sensor" },
            if c.room_only { "only in the room" } else { "anywhere" },
            c.min_brightness,
            c.max_brightness,
            c.dark_lux,
            c.bright_lux
        ));
        // A setting changed in the card: show its effect rather than a level set by hand
        if self.manual.take().is_some() {
            log("following the light again");
        }
        let source_changed =
            old.source != c.source
                || old.ha_url != c.ha_url
                || old.allow_http != c.allow_http
                || old.lux_entity != c.lux_entity
                || old.sensor_name != c.sensor_name;
        let room_changed = old.room_ap != c.room_ap || old.room_signal != c.room_signal || old.room_only != c.room_only;
        if source_changed {
            self.lux = None;
            self.lux_avg = None;
            self.lux_jump = 0;
            self.lux_ok = None;
            self.lux_error = None;
            kick(&self.lux_kick);
        }
        if room_changed {
            self.adopt_next = true;
            self.judge_room();
        }
    }

    fn tick(&mut self) {
        self.reload_if_changed();
        self.live = fs::metadata(live_path())
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < Duration::from_secs(LIVE_SECONDS));
        self.update_rates();
        let tol = (self.bl.max / 100).max(2);
        let cur = self.bl.get();

        // Idle transitions requested by the bar widget
        let want_idle = self.idle_requested && self.conf.idle_dim && !stay_awake_path().exists();
        if want_idle != self.idle {
            self.idle = want_idle;
            log(if want_idle { "idle" } else { "active" });
            if want_idle {
                let level = self.bl.raw(self.conf.idle_level).min(self.expected);
                self.start_fade(level, self.conf.idle_fade_seconds);
            } else {
                self.fade = None;
                let goal = self.bl.raw(self.target_pct());
                self.start_fade(goal, self.conf.wake_fade_seconds);
            }
            return;
        }
        let moved_by_hand = self.fade.is_none() && (cur - self.expected).abs() > tol;
        if self.idle {
            if !moved_by_hand {
                self.step_fade();
                return;
            }
            // Brightness keys or the display slider while dimmed: they're back, even if
            // nothing told us so. Stay awake until the next idle.
            self.idle = false;
            self.idle_requested = false;
            log("active (brightness changed by hand)");
        }

        // Someone else moved the backlight (brightness keys, Omarchy's display slider): hold it
        if (cur - self.expected).abs() > tol {
            self.fade = None;
            self.expected = cur;
            let pct = self.bl.pct(cur);
            self.manual = Some(Manual { pct, against: self.light_target() });
            log(format!("set by hand to {pct:.0}%: holding it until the light changes"));
            return;
        }
        if let Some(m) = self.manual {
            if (self.light_target() - m.against).abs() >= HOLD_POINTS {
                self.manual = None;
                log("the light changed: following it again");
            }
        }

        let goal = self.bl.raw(self.target_pct());
        let min_step = self.bl.raw(self.conf.min_step_percent);
        if let Some(f) = &self.fade {
            if (goal - f.to).abs() > min_step {
                // Head for the new level but finish when this fade would have, so a change
                // takes the fade time however the light moves on the way (with a moment's
                // grace near the end, rather than a jump)
                let left = f.secs - f.start.elapsed().as_secs_f64();
                self.start_fade(goal, left.max(self.conf.fade_seconds.min(1.0)));
            }
            self.step_fade();
        } else if (goal - cur).abs() > tol {
            // Small steps wait for a bigger one, except to settle at either end of the range
            let ends = [self.conf.min_brightness, self.conf.max_brightness];
            let at_end = ends.iter().any(|e| (goal - self.bl.raw(*e)).abs() <= tol);
            if at_end || (goal - cur).abs() >= min_step {
                self.start_fade(goal, self.conf.fade_seconds);
            }
        }
    }

    fn write_status(&mut self) {
        let c = &self.conf;
        let level = self.light_level();
        let target = self.target_pct();
        let round1 = |v: Option<f64>| v.map(|x| (x * 10.0).round() / 10.0);
        let groups = group_aps(&self.aps);
        let radio = room_radio(&self.aps, &c.room_ap);
        let room_group = groups.iter().find(|g| radio.first().is_some_and(|r| g.iter().any(|a| a.bssid == r.bssid)));
        // Every setting, so the widget can show and change them all, then what the service sees
        let mut s = serde_json::to_value(c).unwrap_or_else(|_| json!({}));
        let seen = json!({
            "token_set": fs::metadata(token_path()).is_ok_and(|m| m.len() > 0),
            "lux_ok": self.lux_ok,
            "lux": round1(self.lux),
            "lux_avg": round1(self.lux_avg),
            "lux_error": self.lux_error,
            "lux_from": self.lux_from,
            "room_group": room_group.map(|g| g[0].bssid.as_str()),
            "room_ap_name": room_group.map(|g| group_json(g)["name"].clone()),
            "signal": self.signal,
            "in_room": self.in_room,
            "here": self.here(),
            "wifi_error": self.wifi_error,
            "aps": if self.live { groups.iter().take(16).map(|g| group_json(g)).collect::<Vec<_>>() } else { Vec::new() },
            "live": self.live,
            "level_for_light": self.lux_avg.map(|l| level_for(l, c).round()),
            "light_level": level.map(f64::round),
            "target": target.round(),
            "brightness": self.bl.pct(self.bl.get()).round(),
            "manual": self.manual.is_some(),
            "idle": self.idle,
            "fading": self.fade.is_some(),
        });
        if let (Some(all), Value::Object(seen)) = (s.as_object_mut(), seen) {
            all.extend(seen);
        }
        let changed = self.last_status.as_ref() != Some(&s);
        // During a fade the brightness changes every frame; a few updates a second is plenty
        if changed && (self.fade.is_none() || self.last_write.elapsed() >= Duration::from_millis(250)) {
            let mut out = s.clone();
            out["updated"] = json!(unix_time());
            let _ = write_atomic(&status_path(), &(out.to_string() + "\n"));
            self.last_status = Some(s);
            self.last_write = Instant::now();
        }
    }

    fn run(mut self) {
        let _ = fs::write(pid_path(), std::process::id().to_string());
        log("starting");
        let (tx, rx) = mpsc::channel::<Event>();
        spawn_signal_thread(tx.clone());
        let (lux_kick, lux_rx) = mpsc::channel::<()>();
        let (wifi_kick, wifi_rx) = mpsc::channel::<()>();
        self.lux_kick = Some(lux_kick);
        self.wifi_kick = Some(wifi_kick);
        self.update_rates();
        spawn_lux_thread(tx.clone(), self.lux_rate.clone(), lux_rx);
        spawn_wifi_thread(tx, self.wifi_rate.clone(), wifi_rx);
        loop {
            self.tick();
            self.write_status();
            let wait = if self.fade.is_some() { Duration::from_millis(33) } else { Duration::from_secs(1) };
            let mut ev = match rx.recv_timeout(wait) {
                Ok(e) => Some(e),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(Event::Quit),
            };
            while let Some(e) = ev.take() {
                match e {
                    Event::Idle(b) => self.idle_requested = b,
                    // tick() notices a new config or live mode; the token is read on each poll
                    Event::Reload => kick(&self.lux_kick),
                    Event::Wifi(result) => self.on_wifi(result),
                    Event::Lux(result) => self.on_lux(result),
                    Event::Quit => {
                        self.shutdown();
                        return;
                    }
                }
                ev = rx.try_recv().ok();
            }
        }
    }

    fn shutdown(&mut self) {
        log("stopping");
        // Don't leave the screen idle-dark; otherwise it stays where it is
        if self.idle {
            self.bl.set(self.bl.raw(self.target_pct()) as f64);
        }
        let _ = fs::remove_file(pid_path());
        let _ = fs::remove_file(status_path());
    }
}

fn unix_time() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn spawn_signal_thread(tx: Sender<Event>) {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM, SIGUSR1, SIGUSR2};
    let mut signals = signal_hook::iterator::Signals::new([SIGUSR1, SIGUSR2, SIGHUP, SIGTERM, SIGINT]).expect("signals");
    thread::spawn(move || {
        for sig in signals.forever() {
            let ev = match sig {
                SIGUSR1 => Event::Idle(true),
                SIGUSR2 => Event::Idle(false),
                SIGHUP => Event::Reload,
                _ => Event::Quit,
            };
            if tx.send(ev).is_err() {
                break;
            }
        }
    });
}

/// Waits `secs` or until kicked. Extra kicks that piled up count as one.
/// Returns false when the service has gone.
fn wait_or_kick(kick: &Receiver<()>, secs: f64) -> bool {
    match kick.recv_timeout(Duration::from_secs_f64(secs.max(0.5))) {
        Err(RecvTimeoutError::Disconnected) => false,
        _ => {
            while kick.try_recv().is_ok() {}
            true
        }
    }
}

/// nmcli can take a couple of seconds; scanning in its own thread keeps fades smooth.
/// Scans only when needed: for the room check, or quickly while the widget is open.
fn spawn_wifi_thread(tx: Sender<Event>, rate: Arc<AtomicU8>, kick: Receiver<()>) {
    thread::spawn(move || loop {
        let r = rate.load(Ordering::Relaxed);
        if r != SLOW {
            // A forced rescan can be refused right after another; fall back to the cached list.
            let result = wifi_scan(r == LIVE).or_else(|_| wifi_scan(false));
            if tx.send(Event::Wifi(result)).is_err() {
                break;
            }
        }
        let secs = match rate.load(Ordering::Relaxed) {
            SLOW => 3600.0,
            FAST => load_conf().wifi_check_seconds.max(10.0),
            _ => LIVE_SCAN_GAP,
        };
        if !wait_or_kick(&kick, secs) {
            break;
        }
    });
}

/// Light readings run here so a slow or unreachable Home Assistant never stalls fades
/// or setting changes.
fn spawn_lux_thread(tx: Sender<Event>, rate: Arc<AtomicU8>, kick: Receiver<()>) {
    thread::spawn(move || {
        let (agent, dns) = ha_agent();
        loop {
            let conf = load_conf();
            let result = read_lux(&agent, &conf);
            if result.is_err() {
                dns.expire();
            }
            if tx.send(Event::Lux(result)).is_err() {
                break;
            }
            let secs = match rate.load(Ordering::Relaxed) {
                SLOW => conf.idle_poll_seconds,
                FAST => conf.poll_seconds,
                _ => LIVE_LUX_SECONDS,
            };
            if !wait_or_kick(&kick, secs.max(1.0)) {
                break;
            }
        }
    });
}

// ---------- CLI ----------
fn service_pid() -> Option<i32> {
    let pid: i32 = fs::read_to_string(pid_path()).ok()?.trim().parse().ok()?;
    // signal 0 checks the process exists
    let alive = unsafe { libc_kill(pid, 0) } == 0;
    alive.then_some(pid)
}

extern "C" {
    #[link_name = "kill"]
    fn libc_kill(pid: i32, sig: i32) -> i32;
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

/// Wake the service so it applies a change now.
fn notify_service() {
    if let Some(pid) = service_pid() {
        unsafe { libc_kill(pid, signal_hook::consts::SIGHUP) };
    }
}

fn idle_cmd(go_idle: bool) {
    use signal_hook::consts::{SIGUSR1, SIGUSR2};
    if let Some(pid) = service_pid() {
        unsafe { libc_kill(pid, if go_idle { SIGUSR1 } else { SIGUSR2 }) };
        return;
    }
    // Service not running: a plain dim and restore, like a basic idle daemon
    let mark = run_dir().join("roomlux-idle");
    let bctl = |args: &[&str]| {
        let _ = Command::new("brightnessctl").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status();
    };
    if go_idle {
        if !load_conf().idle_dim || stay_awake_path().exists() || mark.exists() {
            return;
        }
        bctl(&["-q", "-s"]);
        bctl(&["-q", "set", &format!("{}%", load_conf().idle_level)]);
        let _ = fs::write(&mark, "");
    } else if mark.exists() {
        bctl(&["-q", "-r"]);
        let _ = fs::remove_file(&mark);
    }
}

fn fmt_lux(lux: f64) -> String {
    if lux < 10.0 {
        format!("{:.1}", lux)
    } else {
        format!("{:.0}", lux)
    }
}

/// Checks a value for a setting and returns it as it will be stored.
fn parse_setting(key: &str, value: &str, conf: &Config) -> Result<Value, String> {
    let boolean = |v: &str| match v.to_lowercase().as_str() {
        "true" | "on" | "1" | "yes" => Ok(json!(true)),
        "false" | "off" | "0" | "no" => Ok(json!(false)),
        _ => Err("use true or false".to_string()),
    };
    match key {
        "enabled" | "room_only" | "idle_dim" | "show_level" | "allow_http" => boolean(value),
        "source" => match value {
            "sensor" | "homeassistant" => Ok(json!(value)),
            _ => Err("use sensor (the laptop's own) or homeassistant".into()),
        },
        "sensor_name" => {
            if value == "auto" || value.is_empty() {
                Ok(json!(""))
            } else if value.len() <= 64 && value.chars().all(|c| c.is_ascii_alphanumeric() || "_-.:".contains(c)) {
                Ok(json!(value))
            } else {
                Err("use an IIO device name (like als or iio:device0), or auto".into())
            }
        }
        "ha_url" => {
            let v = value.trim().trim_end_matches('/');
            let rest = v.strip_prefix("https://").or_else(|| v.strip_prefix("http://")).unwrap_or("");
            if rest.is_empty() || v.len() > 200 || v.contains(char::is_whitespace) {
                Err("use an address like https://homeassistant.local:8123".into())
            } else {
                Ok(json!(v))
            }
        }
        "lux_entity" => {
            if valid_entity(value) {
                Ok(json!(value))
            } else {
                Err("use a Home Assistant entity id, like sensor.office_illuminance".into())
            }
        }
        "room_ap" => {
            let v = value.to_ascii_uppercase();
            if v == "NONE" || v.is_empty() {
                Ok(json!(""))
            } else if valid_bssid(&v) {
                Ok(json!(v))
            } else {
                Err("use an access point address like 6C:63:F8:00:00:01 (see roomlux wifi), or none".into())
            }
        }
        _ => {
            let (lo, hi, int) = match key {
                "fade_seconds" => (0.0, 30.0, false),
                "min_brightness" => (1.0, 100.0, true),
                "max_brightness" => (1.0, 100.0, true),
                "dark_lux" => (0.0, 100_000.0, false),
                "bright_lux" => (0.1, 200_000.0, false),
                "room_signal" => (1.0, 100.0, true),
                "idle_level" => (1.0, 100.0, true),
                "idle_after" => (15.0, 3600.0, true),
                "idle_fade_seconds" => (0.0, 10.0, false),
                "wake_fade_seconds" => (0.0, 5.0, false),
                "poll_seconds" => (1.0, 300.0, false),
                "idle_poll_seconds" => (5.0, 3600.0, false),
                "wifi_check_seconds" => (10.0, 3600.0, false),
                "lux_smoothing_seconds" => (1.0, 600.0, false),
                "confirm_checks" => (1.0, 10.0, true),
                "min_step_percent" => (0.0, 20.0, false),
                _ => return Err(format!("there's no setting called {key}. Run roomlux help for the list")),
            };
            let n: f64 = value.trim().parse().map_err(|_| format!("{value} is not a number"))?;
            if !n.is_finite() {
                return Err(format!("{value} is not a number"));
            }
            let n = n.clamp(lo, hi);
            if key == "min_brightness" && n.round() > conf.max_brightness {
                return Err(format!("{}% is brighter than the screen in the light ({}%)", n.round(), conf.max_brightness));
            }
            if key == "max_brightness" && n.round() < conf.min_brightness {
                return Err(format!("{}% is darker than the screen in the dark ({}%)", n.round(), conf.min_brightness));
            }
            if key == "dark_lux" && n >= conf.bright_lux {
                return Err(format!("{} lx is brighter than your bright level ({} lx)", fmt_lux(n), fmt_lux(conf.bright_lux)));
            }
            if key == "bright_lux" && n <= conf.dark_lux {
                return Err(format!("{} lx is darker than your dark level ({} lx)", fmt_lux(n), fmt_lux(conf.dark_lux)));
            }
            Ok(if int { json!(n.round() as i64) } else { json!((n * 100.0).round() / 100.0) })
        }
    }
}

fn store_setting(key: &str, v: &Value) -> Result<(), String> {
    let mut obj: Map<String, Value> = fs::read_to_string(conf_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    obj.insert(key.into(), v.clone());
    fs::create_dir_all(conf_dir()).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(&Value::Object(obj)).unwrap() + "\n";
    write_atomic(&conf_path(), &text).map_err(|e| e.to_string())
}

fn set_cmd(key: &str, value: &str) -> Result<(), String> {
    let v = parse_setting(key, value, &load_conf())?;
    store_setting(key, &v)?;
    notify_service();
    println!("{key} = {v}");
    Ok(())
}

/// Screen in the light starts at the brightness the user already had: the level they last
/// chose (kept by versions before it was a setting), or else the screen as it is now.
fn init_max_brightness(now_pct: f64) {
    let read = |p: PathBuf| fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let conf = read(conf_path());
    if conf.as_ref().is_some_and(|c| c.get("max_brightness").is_some()) || (conf.is_none() && conf_path().exists()) {
        return; // already set, or the file is unreadable: leave it alone
    }
    let saved = read(state_path()).and_then(|st| st["user_pct"].as_f64());
    let start = saved.unwrap_or(now_pct).round().clamp(5.0, 100.0).max(load_conf().min_brightness);
    match store_setting("max_brightness", &json!(start)) {
        Ok(()) => log(format!("screen in the light starts at {start}%")),
        Err(e) => log(format!("couldn't save the screen in the light: {e}")),
    }
}

fn calibrate(what: &str) -> Result<(), String> {
    let st: Value = fs::read_to_string(status_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .ok_or("the roomlux service isn't running")?;
    if what == "room" {
        if st["room_ap"].as_str().unwrap_or("").is_empty() {
            return Err("choose the room's access point first".into());
        }
        let s = st["signal"].as_i64().filter(|s| *s > 0).ok_or("the room's access point isn't in range")?;
        return set_cmd("room_signal", &(s - ROOM_EDGE_MARGIN).clamp(1, 100).to_string());
    }
    let lux = st["lux"].as_f64().ok_or("there's no light reading yet")?;
    set_cmd(if what == "dark" { "dark_lux" } else { "bright_lux" }, &lux.to_string())
}

fn token_cmd(clear: bool) -> Result<(), String> {
    if clear {
        match fs::remove_file(token_path()) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
        notify_service();
        println!("Token removed.");
        return Ok(());
    }
    let mut line = String::new();
    io::stdin().lock().take(8192).read_line(&mut line).map_err(|e| e.to_string())?;
    let token = line.trim();
    if token.is_empty() {
        return Err("no token given".into());
    }
    if token.len() > 4096 || !token.chars().all(|c| c.is_ascii_graphic()) {
        return Err("that doesn't look like a Home Assistant token".into());
    }
    fs::create_dir_all(conf_dir()).map_err(|e| e.to_string())?;
    write_secret(&token_path(), token).map_err(|e| e.to_string())?;
    notify_service();
    println!("Token saved.");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Err(e) = dispatch(&a) {
        eprintln!("roomlux: {e}");
        std::process::exit(1);
    }
}

fn dispatch(a: &[&str]) -> Result<(), String> {
    match a {
        ["run"] => {
            Service::new().run();
            Ok(())
        }
        ["idle"] => {
            idle_cmd(true);
            Ok(())
        }
        ["active"] => {
            idle_cmd(false);
            Ok(())
        }
        ["set", key, value] => set_cmd(key, value),
        ["toggle"] => set_cmd("enabled", if load_conf().enabled { "false" } else { "true" }),
        ["calibrate", what @ ("dark" | "bright" | "room")] => calibrate(what),
        ["token"] => token_cmd(false),
        ["token", "--clear"] => token_cmd(true),
        ["sensors"] => {
            let (agent, _) = ha_agent();
            let list = ha_sensors(&agent, &load_conf(), &read_token())?;
            println!("{}", Value::Array(list));
            Ok(())
        }
        ["als"] => {
            println!("{}", Value::Array(list_als(Path::new(IIO_DIR))));
            Ok(())
        }
        ["wifi"] => {
            let aps = wifi_scan(true).or_else(|_| wifi_scan(false))?;
            let groups: Vec<Value> = group_aps(&aps).iter().map(|g| group_json(g)).collect();
            println!("{}", serde_json::to_string_pretty(&groups).unwrap());
            Ok(())
        }
        ["live"] => {
            fs::write(live_path(), "").map_err(|e| e.to_string())?;
            notify_service();
            Ok(())
        }
        ["status"] => {
            match fs::read_to_string(status_path()) {
                Ok(t) => print!("{t}"),
                Err(_) => println!("Service not running."),
            }
            Ok(())
        }
        _ => {
            println!("{USAGE}");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_goes_from_dark_to_light_on_a_log_scale() {
        let c = Config { dark_lux: 10.0, bright_lux: 1000.0, min_brightness: 10.0, max_brightness: 100.0, ..Config::default() };
        assert_eq!(level_for(0.0, &c), 10.0);
        assert_eq!(level_for(10.0, &c), 10.0);
        assert_eq!(level_for(1000.0, &c), 100.0);
        assert_eq!(level_for(50_000.0, &c), 100.0);
        assert!((level_for(100.0, &c) - 55.0).abs() < 0.01); // halfway in log terms
        // Screen in the light below 100%: the same curve, ending there
        let c = Config { max_brightness: 70.0, ..c };
        assert_eq!(level_for(1000.0, &c), 70.0);
        assert!((level_for(100.0, &c) - 40.0).abs() < 0.01);
    }

    #[test]
    fn copes_with_odd_calibration() {
        let c = Config { dark_lux: 0.0, bright_lux: 0.0, min_brightness: 5.0, ..Config::default() };
        let v = level_for(0.5, &c);
        assert!((5.0..=100.0).contains(&v));
        // Dark brighter than light can't come from the card, but a hand edit could do it
        let c = Config { min_brightness: 80.0, max_brightness: 40.0, ..Config::default() };
        assert_eq!(level_for(0.0, &c), 40.0);
        assert_eq!(level_for(1e6, &c), 40.0);
    }

    #[test]
    fn parses_nmcli_with_escapes() {
        let text = "*:02\\:00\\:5E\\:10\\:20\\:30:70:5260 MHz:Home\n \
                    :0A\\:00\\:5E\\:10\\:20\\:30:72:5260 MHz:Guest\\: net\n \
                    :02\\:00\\:5E\\:10\\:20\\:30:60:5260 MHz:Home\n \
                    :02\\:00\\:5E\\:10\\:99\\:99:40:2437 MHz:\n\
                    garbage\n";
        let aps = parse_aps(text);
        assert_eq!(aps.len(), 3);
        assert_eq!(aps[0].bssid, "0A:00:5E:10:20:30");
        assert_eq!(aps[0].ssid, "Guest: net");
        let home = aps.iter().find(|a| a.bssid == "02:00:5E:10:20:30").unwrap();
        assert_eq!(home.signal, 70); // the stronger duplicate wins
        assert!(home.connected);
        assert_eq!(home.freq, 5260);
    }

    #[test]
    fn groups_networks_on_one_radio() {
        let aps = parse_aps(
            "*:02\\:00\\:5E\\:10\\:20\\:30:70:5260 MHz:Home\n \
             :0A\\:00\\:5E\\:10\\:20\\:30:72:5260 MHz:Guest\n \
             :02\\:00\\:5E\\:10\\:20\\:31:50:2437 MHz:Home\n",
        );
        let groups = group_aps(&aps);
        assert_eq!(groups.len(), 2);
        let g = group_json(&groups[0]);
        assert_eq!(g["name"], "Guest, Home");
        assert_eq!(g["band"], "5 GHz");
        assert_eq!(g["connected"], true);
        assert_eq!(g["signal"], 72);
    }

    #[test]
    fn room_signal_uses_the_whole_radio() {
        let aps = parse_aps(
            "*:02\\:00\\:5E\\:10\\:20\\:30:69:5260 MHz:Home\n \
             :0A\\:00\\:5E\\:10\\:20\\:30:84:5260 MHz:Guest\n \
             :06\\:00\\:5E\\:10\\:20\\:30:99:2437 MHz:Other band, same tail\n",
        );
        let radio = room_radio(&aps, "02:00:5E:10:20:30");
        assert_eq!(radio.iter().map(|a| a.signal).max(), Some(84));
        assert!(room_radio(&aps, "").is_empty());
        assert!(room_radio(&aps, "02:00:5E:10:77:77").is_empty());
    }

    #[test]
    fn reads_an_iio_light_sensor() {
        let base = std::env::temp_dir().join(format!("roomlux-iio-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let gyro = base.join("iio:device0");
        let als = base.join("iio:device1");
        fs::create_dir_all(&gyro).unwrap();
        fs::create_dir_all(&als).unwrap();
        fs::write(gyro.join("name"), "gyro\n").unwrap();
        fs::write(gyro.join("in_anglvel_x_raw"), "5\n").unwrap();
        fs::write(als.join("name"), "als\n").unwrap();
        fs::write(als.join("in_illuminance_raw"), "250\n").unwrap();
        fs::write(als.join("in_illuminance_scale"), "0.5\n").unwrap();
        fs::write(als.join("in_illuminance_offset"), "10\n").unwrap();
        let r = read_als(&base, "").unwrap();
        assert_eq!(r.from, "als");
        assert_eq!(r.lux, 130.0);
        // a processed channel wins and is already in lux
        fs::write(als.join("in_illuminance_input"), "321.5\n").unwrap();
        assert_eq!(read_als(&base, "als").unwrap().lux, 321.5);
        assert!(read_als(&base, "gyro").is_err());
        let found = list_als(&base);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["name"], "als");
        assert_eq!(found[0]["id"], "iio:device1");
        assert!(read_als(&base.join("missing"), "").is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn checks_settings() {
        let c = Config::default();
        assert_eq!(parse_setting("source", "homeassistant", &c).unwrap(), "homeassistant");
        assert!(parse_setting("source", "x", &c).is_err());
        assert_eq!(parse_setting("ha_url", "https://ha.example/", &c).unwrap(), "https://ha.example");
        assert!(parse_setting("ha_url", "http://ha.local:8123; rm -rf /", &c).is_err());
        assert!(parse_setting("ha_url", "ftp://ha.local", &c).is_err());
        assert!(parse_setting("ha_url", "https://", &c).is_err());
        assert_eq!(parse_setting("ha_url", "http://ha.local:8123/", &c).unwrap(), "http://ha.local:8123");
        assert_eq!(parse_setting("allow_http", "on", &c).unwrap(), true);
        // The token never goes to a plain http address unless that's allowed
        let (agent, _) = ha_agent();
        let mut plain = Config { ha_url: "http://127.0.0.1:9".into(), ..Config::default() };
        assert!(ha_get(&agent, &plain, "token", "/api/").unwrap_err().contains("plain http"));
        plain.allow_http = true;
        assert!(!ha_get(&agent, &plain, "token", "/api/").unwrap_err().contains("plain http"));
        assert!(parse_setting("lux_entity", "sensor.Bad Name", &c).is_err());
        assert_eq!(parse_setting("room_ap", "02:00:5e:10:20:30", &c).unwrap(), "02:00:5E:10:20:30");
        assert_eq!(parse_setting("room_ap", "none", &c).unwrap(), "");
        assert!(parse_setting("room_ap", "02:00:5E:10:20", &c).is_err());
        assert_eq!(parse_setting("room_signal", "140", &c).unwrap(), 100);
        assert!(parse_setting("dark_lux", "2000", &c).is_err()); // above bright (1000)
        assert!(parse_setting("bright_lux", "5", &c).is_err()); // below dark (10)
        assert!(parse_setting("max_brightness", "NaN", &c).is_err());
        assert!(parse_setting("min_brightness", "60", &Config { max_brightness: 50.0, ..Config::default() }).is_err());
        assert!(parse_setting("max_brightness", "20", &Config { min_brightness: 30.0, ..Config::default() }).is_err());
        assert_eq!(parse_setting("max_brightness", "77", &c).unwrap(), 77);
        assert_eq!(parse_setting("show_level", "off", &c).unwrap(), false);
        assert!(parse_setting("nope", "1", &c).is_err());
    }

    #[test]
    fn reads_home_assistant_answers_within_limits() {
        // A sensor's answer: only the state is kept, odd attribute types are fine
        let one = r#"{"entity_id":"sensor.desk_lux","state":"266","attributes":{"friendly_name":5,"extra":[1,{"a":null}]}}"#;
        let s: HaState = ha_json(one.as_bytes(), HA_STATE_LIMIT).unwrap();
        assert_eq!(s.state.as_deref(), Some("266"));
        assert_eq!(s.attributes.friendly_name, None);
        // An answer over the limit is refused, not read into memory
        let huge = format!(r#"{{"state":"1","attributes":{{"x":"{}"}}}}"#, "a".repeat(HA_STATE_LIMIT as usize));
        assert!(ha_json::<HaState>(huge.as_bytes(), HA_STATE_LIMIT).unwrap_err().contains("over 64 KB"));
        assert!(ha_json::<HaState>(b"{not json".as_slice(), HA_STATE_LIMIT).unwrap_err().starts_with("unexpected"));
        // The list keeps only valid light sensors, sorted by name
        let list = r#"[
            {"entity_id":"light.desk","state":"on","attributes":{"friendly_name":"Desk lamp"}},
            {"entity_id":"sensor.b","state":"12.5","attributes":{"device_class":"illuminance","friendly_name":"Hall"}},
            {"entity_id":"sensor.a","state":"unavailable","attributes":{"unit_of_measurement":"lx"}},
            {"entity_id":"sensor.Bad Id","state":"1","attributes":{"unit_of_measurement":"lx"}},
            {"entity_id":"sensor.c","state":"3","attributes":{"device_class":7,"forecast":[{"t":1}]}}
        ]"#;
        let found = sensor_list(list.as_bytes()).unwrap();
        assert_eq!(found, vec![
            json!({"entity_id": "sensor.b", "name": "Hall", "lux": 12.5}),
            json!({"entity_id": "sensor.a", "name": "sensor.a", "lux": null}),
        ]);
        assert!(sensor_list(br#"{"state":"1"}"#.as_slice()).unwrap_err().starts_with("unexpected"));
    }

    #[test]
    fn follows_a_light_switch_quickly_and_ignores_shadows() {
        let mut jump = 0;
        // Lights off: the first low reading might be a shadow, the second is taken at once
        let a = smooth_lux(280.0, &mut jump, 16.5, 5.0, 30.0);
        assert_eq!(a, 280.0);
        assert_eq!(smooth_lux(a, &mut jump, 15.9, 5.0, 30.0), 15.9);
        // A passing shadow: one low reading, then back
        let mut jump = 0;
        let a = smooth_lux(280.0, &mut jump, 20.0, 5.0, 30.0);
        assert_eq!(smooth_lux(a, &mut jump, 279.0, 5.0, 30.0).round(), 280.0);
        // Flicker under the switch ratio is averaged, not followed
        let mut jump = 0;
        let mut avg = 14.0;
        for lux in [10.4, 18.9, 12.0, 19.5, 10.6, 18.6, 9.5, 21.6] {
            avg = smooth_lux(avg, &mut jump, lux, 5.0, 30.0);
            assert!((11.0..18.0).contains(&avg), "{avg}");
        }
        // On a log scale halving and doubling move the average equally far
        let (mut j1, mut j2) = (0, 0);
        let down = smooth_lux(100.0, &mut j1, 50.0, 5.0, 30.0);
        let up = smooth_lux(100.0, &mut j2, 200.0, 5.0, 30.0);
        assert!(((100.0 / down) - (up / 100.0)).abs() < 1e-9);
    }

}
