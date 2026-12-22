//! Worker thread for daemon and hardware requests.
//!
//! IPC and hardware access can block for seconds. The window and the tray send
//! commands to one worker thread and receive events, so they never wait.

use crate::backend::{Backend, Outcome, Status, Target};
use argbfy_core::color::{LuminosityCurve, Rgb};
use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Read the status only.
    Refresh,
    ApplyProfile {
        name: String,
        luminosity: Option<u8>,
        curve: LuminosityCurve,
        target: Target,
    },
    SetColor {
        color: Rgb,
        luminosity: u8,
        curve: LuminosityCurve,
        target: Target,
    },
    ApplyGradient {
        palette: Vec<Rgb>,
        cycle_leds: usize,
        animate: bool,
        luminosity: u8,
        curve: LuminosityCurve,
        target: Target,
    },
    SetMode {
        mode: String,
        color: Option<Rgb>,
        luminosity: u8,
        device: Option<usize>,
    },
    SetLuminosity {
        luminosity: u8,
        curve: LuminosityCurve,
        /// The user still drags the slider. A success needs no message.
        live: bool,
    },
    ResizeZone {
        device: usize,
        zone: usize,
        size: usize,
    },
    /// The window changed a saved profile.
    ProfileChanged {
        name: String,
    },
    Reload,
}

/// Each command has a sequence number. An event gives the number of the newest
/// command that is complete.
#[derive(Debug, Clone)]
pub enum Event {
    Done {
        seq: u64,
        live: bool,
        result: Result<Outcome, String>,
    },
    Status {
        seq: u64,
        status: Status,
    },
}

type Queued = (u64, Command);

pub struct Worker {
    tx: Sender<Queued>,
    seq: u64,
}

impl Worker {
    /// Start the thread. `on_event` runs on the worker thread.
    pub fn spawn(
        make_backend: impl FnOnce() -> Backend + Send + 'static,
        on_event: impl Fn(Event) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("argbfy-backend".into())
            .spawn(move || run(&rx, make_backend(), on_event))?;
        Ok(Self { tx, seq: 0 })
    }

    /// Worker without a thread. The test reads the commands.
    #[cfg(test)]
    pub fn detached() -> (Self, Receiver<Queued>) {
        let (tx, rx) = channel();
        (Self { tx, seq: 0 }, rx)
    }

    /// Queue a command and return its sequence number.
    pub fn send(&mut self, command: Command) -> u64 {
        self.seq += 1;
        // The event channel closes when the thread stops. The caller sees that.
        let _ = self.tx.send((self.seq, command));
        self.seq
    }
}

/// Remove each SetLuminosity that a newer SetLuminosity follows. The order of
/// the other commands does not change.
fn coalesce(queue: &mut VecDeque<Queued>) {
    let mut newer_follows = false;
    let mut kept = VecDeque::with_capacity(queue.len());
    while let Some((seq, command)) = queue.pop_back() {
        match command {
            Command::SetLuminosity { .. } if newer_follows => continue,
            Command::SetLuminosity { .. } => newer_follows = true,
            Command::Refresh => {}
            _ => newer_follows = false,
        }
        kept.push_front((seq, command));
    }
    *queue = kept;
}

fn run(rx: &Receiver<Queued>, mut backend: Backend, on_event: impl Fn(Event)) {
    let mut queue: VecDeque<Queued> = VecDeque::new();
    let mut last_seq = 0;
    let mut status_due = false;
    loop {
        if queue.is_empty() && !status_due {
            match rx.recv() {
                Ok(item) => queue.push_back(item),
                Err(_) => return,
            }
        }
        queue.extend(rx.try_iter());
        coalesce(&mut queue);
        let Some((seq, command)) = queue.pop_front() else {
            status_due = false;
            on_event(Event::Status {
                seq: last_seq,
                status: backend.status(),
            });
            continue;
        };
        last_seq = seq;
        let live = matches!(command, Command::SetLuminosity { live: true, .. });
        status_due |= !live;
        if let Some(result) = execute(&mut backend, command) {
            on_event(Event::Done { seq, live, result });
        }
    }
}

fn execute(backend: &mut Backend, command: Command) -> Option<Result<Outcome, String>> {
    Some(match command {
        Command::Refresh => return None,
        Command::ApplyProfile {
            name,
            luminosity,
            curve,
            target,
        } => backend.apply_profile(&name, luminosity, curve, target),
        Command::SetColor {
            color,
            luminosity,
            curve,
            target,
        } => backend.set_color(color, luminosity, curve, target),
        Command::ApplyGradient {
            palette,
            cycle_leds,
            animate,
            luminosity,
            curve,
            target,
        } => backend.apply_gradient(&palette, cycle_leds, animate, luminosity, curve, target),
        Command::SetMode {
            mode,
            color,
            luminosity,
            device,
        } => backend.set_mode(&mode, color, Some(luminosity), device),
        Command::SetLuminosity {
            luminosity, curve, ..
        } => backend.set_luminosity(luminosity, curve),
        Command::ResizeZone { device, zone, size } => backend.resize_zone(device, zone, size),
        Command::ProfileChanged { name } => backend.profile_changed(&name),
        Command::Reload => backend.reload(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(luminosity: u8) -> Command {
        Command::SetLuminosity {
            luminosity,
            curve: LuminosityCurve::Linear,
            live: true,
        }
    }

    #[test]
    fn coalesce_keeps_the_newest_luminosity_and_the_order() {
        let mut q: VecDeque<Queued> = [
            (1, lum(10)),
            (2, Command::Refresh),
            (3, lum(20)),
            (4, Command::Reload),
            (5, lum(30)),
            (6, lum(40)),
        ]
        .into();
        coalesce(&mut q);
        let expected: VecDeque<Queued> = [
            (2, Command::Refresh),
            (3, lum(20)),
            (4, Command::Reload),
            (6, lum(40)),
        ]
        .into();
        assert_eq!(q, expected);
    }

    #[cfg(unix)]
    #[test]
    fn worker_reports_the_result_and_then_the_status() {
        use crate::backend::testing::{backend, temp_dir, Bench};
        use std::time::Duration;
        let dir = temp_dir("worker");
        let bench = Bench::new(&[("A", "/dev/hidraw1")]);
        let (tx, rx) = channel();
        let (d, b) = (dir.clone(), bench.clone());
        let mut w = Worker::spawn(
            move || backend(&d, &b),
            move |e| {
                let _ = tx.send(e);
            },
        )
        .unwrap();
        let sent = w.send(Command::SetColor {
            color: Rgb::WHITE,
            luminosity: 100,
            curve: LuminosityCurve::Linear,
            target: Target::All,
        });
        let next = || rx.recv_timeout(Duration::from_secs(10)).unwrap();
        match next() {
            Event::Done { seq, result, .. } => {
                assert_eq!(seq, sent);
                assert_eq!(result.unwrap().message, "Set color #FFFFFF at 100%");
            }
            other => panic!("unexpected {other:?}"),
        }
        match next() {
            Event::Status { seq, status } => {
                assert_eq!(seq, sent);
                assert_eq!(status.devices.len(), 1);
            }
            other => panic!("unexpected {other:?}"),
        }
        drop(w);
        assert!(rx.recv_timeout(Duration::from_secs(10)).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
