//! Talking to the WireView Pro II over its USB serial port.

pub mod serial;

use std::time::Duration;

/// One reading: the 100-byte sensor block the device returns for command 0x04.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub current_a: [f64; 6],
    pub voltage_v: [f64; 6],
    pub total_w: f64,
    pub temps_c: [f64; 4],
    pub fault: u16,
}

pub const FRAME_SIZE: usize = 100;
/// Fault status bit 5: the device's current-imbalance alarm.
pub const IMBALANCE_BIT: u16 = 0x0020;

impl Frame {
    /// None if the length is wrong or the values can't be real. The link has no checksum, so a read that
    /// slipped out of step gives garbage that has to be caught here.
    pub fn parse(data: &[u8]) -> Option<Frame> {
        if data.len() != FRAME_SIZE {
            return None;
        }
        let u16_at = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]);
        let i16_at = |i: usize| i16::from_le_bytes([data[i], data[i + 1]]);
        let u32_at = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);

        if data[10] > 100 || data[11] != 0 || data[95] != 0 || u16_at(8) > 6000 {
            return None;
        }
        let mut frame = Frame {
            current_a: [0.0; 6],
            voltage_v: [0.0; 6],
            total_w: u32_at(84) as f64 / 1000.0,
            temps_c: [0.0; 4],
            fault: u16_at(96),
        };
        for (i, t) in frame.temps_c.iter_mut().enumerate() {
            *t = i16_at(i * 2) as f64 / 10.0;
        }
        for i in 0..6 {
            let pin = 12 + 12 * i;
            let mv = i16_at(pin);
            let ma = u32_at(pin + 4);
            if !(-1000..=20000).contains(&mv) || ma > 60000 {
                return None;
            }
            frame.voltage_v[i] = mv as f64 / 1000.0;
            frame.current_a[i] = ma as f64 / 1000.0;
        }
        Some(frame)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ReadResult {
    Ok(Frame),
    /// The device answered with something that isn't a valid frame.
    Corrupt,
    /// Not found, unplugged, or another program has the port.
    Unavailable,
}

/// What the widget shows, built from successive reads. The alarm counts only when two frames in a row
/// have it, so one bad frame can never turn the widget red. One or two failed reads (missed or damaged)
/// keep the last reading; three in a row mean "no reading", so old values never pass for live ones.
#[derive(Default, Clone)]
pub struct ReadingState {
    pub frame: Option<Frame>,
    pub imbalance: bool,
    previous_alarm: bool,
    failed: u32,
}

pub const FAILED_LIMIT: u32 = 3;

impl ReadingState {
    pub fn apply(&mut self, result: ReadResult) {
        match result {
            ReadResult::Ok(frame) => {
                self.failed = 0;
                let alarm = frame.fault & IMBALANCE_BIT != 0;
                self.imbalance = alarm && self.previous_alarm;
                self.previous_alarm = alarm;
                self.frame = Some(frame);
            }
            ReadResult::Corrupt | ReadResult::Unavailable => {
                self.failed += 1;
                if self.failed >= FAILED_LIMIT {
                    self.frame = None;
                    self.imbalance = false;
                    self.previous_alarm = false;
                }
            }
        }
    }
}

/// Why opening or using a port failed.
#[derive(Debug, PartialEq)]
pub enum PortError {
    /// Another program has the port open right now.
    Busy,
    /// The port is gone (unplugged) or broken.
    Gone,
    /// No answer in time.
    Timeout,
}

/// A serial port connection.
pub trait Port {
    fn discard_input(&mut self);
    fn write(&mut self, byte: u8) -> Result<(), PortError>;
    fn read_exact(&mut self, count: usize, timeout: Duration) -> Result<Vec<u8>, PortError>;
}

/// Opens ports by name ("COM6").
pub trait Opener {
    fn open(&mut self, name: &str) -> Result<Box<dyn Port>, PortError>;
    fn candidates(&mut self) -> Vec<String>;
}

/// Reads one frame per call. The port is opened and closed every time so the official WireView app can
/// still connect in between. Only ever sends 0x01 (who are you) and 0x04 (sensor values).
pub struct Reader<O: Opener> {
    opener: O,
    known_port: Option<String>,
    /// Ports that answered as something else (or not at all), and when.
    not_wireview: Vec<(String, std::time::Instant)>,
    settle: Duration,
    busy_retry: Duration,
    /// How long a port that isn't a WireView is left alone before it's asked again.
    pub recheck: Duration,
}

/// Tries per read when another program (the official app, FanControl) holds the port for a moment.
pub const BUSY_ATTEMPTS: u32 = 4;
const READ_TIMEOUT: Duration = Duration::from_secs(1);

impl<O: Opener> Reader<O> {
    pub fn new(opener: O) -> Self {
        Self::with_delays(opener, Duration::from_millis(50), Duration::from_millis(150))
    }

    pub fn with_delays(opener: O, settle: Duration, busy_retry: Duration) -> Self {
        Reader { opener, known_port: None, not_wireview: Vec::new(), settle, busy_retry, recheck: Duration::from_secs(60) }
    }

    pub fn read_once(&mut self) -> ReadResult {
        if let Some(port) = self.known_port.clone() {
            return self.read_while_busy(&port, false);
        }
        let recheck = self.recheck;
        self.not_wireview.retain(|(_, when)| when.elapsed() < recheck);
        for port in self.opener.candidates() {
            if self.not_wireview.iter().any(|(p, _)| *p == port) {
                continue;
            }
            let result = self.read_while_busy(&port, true);
            if self.known_port.is_some() {
                return result;
            }
        }
        ReadResult::Unavailable
    }

    fn read_while_busy(&mut self, port: &str, verify: bool) -> ReadResult {
        let mut attempt = 1;
        loop {
            match self.read(port, verify) {
                Err(PortError::Busy) if attempt < BUSY_ATTEMPTS => {
                    attempt += 1;
                    std::thread::sleep(self.busy_retry);
                }
                Ok(result) => return result,
                Err(PortError::Gone) => {
                    self.known_port = None;
                    return ReadResult::Unavailable;
                }
                Err(_) => return ReadResult::Unavailable,
            }
        }
    }

    fn read(&mut self, port_name: &str, verify: bool) -> Result<ReadResult, PortError> {
        let mut port = self.opener.open(port_name)?;
        // Opening makes the device send a welcome text; let it arrive, then drop it.
        std::thread::sleep(self.settle);
        port.discard_input();
        if verify {
            port.write(0x01)?;
            let is_wireview = match port.read_exact(3, READ_TIMEOUT) {
                Ok(v) => v[0] == 0xEF && (v[1] == 5 || v[1] == 6),
                Err(PortError::Timeout) => false,
                Err(e) => return Err(e),
            };
            if !is_wireview {
                self.not_wireview.push((port_name.to_string(), std::time::Instant::now()));
                return Ok(ReadResult::Unavailable);
            }
            self.known_port = Some(port_name.to_string());
            port.discard_input();
        }
        port.write(0x04)?;
        let data = port.read_exact(FRAME_SIZE, READ_TIMEOUT)?;
        Ok(match Frame::parse(&data) {
            Some(frame) => ReadResult::Ok(frame),
            None => ReadResult::Corrupt,
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    /// A valid frame: wire i carries `amps[i]`, 12 V everywhere, given fault bits.
    pub fn frame_bytes(amps: [f64; 6], fault: u16) -> Vec<u8> {
        let mut d = vec![0u8; FRAME_SIZE];
        d[0..2].copy_from_slice(&253i16.to_le_bytes()); // 25.3 °C in
        d[2..4].copy_from_slice(&301i16.to_le_bytes()); // 30.1 °C out
        d[4..6].copy_from_slice(&(-1000i16).to_le_bytes()); // unplugged probe
        d[6..8].copy_from_slice(&(-1000i16).to_le_bytes());
        d[8..10].copy_from_slice(&3300u16.to_le_bytes());
        d[10] = 40;
        let mut total = 0u32;
        for (i, a) in amps.iter().enumerate() {
            let pin = 12 + 12 * i;
            let ma = (a * 1000.0).round() as u32;
            d[pin..pin + 2].copy_from_slice(&12000i16.to_le_bytes());
            d[pin + 4..pin + 8].copy_from_slice(&ma.to_le_bytes());
            total += ma * 12;
        }
        d[84..88].copy_from_slice(&total.to_le_bytes());
        d[96..98].copy_from_slice(&fault.to_le_bytes());
        d
    }

    const AMPS: [f64; 6] = [0.6, 0.9, 1.2, 0.8, 1.0, 0.7];

    #[test]
    fn parses_currents_voltages_power_temps_fault() {
        let f = Frame::parse(&frame_bytes(AMPS, 0x0021)).unwrap();
        assert_eq!(f.current_a, AMPS);
        assert_eq!(f.voltage_v, [12.0; 6]);
        assert!((f.total_w - 62.4).abs() < 1e-9);
        assert_eq!(f.temps_c, [25.3, 30.1, -100.0, -100.0]);
        assert_eq!(f.fault, 0x0021);
    }

    #[test]
    fn rejects_wrong_length() {
        assert!(Frame::parse(&[0u8; 99]).is_none());
        assert!(Frame::parse(&[0u8; 101]).is_none());
    }

    #[test]
    fn rejects_impossible_values() {
        let cases: [(usize, u8); 3] = [(10, 101), (11, 1), (95, 1)];
        for (index, value) in cases {
            let mut d = frame_bytes(AMPS, 0);
            d[index] = value;
            assert!(Frame::parse(&d).is_none(), "byte {index} = {value}");
        }
        let mut d = frame_bytes(AMPS, 0);
        d[16..20].copy_from_slice(&60001u32.to_le_bytes()); // wire 1 over 60 A
        assert!(Frame::parse(&d).is_none());
        let mut d = frame_bytes(AMPS, 0);
        d[12..14].copy_from_slice(&20001i16.to_le_bytes()); // over 20 V
        assert!(Frame::parse(&d).is_none());
        let mut d = frame_bytes(AMPS, 0);
        d[8..10].copy_from_slice(&6001u16.to_le_bytes());
        assert!(Frame::parse(&d).is_none());
    }

    fn ok(fault: u16) -> ReadResult {
        ReadResult::Ok(Frame::parse(&frame_bytes(AMPS, fault)).unwrap())
    }

    #[test]
    fn alarm_needs_two_frames_in_a_row() {
        let mut s = ReadingState::default();
        s.apply(ok(IMBALANCE_BIT));
        assert!(!s.imbalance);
        s.apply(ok(IMBALANCE_BIT));
        assert!(s.imbalance);
        s.apply(ok(0));
        assert!(!s.imbalance);
    }

    #[test]
    fn corrupt_frame_changes_nothing() {
        let mut s = ReadingState::default();
        s.apply(ok(IMBALANCE_BIT));
        s.apply(ok(IMBALANCE_BIT));
        s.apply(ReadResult::Corrupt);
        assert!(s.imbalance);
        assert!(s.frame.is_some());
    }

    #[test]
    fn three_missed_reads_clear_the_reading() {
        let mut s = ReadingState::default();
        s.apply(ok(IMBALANCE_BIT));
        s.apply(ok(IMBALANCE_BIT));
        s.apply(ReadResult::Unavailable);
        s.apply(ReadResult::Unavailable);
        assert!(s.frame.is_some() && s.imbalance);
        s.apply(ReadResult::Unavailable);
        assert!(s.frame.is_none() && !s.imbalance);
        s.apply(ok(IMBALANCE_BIT)); // the alarm has to be seen twice again
        assert!(!s.imbalance);
    }

    #[test]
    fn damaged_readings_in_a_row_clear_the_reading() {
        // Old values must never stay on screen as if they were live.
        let mut s = ReadingState::default();
        s.apply(ok(0));
        s.apply(ReadResult::Corrupt);
        s.apply(ReadResult::Unavailable);
        assert!(s.frame.is_some());
        s.apply(ReadResult::Corrupt);
        assert!(s.frame.is_none());
    }

    // ---- reader with a fake port ----

    #[derive(Default)]
    struct Log {
        opened: Vec<String>,
        written: Vec<u8>,
    }

    struct FakePort {
        replies: VecDeque<Result<Vec<u8>, PortError>>,
        log: Rc<RefCell<Log>>,
    }

    impl Port for FakePort {
        fn discard_input(&mut self) {}
        fn write(&mut self, byte: u8) -> Result<(), PortError> {
            self.log.borrow_mut().written.push(byte);
            Ok(())
        }
        fn read_exact(&mut self, _: usize, _: Duration) -> Result<Vec<u8>, PortError> {
            self.replies.pop_front().unwrap_or(Err(PortError::Timeout))
        }
    }

    /// What one open() does: fail, or open a port that gives these replies.
    type Open = Result<Vec<Result<Vec<u8>, PortError>>, PortError>;

    /// Each open() takes the next scripted outcome: an error, or the replies the port will give.
    struct FakeOpener {
        ports: Vec<String>,
        opens: VecDeque<Open>,
        log: Rc<RefCell<Log>>,
    }

    impl Opener for FakeOpener {
        fn open(&mut self, name: &str) -> Result<Box<dyn Port>, PortError> {
            self.log.borrow_mut().opened.push(name.to_string());
            let replies = self.opens.pop_front().unwrap_or(Err(PortError::Gone))?;
            Ok(Box::new(FakePort { replies: replies.into(), log: self.log.clone() }))
        }
        fn candidates(&mut self) -> Vec<String> {
            self.ports.clone()
        }
    }

    fn reader(
        ports: &[&str],
        opens: Vec<Open>,
    ) -> (Reader<FakeOpener>, Rc<RefCell<Log>>) {
        let log = Rc::new(RefCell::new(Log::default()));
        let opener = FakeOpener {
            ports: ports.iter().map(|p| p.to_string()).collect(),
            opens: opens.into(),
            log: log.clone(),
        };
        (Reader::with_delays(opener, Duration::ZERO, Duration::ZERO), log)
    }

    const WIREVIEW: [u8; 3] = [0xEF, 6, 1];

    #[test]
    fn first_read_identifies_the_device_then_reads_values() {
        let (mut r, log) = reader(&["COM6"], vec![Ok(vec![Ok(WIREVIEW.to_vec()), Ok(frame_bytes(AMPS, 0))])]);
        assert!(matches!(r.read_once(), ReadResult::Ok(_)));
        assert_eq!(log.borrow().written, vec![0x01, 0x04]);
    }

    #[test]
    fn later_reads_skip_identification() {
        let (mut r, log) = reader(
            &["COM6"],
            vec![
                Ok(vec![Ok(WIREVIEW.to_vec()), Ok(frame_bytes(AMPS, 0))]),
                Ok(vec![Ok(frame_bytes(AMPS, 0))]),
            ],
        );
        r.read_once();
        assert!(matches!(r.read_once(), ReadResult::Ok(_)));
        assert_eq!(log.borrow().written, vec![0x01, 0x04, 0x04]);
    }

    #[test]
    fn other_device_is_skipped_and_never_sent_the_read_command() {
        let (mut r, log) = reader(
            &["COM3", "COM6"],
            vec![
                Ok(vec![Ok(vec![0x12, 0x34, 0x56])]),
                Ok(vec![Ok(WIREVIEW.to_vec()), Ok(frame_bytes(AMPS, 0))]),
            ],
        );
        assert!(matches!(r.read_once(), ReadResult::Ok(_)));
        assert_eq!(log.borrow().opened, vec!["COM3", "COM6"]);
        assert_eq!(log.borrow().written, vec![0x01, 0x01, 0x04]);
    }

    #[test]
    fn other_device_is_asked_only_once() {
        // Printers and flight controllers share the WireView's USB chip; don't open their port every second.
        let (mut r, log) = reader(&["COM3"], vec![Ok(vec![Ok(vec![0x12, 0x34, 0x56])]), Ok(vec![Ok(vec![0x12, 0x34, 0x56])])]);
        assert_eq!(r.read_once(), ReadResult::Unavailable);
        assert_eq!(r.read_once(), ReadResult::Unavailable);
        assert_eq!(log.borrow().opened, vec!["COM3"]);
    }

    #[test]
    fn silent_device_is_asked_only_once() {
        let (mut r, log) = reader(&["COM3"], vec![Ok(vec![Err(PortError::Timeout)]), Ok(vec![Err(PortError::Timeout)])]);
        r.read_once();
        r.read_once();
        assert_eq!(log.borrow().opened, vec!["COM3"]);
    }

    #[test]
    fn other_device_is_asked_again_after_a_while() {
        let (mut r, log) = reader(&["COM3"], vec![Ok(vec![Ok(vec![0x12, 0x34, 0x56])]), Ok(vec![Ok(vec![0x12, 0x34, 0x56])])]);
        r.recheck = Duration::ZERO;
        r.read_once();
        r.read_once();
        assert_eq!(log.borrow().opened, vec!["COM3", "COM3"]);
    }

    #[test]
    fn only_ever_sends_01_and_04() {
        let (mut r, log) = reader(&["COM6"], vec![Ok(vec![Ok(WIREVIEW.to_vec()), Ok(vec![0; 100])])]);
        r.read_once();
        assert!(log.borrow().written.iter().all(|b| *b == 0x01 || *b == 0x04));
    }

    #[test]
    fn garbage_frame_is_corrupt() {
        let mut bad = frame_bytes(AMPS, 0);
        bad[11] = 7;
        let (mut r, _) = reader(&["COM6"], vec![Ok(vec![Ok(WIREVIEW.to_vec()), Ok(bad)])]);
        assert_eq!(r.read_once(), ReadResult::Corrupt);
    }

    #[test]
    fn busy_port_is_retried() {
        let (mut r, log) = reader(
            &["COM6"],
            vec![Err(PortError::Busy), Err(PortError::Busy), Ok(vec![Ok(WIREVIEW.to_vec()), Ok(frame_bytes(AMPS, 0))])],
        );
        assert!(matches!(r.read_once(), ReadResult::Ok(_)));
        assert_eq!(log.borrow().opened.len(), 3);
    }

    #[test]
    fn busy_port_gives_up_after_the_attempt_limit() {
        let (mut r, log) = reader(&["COM6"], (0..10).map(|_| Err(PortError::Busy)).collect());
        assert_eq!(r.read_once(), ReadResult::Unavailable);
        assert_eq!(log.borrow().opened.len(), BUSY_ATTEMPTS as usize);
    }

    #[test]
    fn unplugged_port_is_forgotten_and_searched_again() {
        let (mut r, log) = reader(
            &["COM6"],
            vec![
                Ok(vec![Ok(WIREVIEW.to_vec()), Ok(frame_bytes(AMPS, 0))]),
                Err(PortError::Gone),
                Ok(vec![Ok(WIREVIEW.to_vec()), Ok(frame_bytes(AMPS, 0))]),
            ],
        );
        r.read_once();
        assert_eq!(r.read_once(), ReadResult::Unavailable);
        assert!(matches!(r.read_once(), ReadResult::Ok(_)));
        assert_eq!(log.borrow().written, vec![0x01, 0x04, 0x01, 0x04]);
    }

    #[test]
    fn no_ports_means_unavailable() {
        let (mut r, _) = reader(&[], vec![]);
        assert_eq!(r.read_once(), ReadResult::Unavailable);
    }
}
