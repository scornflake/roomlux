//! roomlux: dim a laptop screen to suit the room's light level, only when in that room.
//!
//! Lux comes from Home Assistant. Being "in the room" is decided by a Wi-Fi
//! fingerprint, learned with `roomlux learn office` (and optionally `learn away`
//! elsewhere). roomlux also performs the idle dim for hypridle, so only one
//! program ever moves the backlight and every change can fade.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

const USAGE: &str = "roomlux: dim the screen to suit the room's light, only when in that room

  roomlux learn office|away [--samples N]   record where you are now
  roomlux where                             classify the current location once
  roomlux forget [office|away]              drop learned samples
  roomlux status                            what the service sees (JSON)
  roomlux set KEY VALUE                     enabled, location, strength, fade_seconds, ...
  roomlux toggle                            turn lux dimming on or off
  roomlux idle | active                     called by hypridle
  roomlux run                               the service loop";

// ---------- Paths ----------
fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
}
fn conf_dir() -> PathBuf {
    home().join(".config/roomlux")
}
fn conf_path() -> PathBuf {
    conf_dir().join("config.json")
}
fn prints_path() -> PathBuf {
    conf_dir().join("fingerprints.json")
}
fn token_path() -> PathBuf {
    conf_dir().join("ha-token")
}
fn run_dir() -> PathBuf {
    PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into()))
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
fn stay_awake_path() -> PathBuf {
    home().join(".local/state/omarchy/indicators/stay-awake")
}

fn log(msg: impl AsRef<str>) {
    // journald adds timestamps; keep the line short
    println!("{}", msg.as_ref());
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

// ---------- Config ----------
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    enabled: bool,
    /// auto (Wi-Fi), office, or away
    location: String,
    /// 0 = no dimming, 1 = the curve as written, 2 = twice as much
    strength: f64,
    /// fade for lux-driven changes and returning to your level
    fade_seconds: f64,
    idle_level: f64,
    idle_fade_seconds: f64,
    wake_fade_seconds: f64,
    /// lux dimming never goes below this percent
    min_brightness: f64,
    ha_url: String,
    lux_entity: String,
    /// lux poll while dimming is active
    poll_seconds: f64,
    /// lux poll otherwise, to keep the widget current
    idle_poll_seconds: f64,
    wifi_check_seconds: f64,
    /// [lux, max brightness %] pairs, interpolated on a log scale
    curve: Vec<[f64; 2]>,
    lux_smoothing_seconds: f64,
    min_step_percent: f64,
    office_threshold: f64,
    min_signal: i64,
    confirm_checks: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: true,
            location: "auto".into(),
            strength: 1.0,
            fade_seconds: 5.0,
            idle_level: 10.0,
            idle_fade_seconds: 2.0,
            wake_fade_seconds: 0.4,
            min_brightness: 5.0,
            ha_url: "http://homeassistant.local:8123".into(),
            lux_entity: String::new(),
            poll_seconds: 5.0,
            idle_poll_seconds: 60.0,
            wifi_check_seconds: 60.0,
            curve: vec![
                [0.0, 10.0],
                [10.0, 20.0],
                [50.0, 35.0],
                [150.0, 50.0],
                [300.0, 65.0],
                [600.0, 85.0],
                [1000.0, 100.0],
            ],
            lux_smoothing_seconds: 30.0,
            min_step_percent: 3.0,
            office_threshold: 15.0,
            min_signal: 35,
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

// ---------- Wi-Fi fingerprint ----------
type Scan = HashMap<String, i64>;
type Prints = HashMap<String, Vec<Scan>>;

fn wifi_scan(rescan: &str) -> std::io::Result<Scan> {
    let out = Command::new("nmcli")
        .args(["-t", "-f", "BSSID,SIGNAL", "dev", "wifi", "list", "--rescan", rescan])
        .stderr(Stdio::null())
        .output()?;
    Ok(parse_nmcli(&String::from_utf8_lossy(&out.stdout)))
}

fn parse_nmcli(text: &str) -> Scan {
    let mut scan = Scan::new();
    for line in text.lines() {
        // nmcli escapes the colons inside the BSSID: 02\:00\:5E\:10\:20\:30:85
        let line = line.replace("\\:", "-");
        if let Some((bssid, sig)) = line.rsplit_once(':') {
            if let Ok(sig) = sig.parse::<i64>() {
                let b = bssid.replace('-', ":");
                let e = scan.entry(b).or_insert(0);
                *e = (*e).max(sig);
            }
        }
    }
    scan
}

fn load_prints() -> Prints {
    fs::read_to_string(prints_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn distance(a: &Scan, b: &Scan, min_signal: i64) -> f64 {
    let mut keys: Vec<&String> = a.iter().chain(b.iter()).filter(|(_, v)| **v >= min_signal).map(|(k, _)| k).collect();
    keys.sort();
    keys.dedup();
    if keys.is_empty() {
        return 999.0;
    }
    let sum: i64 = keys.iter().map(|k| (a.get(*k).unwrap_or(&0) - b.get(*k).unwrap_or(&0)).abs()).sum();
    sum as f64 / keys.len() as f64
}

/// (in_office, nearest label, distance)
fn classify(scan: &Scan, conf: &Config, prints: &Prints) -> (bool, String, f64) {
    let mut best = ("away".to_string(), 999.0);
    for (label, samples) in prints {
        for s in samples {
            let d = distance(scan, s, conf.min_signal);
            if d < best.1 {
                best = (label.clone(), d);
            }
        }
    }
    let here = if prints.contains_key("away") {
        best.0 == "office"
    } else {
        best.0 == "office" && best.1 <= conf.office_threshold
    };
    (here, best.0, best.1)
}

// ---------- Home Assistant ----------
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

fn read_lux(agent: &ureq::Agent, conf: &Config, token: &str) -> Result<f64, String> {
    if conf.lux_entity.is_empty() {
        return Err("no lux sensor set. Run: roomlux set lux_entity sensor.your_lux_sensor".into());
    }
    if token.is_empty() {
        return Err(format!("no Home Assistant token in {}", token_path().display()));
    }
    let url = format!("{}/api/states/{}", conf.ha_url, conf.lux_entity);
    let v: Value = agent
        .get(&url)
        .set("Authorization", &format!("Bearer {token}"))
        .call()
        .map_err(|e| e.to_string())?
        .into_json()
        .map_err(|e| e.to_string())?;
    let state = v.get("state").and_then(Value::as_str).unwrap_or("");
    state.parse::<f64>().map_err(|_| format!("sensor state is {state:?}"))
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

fn base_ceiling(lux: f64, curve: &[[f64; 2]]) -> f64 {
    if curve.is_empty() {
        return 100.0;
    }
    let x = (lux.max(0.0) + 1.0).log10();
    let pts: Vec<(f64, f64)> = curve.iter().map(|[l, p]| ((l + 1.0).log10(), *p)).collect();
    if x <= pts[0].0 {
        return pts[0].1;
    }
    for w in pts.windows(2) {
        let ((x0, p0), (x1, p1)) = (w[0], w[1]);
        if x <= x1 {
            return p0 + (p1 - p0) * (x - x0) / (x1 - x0);
        }
    }
    pts[pts.len() - 1].1
}

fn apply_strength(base: f64, strength: f64, floor: f64) -> f64 {
    (100.0 - (100.0 - base) * strength).clamp(floor, 100.0)
}

// ---------- Service ----------
enum Event {
    Idle(bool),
    /// `roomlux set` changed the config: wake now instead of on the next tick
    Reload,
    Scan(bool, String, f64),
    Lux(Result<f64, String>),
    Quit,
}

struct Fade {
    from: f64,
    to: i64,
    start: Instant,
    secs: f64,
}

struct Service {
    bl: Backlight,
    conf: Config,
    mtime: Option<SystemTime>,
    /// tells the lux thread whether to poll fast (dimming active) or slowly
    lux_active: Arc<AtomicBool>,
    lux_kick: Option<Sender<()>>,
    in_office: bool,
    pending: Option<bool>,
    streak: u32,
    first_scan: bool,
    nearest: String,
    dist: f64,
    lux: Option<f64>,
    lux_avg: Option<f64>,
    ha_ok: Option<bool>,
    user_pct: f64,
    expected: i64,
    override_cap: Option<f64>,
    fade: Option<Fade>,
    idle_requested: bool,
    idle: bool,
    last_status: Option<Value>,
    last_write: Instant,
    last_state: Option<(i64, i64)>,
}

impl Service {
    fn new() -> Self {
        let bl = Backlight::new();
        let conf = load_conf();
        let cur = bl.get();
        let mut user_pct = bl.pct(cur);
        // After a restart the screen may still be at a level we set: keep the user's own level.
        if let Some(st) = fs::read_to_string(state_path()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            let expected = st["expected"].as_i64().unwrap_or(-1000);
            if (cur - expected).abs() <= (bl.max / 100).max(2) {
                if let Some(u) = st["user_pct"].as_f64() {
                    user_pct = u;
                }
            }
        }
        Service {
            mtime: conf_mtime(),
            conf,
            lux_active: Arc::new(AtomicBool::new(false)),
            lux_kick: None,
            in_office: false,
            pending: None,
            streak: 0,
            first_scan: true,
            nearest: "away".into(),
            dist: 999.0,
            lux: None,
            lux_avg: None,
            ha_ok: None,
            user_pct,
            expected: cur,
            override_cap: None,
            fade: None,
            idle_requested: false,
            idle: false,
            last_status: None,
            last_write: Instant::now(),
            last_state: None,
            bl,
        }
    }

    fn on_scan(&mut self, here: bool, label: String, dist: f64) {
        self.nearest = label;
        self.dist = dist;
        if self.conf.location != "auto" {
            return;
        }
        if self.first_scan {
            self.first_scan = false;
            self.in_office = here;
            log(format!("{} (nearest {}, distance {:.1})", if here { "in the office" } else { "not in the office" }, self.nearest, dist));
            return;
        }
        if here != self.in_office {
            self.streak = if self.pending == Some(here) { self.streak + 1 } else { 1 };
            self.pending = Some(here);
            if self.streak >= self.conf.confirm_checks {
                self.in_office = here;
                self.streak = 0;
                log(format!("{} (nearest {}, distance {:.1})", if here { "entered office" } else { "left office" }, self.nearest, dist));
            }
        } else {
            self.streak = 0;
        }
    }

    fn apply_forced_location(&mut self) {
        match self.conf.location.as_str() {
            "office" | "away" => {
                let here = self.conf.location == "office";
                if here != self.in_office {
                    self.in_office = here;
                    log(format!("location forced to {}", self.conf.location));
                }
            }
            _ => {}
        }
    }

    fn lux_wanted_fast(&self) -> bool {
        self.conf.enabled && self.in_office && !self.idle
    }

    /// Keep the lux thread's polling rate in step; wake it as soon as dimming becomes active.
    fn update_lux_activity(&mut self) {
        let fast = self.lux_wanted_fast();
        if self.lux_active.swap(fast, Ordering::Relaxed) != fast && fast {
            if let Some(k) = &self.lux_kick {
                let _ = k.send(());
            }
        }
    }

    fn on_lux(&mut self, result: Result<f64, String>) {
        match result {
            Ok(lux) => {
                let a = (self.conf.poll_seconds / self.conf.lux_smoothing_seconds).min(1.0);
                self.lux_avg = Some(match self.lux_avg {
                    Some(avg) if self.lux_wanted_fast() => avg + a * (lux - avg),
                    _ => lux,
                });
                if self.ha_ok != Some(true) {
                    log(format!("home assistant ok, lux {lux:.1}"));
                }
                self.ha_ok = Some(true);
                self.lux = Some(lux);
            }
            Err(e) => {
                if self.ha_ok != Some(false) {
                    log(format!("home assistant unavailable: {e}"));
                }
                self.ha_ok = Some(false);
                self.lux = None;
            }
        }
    }

    /// (curve ceiling, applied ceiling) in percent, when lux dimming is active
    fn ceiling(&self) -> Option<(f64, f64)> {
        let c = &self.conf;
        if !(c.enabled && self.in_office && self.ha_ok == Some(true)) {
            return None;
        }
        let base = base_ceiling(self.lux_avg?, &c.curve);
        Some((base, apply_strength(base, c.strength, c.min_brightness)))
    }

    fn target_pct(&self) -> f64 {
        match (self.ceiling(), self.override_cap) {
            (Some((_, cap)), None) => self.user_pct.min(cap),
            _ => self.user_pct,
        }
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

    fn tick(&mut self) {
        let m = conf_mtime();
        if m != self.mtime {
            self.mtime = m;
            self.conf = load_conf();
            log(format!(
                "config: enabled {} strength {} fade {}s location {}",
                self.conf.enabled, self.conf.strength, self.conf.fade_seconds, self.conf.location
            ));
        }
        self.apply_forced_location();
        self.update_lux_activity();
        let tol = (self.bl.max / 100).max(2);
        let cur = self.bl.get();

        // Idle transitions requested by hypridle
        let want_idle = self.idle_requested && !stay_awake_path().exists();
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
        if self.idle {
            self.step_fade();
            return;
        }

        // Someone else moved the backlight (brightness keys, the OSD): that's the user's level
        if (cur - self.expected).abs() > tol {
            self.fade = None;
            self.user_pct = self.bl.pct(cur);
            self.expected = cur;
            self.override_cap = self.ceiling().map(|(_, cap)| cap).filter(|cap| self.user_pct > cap + 1.0);
            log(format!(
                "manual change to {:.0}%{}",
                self.user_pct,
                if self.override_cap.is_some() { " (above the ceiling: leaving it)" } else { "" }
            ));
            return;
        }

        let cap = self.ceiling().map(|(_, c)| c);
        if let Some(oc) = self.override_cap {
            if cap.is_none_or(|c| (c - oc).abs() >= 10.0) {
                self.override_cap = None;
            }
        }
        let goal = self.bl.raw(self.target_pct());
        let min_step = self.bl.raw(self.conf.min_step_percent);
        if let Some(f) = &self.fade {
            if (goal - f.to).abs() > min_step {
                self.start_fade(goal, self.conf.fade_seconds);
            }
            self.step_fade();
        } else if (goal - cur).abs() > tol {
            let back_to_user = (goal - self.bl.raw(self.user_pct)).abs() <= tol;
            if back_to_user || (goal - cur).abs() >= min_step {
                self.start_fade(goal, self.conf.fade_seconds);
            }
        }
    }

    fn write_status(&mut self) {
        let ceil = self.ceiling();
        let target = self.target_pct();
        let round1 = |v: Option<f64>| v.map(|x| (x * 10.0).round() / 10.0);
        let s = json!({
            "enabled": self.conf.enabled,
            "location": self.conf.location,
            "strength": self.conf.strength,
            "fade_seconds": self.conf.fade_seconds,
            "in_office": self.in_office,
            "nearest": self.nearest,
            "distance": (self.dist * 10.0).round() / 10.0,
            "learned": prints_path().exists(),
            "ha_ok": self.ha_ok,
            "lux": round1(self.lux),
            "lux_avg": round1(self.lux_avg),
            "curve_ceiling": ceil.map(|(b, _)| b.round()),
            "ceiling": ceil.map(|(_, c)| c.round()),
            "your_level": self.user_pct.round(),
            "target": target.round(),
            "brightness": self.bl.pct(self.bl.get()).round(),
            "dimming": (self.user_pct - target).max(0.0).round(),
            "override": self.override_cap.is_some(),
            "idle": self.idle,
            "fading": self.fade.is_some(),
        });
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

    fn save_state(&mut self) {
        if self.fade.is_some() {
            return;
        }
        let st = ((self.user_pct * 100.0).round() as i64, self.expected);
        if self.last_state != Some(st) {
            let text = json!({"user_pct": self.user_pct, "expected": self.expected}).to_string();
            let _ = write_atomic(&state_path(), &text);
            self.last_state = Some(st);
        }
    }

    fn run(mut self) {
        let _ = fs::write(pid_path(), std::process::id().to_string());
        if self.conf.lux_entity.is_empty() {
            log("starting; no lux sensor set yet (roomlux set lux_entity sensor.xxx)");
        } else {
            log(format!("starting; lux from {}", self.conf.lux_entity));
        }
        let (tx, rx) = mpsc::channel::<Event>();
        spawn_signal_thread(tx.clone());
        spawn_wifi_thread(tx.clone());
        let (kick_tx, kick_rx) = mpsc::channel::<()>();
        self.lux_kick = Some(kick_tx);
        self.update_lux_activity();
        spawn_lux_thread(tx, self.lux_active.clone(), kick_rx);
        loop {
            self.tick();
            self.write_status();
            self.save_state();
            let wait = if self.fade.is_some() { Duration::from_millis(33) } else { Duration::from_secs(1) };
            let mut ev = match rx.recv_timeout(wait) {
                Ok(e) => Some(e),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(Event::Quit),
            };
            while let Some(e) = ev.take() {
                match e {
                    Event::Idle(b) => self.idle_requested = b,
                    Event::Reload => {} // tick() notices the new config mtime
                    Event::Scan(here, label, d) => self.on_scan(here, label, d),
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
        let user = self.bl.raw(self.user_pct);
        if (self.bl.get() - user).abs() > 2 {
            self.bl.set(user as f64); // leave the screen at the user's level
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

/// nmcli can take a moment; scanning in its own thread keeps fades smooth.
fn spawn_wifi_thread(tx: Sender<Event>) {
    thread::spawn(move || loop {
        let conf = load_conf();
        let result = match wifi_scan("auto") {
            Ok(scan) => classify(&scan, &conf, &load_prints()),
            Err(e) => {
                log(format!("wifi check failed: {e}"));
                (false, "error".into(), 999.0)
            }
        };
        if tx.send(Event::Scan(result.0, result.1, result.2)).is_err() {
            break;
        }
        thread::sleep(Duration::from_secs_f64(conf.wifi_check_seconds.max(10.0)));
    });
}

/// Home Assistant requests run here so a slow or unreachable server never stalls
/// fades or setting changes. Polls every `poll_seconds` while dimming is active,
/// every `idle_poll_seconds` otherwise, and right away when the main loop kicks it.
fn spawn_lux_thread(tx: Sender<Event>, fast: Arc<AtomicBool>, kick: Receiver<()>) {
    thread::spawn(move || {
        let dns = DnsCache::default();
        let resolver = dns.clone();
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(8))
            .resolver(move |netloc: &str| resolver.resolve(netloc))
            .build();
        loop {
            let conf = load_conf();
            let token = fs::read_to_string(token_path()).unwrap_or_default().trim().to_string();
            let result = read_lux(&agent, &conf, &token);
            if result.is_err() {
                dns.expire();
            }
            if tx.send(Event::Lux(result)).is_err() {
                break;
            }
            let every = if fast.load(Ordering::Relaxed) { conf.poll_seconds } else { conf.idle_poll_seconds };
            if let Err(RecvTimeoutError::Disconnected) = kick.recv_timeout(Duration::from_secs_f64(every.max(1.0))) {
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
        if stay_awake_path().exists() || mark.exists() {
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

fn set_cmd(key: &str, value: &str) -> Result<(), String> {
    let v: Value = match key {
        "enabled" => match value.to_lowercase().as_str() {
            "true" | "on" | "1" => json!(true),
            "false" | "off" | "0" => json!(false),
            _ => return Err("use true or false".into()),
        },
        "location" => match value {
            "auto" | "office" | "away" => json!(value),
            _ => return Err("use auto, office, or away".into()),
        },
        "lux_entity" => {
            let ok = value.split_once('.').is_some_and(|(domain, name)| {
                let id = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
                id(domain) && id(name)
            });
            if !ok {
                return Err("use a Home Assistant entity id, like sensor.office_illuminance".into());
            }
            json!(value)
        }
        "ha_url" => {
            if value.starts_with("https://") {
                return Err("https isn't supported; use Home Assistant's local http address".into());
            }
            if !value.starts_with("http://") || value.contains(char::is_whitespace) {
                return Err("use a URL like http://homeassistant.local:8123".into());
            }
            json!(value.trim_end_matches('/'))
        }
        _ => {
            let (lo, hi, int) = match key {
                "strength" => (0.0, 2.0, false),
                "fade_seconds" => (0.0, 30.0, false),
                "idle_level" => (1.0, 100.0, true),
                "idle_fade_seconds" => (0.0, 10.0, false),
                "wake_fade_seconds" => (0.0, 5.0, false),
                "min_brightness" => (1.0, 100.0, true),
                "lux_smoothing_seconds" => (5.0, 600.0, false),
                _ => {
                    return Err(format!(
                        "can't set {key}. Settable: enabled, location, lux_entity, ha_url, strength, fade_seconds, \
                         idle_level, idle_fade_seconds, wake_fade_seconds, min_brightness, lux_smoothing_seconds"
                    ))
                }
            };
            let n: f64 = value.parse().map_err(|_| format!("{value} is not a number"))?;
            let n = n.clamp(lo, hi);
            if int {
                json!(n.round() as i64)
            } else {
                json!((n * 100.0).round() / 100.0)
            }
        }
    };
    let mut obj: Map<String, Value> = fs::read_to_string(conf_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    obj.insert(key.into(), v.clone());
    fs::create_dir_all(conf_dir()).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(&Value::Object(obj)).unwrap() + "\n";
    write_atomic(&conf_path(), &text).map_err(|e| e.to_string())?;
    if let Some(pid) = service_pid() {
        unsafe { libc_kill(pid, signal_hook::consts::SIGHUP) };
    }
    println!("{key} = {v}");
    Ok(())
}

fn learn(label: &str, n: usize) -> Result<(), String> {
    let mut prints = load_prints();
    println!("Recording {n} Wi-Fi samples for '{label}'. Keep the laptop where it is.");
    let mut samples = Vec::new();
    for i in 0..n {
        let s = wifi_scan("yes").map_err(|e| e.to_string())?;
        let mut top: Vec<(&String, &i64)> = s.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1));
        let top: Vec<String> = top.iter().take(3).map(|(b, v)| format!("{b} {v}")).collect();
        println!("  sample {}/{n}: {} access points, strongest {}", i + 1, s.len(), top.join(", "));
        samples.push(s);
        if i + 1 < n {
            thread::sleep(Duration::from_secs(10));
        }
    }
    let total = {
        let entry = prints.entry(label.to_string()).or_default();
        entry.extend(samples);
        entry.len()
    };
    fs::create_dir_all(conf_dir()).map_err(|e| e.to_string())?;
    write_atomic(&prints_path(), &serde_json::to_string(&prints).unwrap()).map_err(|e| e.to_string())?;
    println!("Saved. '{label}' now has {total} samples.");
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
        ["learn", label @ ("office" | "away"), rest @ ..] => {
            let n = match rest {
                ["--samples", n] => n.parse().unwrap_or(6),
                _ => 6,
            };
            learn(label, n)
        }
        ["where"] => {
            let prints = load_prints();
            if prints.is_empty() {
                Err("nothing learned yet. Run: roomlux learn office".into())
            } else {
                match wifi_scan("yes") {
                    Ok(scan) => {
                        let (here, label, d) = classify(&scan, &load_conf(), &prints);
                        println!("{} (nearest: {label}, distance {d:.1})", if here { "In the office" } else { "Not in the office" });
                        Ok(())
                    }
                    Err(e) => Err(e.to_string()),
                }
            }
        }
        ["status"] => {
            match fs::read_to_string(status_path()) {
                Ok(t) => print!("{t}"),
                Err(_) => println!("Service not running."),
            }
            Ok(())
        }
        ["forget", rest @ ..] => {
            let mut prints = load_prints();
            match rest {
                [label] => {
                    prints.remove(*label);
                }
                _ => prints.clear(),
            }
            write_atomic(&prints_path(), &serde_json::to_string(&prints).unwrap()).map_err(|e| e.to_string())?;
            println!("Forgotten.");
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
    fn curve_interpolates_on_log_scale() {
        let c = Config::default().curve;
        assert_eq!(base_ceiling(0.0, &c), 10.0);
        assert_eq!(base_ceiling(5000.0, &c), 100.0);
        assert!((base_ceiling(150.0, &c) - 50.0).abs() < 0.01);
        let mid = base_ceiling(262.0, &c);
        assert!(mid > 60.0 && mid < 64.0, "{mid}");
    }

    #[test]
    fn strength_scales_the_dimming() {
        assert_eq!(apply_strength(62.0, 0.0, 5.0), 100.0);
        assert_eq!(apply_strength(62.0, 1.0, 5.0), 62.0);
        assert_eq!(apply_strength(62.0, 0.5, 5.0), 81.0);
        assert_eq!(apply_strength(62.0, 2.0, 5.0), 24.0);
        assert_eq!(apply_strength(10.0, 2.0, 5.0), 5.0); // floor
    }

    #[test]
    fn parses_nmcli_escaped_bssids() {
        let s = parse_nmcli("02\\:00\\:5E\\:10\\:20\\:30:85\n02\\:00\\:5E\\:10\\:20\\:30:90\nbad line\n");
        assert_eq!(s.len(), 1);
        assert_eq!(s["02:00:5E:10:20:30"], 90);
    }

    #[test]
    fn classifies_with_and_without_away_samples() {
        let conf = Config::default();
        let office: Scan = [("A".to_string(), 100), ("B".to_string(), 60)].into();
        let lounge: Scan = [("A".to_string(), 50), ("B".to_string(), 90)].into();
        let mut prints: Prints = [("office".to_string(), vec![office.clone()])].into();
        assert!(classify(&office, &conf, &prints).0);
        assert!(!classify(&lounge, &conf, &prints).0); // distance 40 > threshold 15
        prints.insert("away".into(), vec![lounge.clone()]);
        let near_office: Scan = [("A".to_string(), 80), ("B".to_string(), 70)].into();
        assert!(classify(&near_office, &conf, &prints).0); // nearer office than lounge
        assert_eq!(distance(&office, &office, 35), 0.0);
    }
}
