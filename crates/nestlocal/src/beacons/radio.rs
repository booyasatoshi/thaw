//! Passive SDK5 GAPM reception using the unit's unchanged Nest CENTRAL image.
//!
//! sensor::port is the sole scheduler: native physical sensors and Matter
//! commissioning take priority. This worker never reads nlclient's PTY.

use std::sync::atomic::{AtomicBool, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Continuous UART reception cannot survive Linux suspend. The existing
/// nlsleepd sleep client declines sleep only for an actual radio session.
pub fn active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

#[cfg(target_os = "linux")]
mod linux {
    use nestlocal::device::Da14580;
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const CENTRAL: &str = "/usr/share/dialog/data/firmware/nl_ble_app_firmware.bin";
    const CENTRAL_BYTES: u64 = 31520;
    const CENTRAL_SHA256: &str = "e5ab7b80a3c2f7d82016c6212e77134df630f08abfce3106c5503cc56cb263dd";
    const MAX_PAYLOAD: usize = 1024;
    // Captured SDK5 commands, not SDK6's different scan layout/opcode.
    const CONFIGURE: &[u8] = &[
        5, 4, 0x34, 13, 0, 63, 0, 34, 0, 3, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 23, 0, 6, 0,
        24, 0, 0, 0, 100, 0, 0, 0,
    ];
    // Passive, observer mode, all advertisements, no duplicate filtering;
    // interval == window == 160 * 0.625 ms, as in the bounded radio proof.
    const SCAN: &[u8] =
        &[5, 15, 0x34, 13, 0, 63, 0, 20, 0, 0x11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 160, 0, 160, 0, 2, 0, 0, 0];
    const CANCEL: &[u8] = &[5, 3, 0x34, 13, 0, 63, 0, 1, 0, 2];

    struct Active;

    impl Active {
        fn new() -> Self {
            super::ACTIVE.store(true, Ordering::SeqCst);
            Self
        }
    }

    impl Drop for Active {
        fn drop(&mut self) {
            super::ACTIVE.store(false, Ordering::SeqCst);
        }
    }

    pub struct Receiver {
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Receiver {
        pub fn finished(&self) -> bool {
            self.thread.as_ref().is_none_or(std::thread::JoinHandle::is_finished)
        }

        pub fn start(ble: &'static Da14580) -> io::Result<Self> {
            let stop = Arc::new(AtomicBool::new(false));
            let cancelled = stop.clone();
            let thread = std::thread::Builder::new().name("ble-beacons".into()).spawn(move || {
                let wanted = || !cancelled.load(Ordering::SeqCst) && crate::beacons::enabled();
                while wanted() {
                    crate::beacons::radio_state("starting", None);
                    let result = session(ble, &wanted);
                    if !wanted() {
                        break;
                    }
                    let reason = match result {
                        Err(e) if e.kind() == io::ErrorKind::Unsupported => "unsupported_firmware",
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => "ownership_failed",
                        _ => "radio_error",
                    };
                    crate::beacons::radio_state("unavailable", Some(reason));
                    // Bound retries without hiding failures or starving a pending lease.
                    let until = Instant::now() + Duration::from_secs(10);
                    while wanted() && Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            })?;
            Ok(Self { stop, thread: Some(thread) })
        }
    }

    impl Drop for Receiver {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn stock_central() -> io::Result<()> {
        let file = File::open(CENTRAL)?;
        let mut bytes = Vec::new();
        file.take(CENTRAL_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != CENTRAL_BYTES || crate::update::sha256_hex_of(bytes.as_slice())? != CENTRAL_SHA256 {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "unsupported DA14580 CENTRAL firmware"));
        }
        Ok(())
    }

    fn unowned(node: &Path) -> io::Result<()> {
        let device = fs::metadata(node)?;
        if device.mode() & libc::S_IFMT != libc::S_IFCHR {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "BLE UART is not a character device"));
        }
        let mut count = 0;
        for process in fs::read_dir("/proc")? {
            let process = process?;
            if process.file_name().to_str().and_then(|name| name.parse::<u32>().ok()).is_none() {
                continue;
            }
            let fds = match fs::read_dir(process.path().join("fd")) {
                Ok(fds) => fds,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            for fd in fds {
                count += 1;
                if count > 4096 {
                    return Err(io::Error::other("BLE ownership descriptor limit exceeded"));
                }
                let fd = fd?;
                match fs::metadata(fd.path()) {
                    Ok(held) if held.mode() & libc::S_IFMT == libc::S_IFCHR && held.rdev() == device.rdev() => {
                        return Err(io::Error::new(io::ErrorKind::WouldBlock, "BLE UART is in use"));
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }

    struct Radio {
        ble: &'static Da14580,
        _lock: File,
        file: Option<File>,
        saved: Option<libc::termios>,
        input: Vec<u8>,
        configured: bool,
    }

    impl Radio {
        fn open(ble: &'static Da14580, wanted: &impl Fn() -> bool) -> io::Result<Self> {
            if !crate::sensor::port::owns_chip() {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "nestlocal does not hold BLE"));
            }
            stock_central()?;
            let lock = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .mode(0o600)
                .open("/var/run/unfr0zen/ble.lock")?;
            // SAFETY: lock owns the file descriptor for the lifetime of Radio.
            if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                return Err(io::Error::last_os_error());
            }
            unowned(Path::new(ble.node))?;
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
                .open(ble.node)?;
            // Capture the original line before da-loader changes its speed.
            let mut saved = unsafe { std::mem::zeroed() };
            // SAFETY: saved is initialized by tcgetattr for this open UART.
            if unsafe { libc::tcgetattr(file.as_raw_fd(), &mut saved) } != 0 {
                return Err(io::Error::last_os_error());
            }
            drop(file);
            let mut radio =
                Self { ble, _lock: lock, file: None, saved: Some(saved), input: Vec::new(), configured: false };
            crate::sensor::port::load_firmware(ble, CENTRAL, wanted)?;
            unowned(Path::new(ble.node))?;
            radio.file = Some(
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
                    .open(ble.node)?,
            );
            let fd = radio.fd();
            // SAFETY: termios was captured before upload; fd is the reopened UART.
            unsafe {
                let mut options = saved;
                libc::cfmakeraw(&mut options);
                libc::cfsetispeed(&mut options, libc::B115200);
                libc::cfsetospeed(&mut options, libc::B115200);
                options.c_cflag |= libc::CLOCAL | libc::CREAD | libc::CRTSCTS;
                options.c_cc[libc::VMIN] = 1;
                options.c_cc[libc::VTIME] = 0;
                if libc::tcsetattr(fd, libc::TCSANOW, &options) != 0 || libc::ioctl(fd, libc::TIOCEXCL) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(radio)
        }

        fn startup_drain(&self, wanted: &impl Fn() -> bool) -> io::Result<()> {
            let until = Instant::now() + Duration::from_millis(1500);
            let mut buffer = [0; 512];
            while wanted() && Instant::now() < until {
                self.poll(libc::POLLIN)?;
                match self.file.as_ref().unwrap().read(&mut buffer) {
                    Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                    Ok(_) => {}
                    Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                    Err(e) => return Err(e),
                }
            }
            if wanted() {
                Ok(())
            } else {
                Err(io::ErrorKind::Interrupted.into())
            }
        }

        fn fd(&self) -> libc::c_int {
            self.file.as_ref().unwrap().as_raw_fd()
        }

        fn send(&self, mut bytes: &[u8], wanted: &impl Fn() -> bool) -> io::Result<()> {
            let until = Instant::now() + Duration::from_millis(500);
            while !bytes.is_empty() {
                if !wanted() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                if Instant::now() >= until {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                match self.file.as_ref().unwrap().write(bytes) {
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(n) => bytes = &bytes[n..],
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => self.poll(libc::POLLOUT)?,
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        }

        fn poll(&self, events: libc::c_short) -> io::Result<()> {
            let mut poll = libc::pollfd { fd: self.fd(), events, revents: 0 };
            // SAFETY: poll is one initialized descriptor and cannot outlive self.
            if unsafe { libc::poll(&mut poll, 1, 50) } < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
            if poll.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            Ok(())
        }

        fn receive(&mut self, until: Instant, wanted: &impl Fn() -> bool) -> io::Result<Option<Vec<u8>>> {
            while wanted() && Instant::now() < until {
                while self.input.len() >= 9 {
                    if self.input[0] != 5 {
                        self.input.remove(0);
                        continue;
                    }
                    let length = usize::from(u16::from_le_bytes([self.input[7], self.input[8]]));
                    if length > MAX_PAYLOAD {
                        self.input.remove(0);
                        continue;
                    }
                    if self.input.len() < 9 + length {
                        break;
                    }
                    return Ok(Some(self.input.drain(..9 + length).collect()));
                }
                self.poll(libc::POLLIN)?;
                let mut buffer = [0; 512];
                match self.file.as_ref().unwrap().read(&mut buffer) {
                    Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                    Ok(n) => {
                        if self.configured && self.input.is_empty() && buffer[..n].iter().all(|&byte| byte == 2) {
                            return Err(io::Error::other("BLE chip restarted"));
                        }
                        if self.input.len() + n > 4096 {
                            return Err(io::Error::new(io::ErrorKind::InvalidData, "GTL receive buffer overflow"));
                        }
                        self.input.extend_from_slice(&buffer[..n]);
                    }
                    Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(None)
        }
    }

    impl Drop for Radio {
        fn drop(&mut self) {
            // Upload may have failed before reopening. Restore the original line
            // without touching a UART unexpectedly taken by another process.
            if self.file.is_none() {
                if unowned(Path::new(self.ble.node)).is_err() {
                    return;
                }
                self.file = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
                    .open(self.ble.node)
                    .ok();
            }
            if let Some(file) = self.file.take() {
                // Cancellation is best effort; reset below always ends the scan.
                if self.configured {
                    let _ = (&file).write(CANCEL);
                }
                // SAFETY: file still owns the UART and saved came from tcgetattr.
                unsafe {
                    if let Some(saved) = &self.saved {
                        libc::tcsetattr(file.as_raw_fd(), libc::TCSANOW, saved);
                    }
                    libc::ioctl(file.as_raw_fd(), libc::TIOCNXCL);
                }
            }
            let _ = fs::write(Path::new(&crate::sensor::port::reset_dir(self.ble)).join("value"), b"1");
        }
    }

    fn session(ble: &'static Da14580, wanted: &impl Fn() -> bool) -> io::Result<()> {
        let _active = Active::new();
        let mut radio = Radio::open(ble, wanted)?;
        radio.startup_drain(wanted)?;
        radio.send(CONFIGURE, wanted)?;
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let frame = radio.receive(until, wanted)?.ok_or(io::ErrorKind::TimedOut)?;
            if frame.get(1..7) == Some(&[0, 0x34, 63, 0, 13, 0]) && frame.get(9) == Some(&3) {
                if frame.len() != 11 || frame[10] != 0 {
                    return Err(io::Error::other("GAPM configuration rejected"));
                }
                radio.configured = true;
                break;
            }
        }
        radio.send(SCAN, wanted)?;
        crate::beacons::radio_state("scanning", None);
        while wanted() {
            let Some(frame) = radio.receive(Instant::now() + Duration::from_millis(250), wanted)? else { continue };
            if frame.get(1..7) == Some(&[0, 0x34, 63, 0, 13, 0]) && frame.get(9) == Some(&0x11) {
                return Err(io::Error::other("GAPM scan ended"));
            }
            if let Some((address_type, address, data, rssi)) = report(&frame) {
                crate::beacons::observe(address_type, address, data, rssi);
            }
        }
        Ok(())
    }

    fn report(frame: &[u8]) -> Option<(u8, [u8; 6], &[u8], u8)> {
        if frame.get(..9) != Some(&[5, 0x10, 0x34, 63, 0, 13, 0, 41, 0]) || frame.len() != 50 {
            return None;
        }
        let body = &frame[9..];
        let length = usize::from(body[8]);
        if body[0] > 4 || body[1] > 1 || length > 31 {
            return None;
        }
        let mut address: [u8; 6] = body[2..8].try_into().unwrap();
        address.reverse();
        // SDK5's controller RSSI byte is deliberately passed unchanged.
        Some((body[1], address, &body[9..9 + length], body[40]))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn sdk5_report_keeps_canonical_address_advertising_bytes_and_raw_rssi() {
            let mut frame = vec![0; 50];
            frame[..9].copy_from_slice(&[5, 0x10, 0x34, 63, 0, 13, 0, 41, 0]);
            frame[10] = 1;
            frame[11..17].copy_from_slice(&[6, 5, 4, 3, 2, 1]);
            frame[17] = 3;
            frame[18..21].copy_from_slice(&[2, 1, 6]);
            frame[49] = 174;
            assert_eq!(report(&frame), Some((1, [1, 2, 3, 4, 5, 6], &[2, 1, 6][..], 174)));
            for length in 0..50 {
                assert!(report(&frame[..length]).is_none());
            }
            frame[17] = 32;
            assert!(report(&frame).is_none());
            frame[17] = 3;
            frame[3] = 50;
            assert!(report(&frame).is_none());
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::Receiver;
