//! Yeelight LAN TCP JSON-RPC driver (port 55443).
//!
//! A light accepts 60 commands per minute on one connection and 144 commands per
//! minute in total. The driver sends one command for each color and waits at least
//! one second between commands. It keeps only the latest color during the wait, and
//! a short thread sends that color when the wait ends.

use crate::color::Rgb;
use crate::config::YeelightEndpoint;
use crate::controller::{
    ControllerError, DeviceInfo, DeviceType, Mode, Result, RgbController, Zone, ZoneType,
};
use crate::drivers::DriverDescriptor;
use crate::transport::{TcpStreamHandle, TcpTransport};
use serde_json::Value;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Shortest time between two commands to one light.
const MIN_INTERVAL: Duration = Duration::from_secs(1);
/// Largest reply that the driver reads while it looks for its result line.
const MAX_REPLY_LEN: usize = 4096;
/// Longest time that the driver waits for the result line.
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

pub struct YeelightDriver;

impl YeelightDriver {
    pub fn descriptor() -> DriverDescriptor {
        DriverDescriptor {
            id: "yeelight",
            vendor: "Yeelight",
            protocol: "Yeelight TCP JSON-RPC (port 55443)",
            devices: Vec::new(),
        }
    }

    pub fn connect(
        ep: &YeelightEndpoint,
        transport: Arc<dyn TcpTransport>,
    ) -> Box<dyn RgbController> {
        Box::new(Self::controller(ep, transport, MIN_INTERVAL))
    }

    fn controller(
        ep: &YeelightEndpoint,
        transport: Arc<dyn TcpTransport>,
        min_interval: Duration,
    ) -> YeelightController {
        let addr = format!("{}:{}", ep.host, ep.port);
        let name = if ep.name.is_empty() {
            format!("Yeelight ({})", ep.host)
        } else {
            ep.name.clone()
        };
        YeelightController {
            link: Arc::new(Mutex::new(Link {
                addr: addr.clone(),
                transport,
                min_interval,
                next_id: 1,
                last_sent: None,
                pending: None,
                flush_scheduled: false,
            })),
            info: DeviceInfo {
                driver: "yeelight".into(),
                firmware: String::new(),
                name,
                vendor: "Yeelight".into(),
                description: format!("Yeelight LAN light at {addr}"),
                serial: format!("yeelight-{addr}"),
                location: format!("tcp://{addr}"),
                vendor_id: 0,
                product_id: 0,
                device_type: DeviceType::Network,
            },
            zones: vec![Zone {
                name: "Light".into(),
                zone_type: ZoneType::Single,
                leds_count: 1,
                leds_min: 1,
                leds_max: 1,
            }],
            modes: vec![Mode::direct(0)],
            active_mode: 0,
            leds: vec![Rgb::BLACK],
        }
    }
}

pub struct YeelightController {
    link: Arc<Mutex<Link>>,
    info: DeviceInfo,
    zones: Vec<Zone>,
    modes: Vec<Mode>,
    active_mode: usize,
    leds: Vec<Rgb>,
}

/// Connection data and rate limit state of one light.
struct Link {
    addr: String,
    transport: Arc<dyn TcpTransport>,
    min_interval: Duration,
    next_id: u32,
    last_sent: Option<Instant>,
    /// Latest color that waits for the rate limit.
    pending: Option<Rgb>,
    flush_scheduled: bool,
}

fn lock_link(link: &Mutex<Link>) -> MutexGuard<'_, Link> {
    match link.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

fn build_command(id: u32, c: Rgb) -> String {
    if c == Rgb::BLACK {
        return format!(
            "{{\"id\":{id},\"method\":\"set_power\",\"params\":[\"off\",\"sudden\",0]}}\r\n"
        );
    }
    let rgb = ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32);
    let bright = ((c.r.max(c.g).max(c.b) as u32 * 100) / 255).clamp(1, 100);
    // set_scene also turns the light on.
    format!("{{\"id\":{id},\"method\":\"set_scene\",\"params\":[\"color\",{rgb},{bright}]}}\r\n")
}

impl Link {
    fn send_now(&mut self, c: Rgb) -> Result<()> {
        self.pending = None;
        self.last_sent = Some(Instant::now());
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let mut stream = self.transport.connect(&self.addr, 1500)?;
        stream.write_all(build_command(id, c).as_bytes())?;
        read_result(stream.as_mut(), id)
    }
}

/// Read lines until the result of command `id` arrives. The light can send
/// property notifications before the result.
fn read_result(stream: &mut dyn TcpStreamHandle, id: u32) -> Result<()> {
    let deadline = Instant::now() + REPLY_TIMEOUT;
    let mut data: Vec<u8> = Vec::new();
    let mut total = 0;
    let mut buf = [0u8; 512];
    while total < MAX_REPLY_LEN && Instant::now() < deadline {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Err(ControllerError::Network(
                "the Yeelight light closed the connection without a reply".into(),
            ));
        }
        total += n;
        data.extend_from_slice(&buf[..n]);
        while let Some(end) = data.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = data.drain(..=end).collect();
            let Ok(reply) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            if reply["id"].as_u64() != Some(u64::from(id)) {
                continue;
            }
            let error = &reply["error"];
            if error.is_null() {
                return Ok(());
            }
            let message: String = error["message"]
                .as_str()
                .unwrap_or("unknown error")
                .chars()
                .filter(|c| !c.is_control())
                .take(120)
                .collect();
            return Err(ControllerError::Protocol(format!(
                "the Yeelight light rejected the command: {message}"
            )));
        }
    }
    Err(ControllerError::Protocol(
        "the Yeelight light did not send a result".into(),
    ))
}

impl YeelightController {
    /// Send the color now, or keep it until the rate limit permits a command.
    fn send_color(&mut self, c: Rgb) -> Result<()> {
        let mut link = lock_link(&self.link);
        let wait = link
            .last_sent
            .map(|t| link.min_interval.saturating_sub(t.elapsed()))
            .unwrap_or_default();
        if wait.is_zero() {
            return link.send_now(c);
        }
        link.pending = Some(c);
        if !link.flush_scheduled {
            link.flush_scheduled = true;
            let weak = Arc::downgrade(&self.link);
            std::thread::spawn(move || {
                std::thread::sleep(wait);
                let Some(link) = weak.upgrade() else {
                    return;
                };
                let mut link = lock_link(&link);
                link.flush_scheduled = false;
                if let Some(c) = link.pending.take() {
                    if let Err(e) = link.send_now(c) {
                        eprintln!("[argbfy] Yeelight {}: {e}", link.addr);
                    }
                }
            });
        }
        Ok(())
    }
}

impl Drop for YeelightController {
    /// Do not lose the last color when the program stops during the wait.
    fn drop(&mut self) {
        let mut link = lock_link(&self.link);
        if let Some(c) = link.pending.take() {
            let _ = link.send_now(c);
        }
    }
}

impl RgbController for YeelightController {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }
    fn zones(&self) -> &[Zone] {
        &self.zones
    }
    fn modes(&self) -> &[Mode] {
        &self.modes
    }
    fn active_mode(&self) -> usize {
        self.active_mode
    }

    fn set_zone_leds(&mut self, zone_idx: usize, colors: &[Rgb]) -> Result<()> {
        if zone_idx != 0 {
            return Err(ControllerError::InvalidZone(zone_idx, 1));
        }
        let c = colors.first().copied().unwrap_or(Rgb::BLACK);
        self.leds[0] = c;
        self.send_color(c)
    }

    fn resize_zone(&mut self, zone_idx: usize, new_size: usize) -> Result<()> {
        Err(ControllerError::InvalidZoneSize {
            zone: self
                .zones
                .get(zone_idx)
                .map(|z| z.name.clone())
                .unwrap_or_default(),
            size: new_size,
            min: 1,
            max: 1,
        })
    }

    fn set_mode(
        &mut self,
        mode_idx: usize,
        color: Option<Rgb>,
        _brightness_pct: Option<u8>,
    ) -> Result<()> {
        if mode_idx >= self.modes.len() {
            return Err(ControllerError::UnsupportedMode(
                mode_idx.to_string(),
                self.info.name.clone(),
            ));
        }
        self.active_mode = mode_idx;
        if let Some(c) = color {
            return self.set_zone_leds(0, &[c]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{MockTcpStream, MockTcpTransport};

    const ADDR: &str = "192.168.1.40:55443";

    fn setup(min_interval: Duration, replies: &[&str]) -> (YeelightController, MockTcpStream) {
        let mock = Arc::new(MockTcpTransport::new());
        let stream = MockTcpStream::new();
        for r in replies {
            stream.push_read_bytes(r.as_bytes().to_vec());
        }
        mock.add_endpoint(ADDR, stream.clone());
        let ep = YeelightEndpoint {
            host: "192.168.1.40".into(),
            port: 55443,
            name: "Ceiling Strip".into(),
        };
        (YeelightDriver::controller(&ep, mock, min_interval), stream)
    }

    fn sent(stream: &MockTcpStream) -> Vec<String> {
        stream
            .written_packets()
            .into_iter()
            .map(|p| String::from_utf8(p).unwrap())
            .collect()
    }

    #[test]
    fn yeelight_sends_one_command_for_each_color() {
        let (mut ctrl, stream) = setup(
            Duration::ZERO,
            &[
                // A notification arrives before the result.
                "{\"method\":\"props\",\"params\":{\"power\":\"on\"}}\r\n{\"id\":1,\"result\":[\"ok\"]}\r\n",
                "{\"id\":2,\"result\":[\"ok\"]}\r\n",
            ],
        );
        ctrl.set_all_leds(&[Rgb::new(0x12, 0x34, 0x56)]).unwrap();
        ctrl.set_all_leds(&[Rgb::BLACK]).unwrap();
        assert_eq!(
            sent(&stream),
            vec![
                "{\"id\":1,\"method\":\"set_scene\",\"params\":[\"color\",1193046,33]}\r\n",
                "{\"id\":2,\"method\":\"set_power\",\"params\":[\"off\",\"sudden\",0]}\r\n",
            ]
        );
    }

    #[test]
    fn yeelight_reports_errors() {
        let (mut ctrl, _) = setup(
            Duration::ZERO,
            &["{\"id\":1,\"error\":{\"code\":-1,\"message\":\"client quota exceeded\"}}\r\n"],
        );
        let red = [Rgb::new(255, 0, 0)];
        let err = ctrl.set_all_leds(&red).unwrap_err().to_string();
        assert!(err.contains("client quota exceeded"), "{err}");
        // No reply is also an error.
        assert!(ctrl.set_all_leds(&red).is_err());
    }

    #[test]
    fn yeelight_limits_the_reply_size() {
        let flood = "x".repeat(MAX_REPLY_LEN * 2);
        let (mut ctrl, _) = setup(Duration::ZERO, &[&flood]);
        let err = ctrl.set_all_leds(&[Rgb::new(255, 0, 0)]).unwrap_err();
        assert!(err.to_string().contains("did not send a result"));
    }

    #[test]
    fn yeelight_sends_only_the_latest_color_after_the_wait() {
        let (mut ctrl, stream) = setup(
            Duration::from_millis(300),
            &[
                "{\"id\":1,\"result\":[\"ok\"]}\r\n",
                "{\"id\":2,\"result\":[\"ok\"]}\r\n",
            ],
        );
        for r in 1..=5 {
            ctrl.set_all_leds(&[Rgb::new(r, 0, 0)]).unwrap();
        }
        assert_eq!(sent(&stream).len(), 1);
        let limit = Instant::now() + Duration::from_secs(5);
        while sent(&stream).len() < 2 && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(10));
        }
        let cmds = sent(&stream);
        assert_eq!(cmds.len(), 2);
        assert!(cmds[1].contains("[\"color\",327680,1]"), "{}", cmds[1]);
    }

    #[test]
    fn yeelight_sends_the_waiting_color_on_drop() {
        let (mut ctrl, stream) = setup(
            Duration::from_secs(60),
            &["{\"id\":1,\"result\":[\"ok\"]}\r\n"],
        );
        ctrl.set_all_leds(&[Rgb::new(255, 0, 0)]).unwrap();
        ctrl.set_all_leds(&[Rgb::BLACK]).unwrap();
        drop(ctrl);
        assert!(sent(&stream)[1].contains("set_power"));
    }
}
