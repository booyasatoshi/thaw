//! The unit's display, ring and button, for the UI.
//!
//! Display: /dev/fb0, two 480x640 pages of 32-bit BGRX that nlclient flips
//! between; the visible one is the page the panning offset names. While the
//! UI owns the display, nlclient's patched eglSwapBuffers (custom_swap in
//! custom_screen.c) presents nothing, so the UI paints the visible page.
//! nlclient sees ownership through OWNER: this process's pid, checked live,
//! so the display returns to nlclient the moment this process is gone.
//!
//! Input: the ring (REL_DIAL on "2280000.adc") and the button (KEY_ENTER on
//! "gpio-keys"). Grabbed (EVIOCGRAB), only this process reads them. Events
//! written to a node go to its readers, or only to the grabber while it is
//! grabbed: `nudge` lets go for the length of one write to reach nlclient.
//!
//! The gen 2: its display is 320x320 (two pages of 320x640), each frame
//! scaled by 2/3 on its way to the panel and by 3/2 read back, so the UI
//! draws at 480 as on the gen 3. Its ring is an optical sensor ("avago-adbs-
//! a330", REL_X, clockwise up, about 4000 counts a turn) and its button the
//! power button ("twl4030_pwrbutton", KEY_POWER): read as REL_DIAL and
//! KEY_ENTER, and written back to nlclient as its own.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::time::{Duration, Instant};

use super::prof;

pub const OWNER: &str = "/var/run/unfr0zen/screen.owner";
const REST: &str = "/var/run/unfr0zen/screen.rest";
const KEEPER_RESTS: &str = "/var/run/unfr0zen/keeper.rests";
const KEEPER: &str = "/var/run/unfr0zen/keeper.pid";
const FB_PRIVATE: &str = "/var/run/unfr0zen/fb.private";
const FB_PRIVATE_OWNER: &str = "/var/run/unfr0zen/fb.private-owner";
const BEEPER: &str = "pwm-beeper";
const EV_SND: u16 = 0x12;
const SND_TONE: u16 = 2;
pub const EV_KEY: u16 = 1;
pub const EV_REL: u16 = 2;
pub const KEY_ENTER: u16 = 28;
pub const REL_DIAL: u16 = 7;
const REL_X: u16 = 0;
const KEY_POWER: u16 = 116;

/// A generation's ring and button: their input devices, and the codes they
/// report. `ring_sign` turns its counts to the gen 3's (anticlockwise up).
struct Controls {
    ring: &'static str,
    ring_code: u16,
    ring_sign: i32,
    button: &'static str,
    button_code: u16,
}

const CONTROLS: [Controls; 2] = [
    Controls { ring: "2280000.adc", ring_code: REL_DIAL, ring_sign: 1, button: "gpio-keys", button_code: KEY_ENTER },
    Controls {
        ring: "avago-adbs-a330",
        ring_code: REL_X,
        ring_sign: 1,
        button: "twl4030_pwrbutton",
        button_code: KEY_POWER,
    },
];
const EVIOCGRAB: libc::c_ulong = 0x4004_4590;
const EVIOCSCLOCKID: libc::c_ulong = 0x4004_45a0;

pub fn own(yes: bool) {
    let result = if yes {
        crate::nlclient::settings_ui::publish("screen.owner", format!("{} 0", std::process::id()).as_bytes())
    } else {
        match std::fs::remove_file(OWNER) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    };
    if let Err(e) = result {
        crate::logf!("ui: {OWNER}: {e}");
    }
}

/// A framebuffer read while our lease remains active cannot establish that
/// nlclient has returned to an unobscured dial after a protected native alert.
pub fn owns_display() -> bool {
    std::fs::read_to_string(OWNER).ok().and_then(|text| process_marker(&text)) == Some(std::process::id())
}

/// Whether the display is another process's: the owner file names a live
/// process that isn't this one, and has no heartbeat, which only the UI
/// writes (Doom's launcher, which may outlive a restart of nestlocal). A
/// file with a heartbeat is an earlier nestlocal's, whose pid may be reused.
pub fn owned_elsewhere() -> bool {
    foreign_owner(&std::fs::read_to_string(OWNER).unwrap_or_default())
        // SAFETY: signal 0 only asks whether the process exists.
        .is_some_and(|pid| unsafe { libc::kill(pid, 0) } == 0)
}

/// The pid an owner file names, when it has no heartbeat and isn't ours.
fn foreign_owner(text: &str) -> Option<i32> {
    let mut words = text.split_whitespace();
    let pid = words.next()?.parse::<i32>().ok().filter(|&pid| pid > 1 && pid as u32 != std::process::id())?;
    words.next().is_none().then_some(pid)
}

/// The owner's heartbeat: nlclient's patch (keeper.rests and on) takes the
/// display back from an owner whose beat stops changing.
pub fn beat(beat: u32) {
    if let Err(e) =
        crate::nlclient::settings_ui::publish("screen.owner", format!("{} {beat}", std::process::id()).as_bytes())
    {
        crate::logf!("ui: {OWNER}: {e}");
    }
}

/// Favours the calling thread (the UI's) over the rest of the unit's work
/// when both want its one core: a frame late shows as a stutter, and what
/// it holds up meanwhile (MQTT, nlclient's own housekeeping) is in no hurry.
/// It sleeps between frames and while nothing moves.
///
/// Not on the gen 2, whose frames take most of its slower core: nlclient
/// held up there misses its heartbeats, and nlheartbeatd restarts the unit.
pub fn favour() {
    let favoured = crate::device::current().generation != 2;
    // SAFETY: setpriority on the calling thread (0), which Linux takes a
    // nice value for apart from the process's other threads.
    #[cfg(target_os = "linux")]
    if favoured && unsafe { libc::setpriority(libc::PRIO_PROCESS as _, 0, -10) } != 0 {
        crate::logf!("ui: priority: {}", std::io::Error::last_os_error());
    }
    let _ = favoured;
}

/// Whether nlclient's patch can leave the display to go out while the UI
/// holds it (screen.rest), and takes it back from a hung owner.
pub fn rests() -> bool {
    Path::new(KEEPER_RESTS).exists()
}

/// Leaves the display to nlclient's own timing (true) though the UI holds
/// it, or has nlclient keep it lit while the UI owns it.
pub fn rest(yes: bool) {
    let result = if yes {
        crate::nlclient::settings_ui::publish("screen.rest", b"")
    } else {
        match std::fs::remove_file(REST) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    };
    if let Err(e) = result {
        crate::logf!("ui: {REST}: {e}");
    }
}

/// Whether the patch's display keeper runs in the nlclient running now: it
/// starts at nlclient's first bucket commit, which on the gen 2 can be long
/// in coming (Sender::nudge_nlclient).
pub fn keeper_runs() -> bool {
    let pid = std::fs::read_to_string(KEEPER).ok().and_then(|text| process_marker(&text));
    pid.is_some_and(nlclient_running)
}

/// Upstream framebuffer keepers append their globals address after the pid.
fn process_marker(text: &str) -> Option<u32> {
    text.split_whitespace().next()?.parse::<u32>().ok().filter(|&pid| pid > 1)
}

fn nlclient_running(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|comm| comm.trim() == "nlclient")
}

/// Prefer the upstream hook's dedicated acknowledgement. An older Fledge
/// hook wrote a pid directly to fb.private, while upstream keeps a timestamp
/// there. A keeper with a second field identifies the upstream format.
fn framebuffer_owner(ack: Option<&str>, legacy: &str, keeper: &str) -> Option<u32> {
    if let Some(ack) = ack {
        return process_marker(ack);
    }
    if keeper.split_whitespace().count() != 1 {
        return None;
    }
    let pid = legacy.trim().parse::<u32>().ok().filter(|&pid| pid > 1)?;
    (process_marker(keeper) == Some(pid)).then_some(pid)
}

/// Whether the gen 2's nlclient draws into private memory while the UI
/// owns the display: the native acknowledgement names a running nlclient.
/// The older Fledge hook's pid-only marker is also recognized. Upstream's
/// last-wake timestamp is kept separate from process identity.
fn nlclient_private() -> bool {
    let ack = std::fs::read_to_string(FB_PRIVATE_OWNER).ok();
    let legacy = std::fs::read_to_string(FB_PRIVATE).unwrap_or_default();
    let keeper = std::fs::read_to_string(KEEPER).unwrap_or_default();
    framebuffer_owner(ack.as_deref(), &legacy, &keeper).is_some_and(nlclient_running)
}

/// Asks nlclient to light its display (custom_screen.c's keeper).
pub fn wake_display() {
    if let Err(e) = crate::nlclient::settings_ui::publish("display.wake", b"") {
        crate::logf!("ui: display.wake: {e}");
    }
}

/// The Nest's click: the beeper's tone, at nlclient's own clickfrequency
/// and clickduration (/nestlabs/etc/client.config).
pub struct Beeper(Option<File>);

impl Beeper {
    pub fn open() -> Beeper {
        Beeper(node(BEEPER).map_err(|e| crate::logf!("ui: {e}: no clicks")).ok())
    }

    /// A notification's chime: two short rising notes.
    pub fn chime(&mut self) {
        self.melody(&[(1568, 90), (0, 40), (2093, 150)]);
    }

    /// USB removal uses falling notes so it differs from successful contact.
    pub fn disconnect_chime(&mut self) {
        self.melody(&[(2093, 90), (0, 40), (1568, 150)]);
    }

    fn melody(&mut self, notes: &[(i32, u64)]) {
        let Some(file) = &mut self.0 else { return };
        for &(tone, ms) in notes {
            let _ = file.write_all(&[encode(EV_SND, SND_TONE, tone), encode(0, 0, 0)].concat());
            std::thread::sleep(Duration::from_millis(ms));
        }
        let _ = file.write_all(&[encode(EV_SND, SND_TONE, 0), encode(0, 0, 0)].concat());
    }

    /// A Focus block run out: `count` tones (up to three), rising for a
    /// focus block done (time for a break), falling for a break over.
    pub fn tones(&mut self, count: u8, rising: bool) {
        let Some(file) = &mut self.0 else { return };
        let notes = if rising { [1047, 1319, 1568] } else { [1568, 1319, 1047] };
        let count = usize::from(count.min(3));
        let notes = if count == 1 { &notes[1..2] } else { &notes[..count] };
        for (i, &tone) in notes.iter().enumerate() {
            if i > 0 {
                let _ = file.write_all(&[encode(EV_SND, SND_TONE, 0), encode(0, 0, 0)].concat());
                std::thread::sleep(Duration::from_millis(70));
            }
            let _ = file.write_all(&[encode(EV_SND, SND_TONE, tone), encode(0, 0, 0)].concat());
            std::thread::sleep(Duration::from_millis(if i + 1 == notes.len() { 260 } else { 150 }));
        }
        let _ = file.write_all(&[encode(EV_SND, SND_TONE, 0), encode(0, 0, 0)].concat());
    }

    pub fn click(&mut self) {
        self.tick(2000, 3);
    }

    /// A softer, lower click: a light turned off by the ring.
    pub fn click_low(&mut self) {
        self.tick(900, 5);
    }

    fn tick(&mut self, hertz: i32, ms: u64) {
        let Some(file) = &mut self.0 else { return };
        let _ = file.write_all(&[encode(EV_SND, SND_TONE, hertz), encode(0, 0, 0)].concat());
        std::thread::sleep(Duration::from_millis(ms));
        let _ = file.write_all(&[encode(EV_SND, SND_TONE, 0), encode(0, 0, 0)].concat());
    }
}

/// Switches the display's backlight on or off (bl_power), leaving its
/// brightness, which nlclient sets and lit() reads, as it is: off, a lit
/// display is truly dark, where black pixels still glow.
pub fn backlight(on: bool) {
    let Ok(dir) = std::fs::read_dir("/sys/class/backlight") else { return };
    for entry in dir.flatten() {
        // FB_BLANK_UNBLANK, FB_BLANK_POWERDOWN.
        if let Err(e) = std::fs::write(entry.path().join("bl_power"), if on { "0" } else { "4" }) {
            crate::logf!("ui: backlight {}: {e}", entry.path().display());
        }
    }
}

/// Whether the display is lit.
pub fn lit() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/backlight") else { return true };
    dir.flatten().any(|entry| {
        std::fs::read_to_string(entry.path().join("brightness"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(1)
            > 0
    })
}

/// A measured backlight state for diagnostics. Unknown reads break the
/// transition history rather than inventing a new screen wake.
pub fn observed_lit() -> Option<bool> {
    observed_lit_at(Path::new("/sys/class/backlight"))
}

fn observed_lit_at(root: &Path) -> Option<bool> {
    let mut known_off = false;
    let mut unknown = false;
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let read = |name| std::fs::read_to_string(entry.path().join(name)).ok()?.trim().parse::<u32>().ok();
        let power = read("bl_power").filter(|power| *power <= 4);
        let lit = match (power, read("actual_brightness")) {
            (Some(1..=4), _) => Some(false),
            (_, Some(brightness)) => Some(brightness > 0),
            (Some(0), None) => read("brightness").map(|brightness| brightness > 0),
            _ => None,
        };
        match lit {
            Some(true) => return Some(true),
            Some(false) => known_off = true,
            None => unknown = true,
        }
    }
    (known_off && !unknown).then_some(false)
}

pub struct Display {
    file: File,
    map: *mut u8,
    len: usize,
    stride: usize,
    /// The panel's side in pixels, as a Frame has it (paint::side).
    side: usize,
    /// Whether the panel shows the framebuffer turned a quarter clockwise,
    /// as a Frame is laid out for (the gen 3's). The gen 2's shows it as it
    /// is, so a Frame is turned back a quarter on its way.
    turned: bool,
    /// While the UI owns the display, it draws into the page that isn't
    /// shown and then pans to it, so no frame shows half drawn.
    flip: Option<Flip>,
    /// The UI's last underlying frame, without overlays: transitions and
    /// partial redraws must never accumulate an overlay's alpha.
    shown: Frame,
    overlay: Option<Overlay>,
    overlay_dirty: Option<(usize, usize)>,
    drawing: bool,
    /// When the gen 2's nlclient was last seen drawing aside (recheck).
    checked: std::time::Instant,
    /// Pans in a row that didn't land, on the gen 2 (check_pan).
    missed_pans: u8,
    /// When a capture was last left for tools (CAPTURE).
    captured: Option<std::time::Instant>,
}

/// The two pages, as nlclient's EGL flips between them: which one shows,
/// which one nlclient showed (its own again when the UI is done), and the
/// rows each lacks of the newest frame.
struct Flip {
    pages: [usize; 2],
    front: usize,
    home: usize,
    stale: [Option<(usize, usize)>; 2],
}

impl Flip {
    fn invalidate(&mut self, rows: Option<(usize, usize)>) {
        for stale in &mut self.stale {
            *stale = union(*stale, rows);
        }
    }

    fn next_page(&mut self, changed: Option<(usize, usize)>, side: usize) -> (usize, usize, usize) {
        let back = 1 - self.front;
        let (first, last) = union(changed, self.stale[back]).unwrap_or((0, side - 1));
        self.stale[back] = None;
        self.stale[self.front] = union(self.stale[self.front], changed);
        self.front = back;
        (self.pages[back], first, last)
    }
}

/// Only the nontransparent runs survive caching, in framebuffer row order.
/// Text and paths are rasterized once, when the overlay changes.
struct Overlay {
    rows: Vec<OverlayRow>,
}

struct OverlayRow {
    y: usize,
    start: usize,
    pixels: Vec<u8>,
}

impl Overlay {
    fn new(frame: &[u8], side: usize) -> Option<Self> {
        let mut rows = Vec::new();
        for (y, line) in frame.chunks_exact(side * 4).enumerate().take(side) {
            let pixels = line.as_chunks::<4>().0;
            let Some(first) = pixels.iter().position(|pixel| pixel[3] != 0) else { continue };
            let last = pixels.iter().rposition(|pixel| pixel[3] != 0).unwrap();
            rows.push(OverlayRow { y, start: first, pixels: line[first * 4..(last + 1) * 4].to_vec() });
        }
        (!rows.is_empty()).then_some(Self { rows })
    }

    fn range(&self) -> Option<(usize, usize)> {
        Some((self.rows.first()?.y, self.rows.last()?.y))
    }

    /// Source-over for a premultiplied BGRA run starting at frame column x.
    fn over(&self, y: usize, x: usize, target: &mut [u8]) {
        let Ok(at) = self.rows.binary_search_by_key(&y, |row| row.y) else { return };
        let row = &self.rows[at];
        let first = x.max(row.start);
        let last = (x + target.len() / 4).min(row.start + row.pixels.len() / 4);
        if first >= last {
            return;
        }
        let source = &row.pixels[(first - row.start) * 4..(last - row.start) * 4];
        let target = &mut target[(first - x) * 4..(last - x) * 4];
        for (source, target) in source.as_chunks::<4>().0.iter().zip(target.as_chunks_mut::<4>().0) {
            let inverse = 255 - u16::from(source[3]);
            for channel in 0..4 {
                target[channel] =
                    (u16::from(source[channel]) + (u16::from(target[channel]) * inverse + 127) / 255).min(255) as u8;
            }
        }
    }
}

const FBIOGET_VSCREENINFO: libc::c_ulong = 0x4600;
const CAPTURE_REQUEST: &str = "/var/run/unfr0zen/capture.request";
const CAPTURE: &str = "/var/run/unfr0zen/capture.raw";
const FBIOPAN_DISPLAY: libc::c_ulong = 0x4606;

fn union(a: Option<(usize, usize)>, b: Option<(usize, usize)>) -> Option<(usize, usize)> {
    match (a, b) {
        (Some((a0, a1)), Some((b0, b1))) => Some((a0.min(b0), a1.max(b1))),
        (a, None) => a,
        (None, b) => b,
    }
}

// SAFETY: the mapping is only touched by the UI thread that owns Display.
unsafe impl Send for Display {}

fn sys(name: &str) -> Result<String, String> {
    let path = format!("/sys/class/graphics/fb0/{name}");
    std::fs::read_to_string(&path).map(|s| s.trim().to_owned()).map_err(|e| format!("{path}: {e}"))
}

impl Display {
    pub fn open() -> Result<Display, String> {
        let stride: usize = sys("stride")?.parse().map_err(|_| "fb0: stride".to_string())?;
        let size = sys("virtual_size")?;
        let rows: usize = size.split(',').nth(1).and_then(|s| s.parse().ok()).ok_or("fb0: virtual_size")?;
        let side: usize = size.split(',').next().and_then(|s| s.parse().ok()).ok_or("fb0: virtual_size")?;
        if side != SIDE && side != SMALL {
            return Err(format!("fb0: a {side} pixel display"));
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/fb0")
            .map_err(|e| format!("/dev/fb0: {e}"))?;
        let len = stride * rows;
        // SAFETY: a shared mapping of the framebuffer device, len its size.
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if map == libc::MAP_FAILED {
            return Err(format!("/dev/fb0: mmap: {}", std::io::Error::last_os_error()));
        }
        Ok(Display {
            file,
            map: map.cast(),
            len,
            stride,
            side,
            turned: side == SIDE,
            flip: None,
            shown: vec![0; side * side * 4],
            overlay: None,
            overlay_dirty: None,
            drawing: false,
            checked: std::time::Instant::now(),
            missed_pans: 0,
            captured: None,
        })
    }

    /// The panel's side in pixels.
    pub fn side(&self) -> usize {
        self.side
    }

    /// Caches a transparent premultiplied BGRA canvas for every presentation.
    /// A later partial redraw also repairs the old/new overlay rows on both pages.
    pub fn set_overlay(&mut self, layer: Option<Frame>) {
        if layer.as_ref().is_some_and(|frame| frame.len() != self.side * self.side * 4) {
            crate::logf!("ui: overlay does not match the display size");
            return;
        }
        let next = layer.as_deref().and_then(|frame| Overlay::new(frame, self.side));
        let changed = union(self.overlay.as_ref().and_then(Overlay::range), next.as_ref().and_then(Overlay::range));
        self.overlay = next;
        self.overlay_dirty = union(self.overlay_dirty, changed);
        if let Some(flip) = &mut self.flip {
            flip.invalidate(changed);
        }
    }

    /// Writes the frame's rows `first` to `last` into a page: as they are,
    /// or on the gen 2 the panel's columns they make, turned back a quarter.
    fn put(page: &mut [u8], stride: usize, side: usize, turned: bool, frame: &[u8], first: usize, last: usize) {
        let row = side * 4;
        let last = last.min(side - 1);
        if turned {
            for y in first..=last {
                page[y * stride..y * stride + row].copy_from_slice(&frame[y * row..(y + 1) * row]);
            }
            return;
        }
        thaw_pixels::turn::back(page, stride, side, frame, first, last);
    }

    /// Paints an overlay on cached row copies, never into the underlying frame.
    /// The unturned panel keeps its banded, contiguous framebuffer writes.
    #[allow(clippy::too_many_arguments)]
    fn put_with_overlay(
        page: &mut [u8],
        stride: usize,
        side: usize,
        turned: bool,
        frame: &[u8],
        overlay: Option<&Overlay>,
        first: usize,
        last: usize,
    ) {
        let Some(overlay) = overlay else { return Self::put(page, stride, side, turned, frame, first, last) };
        let row = side * 4;
        let last = last.min(side - 1);
        if turned {
            let mut line = vec![0; row];
            for y in first..=last {
                line.copy_from_slice(&frame[y * row..(y + 1) * row]);
                overlay.over(y, 0, &mut line);
                page[y * stride..y * stride + row].copy_from_slice(&line);
            }
            return;
        }
        const BAND: usize = 16;
        let mut band = vec![0; BAND * row];
        let mut run = [0; BAND * 4];
        for top in (0..side).step_by(BAND) {
            let rows = BAND.min(side - top);
            let column = side - top - rows;
            for x in first..=last {
                let start = x * row + column * 4;
                let run = &mut run[..rows * 4];
                run.copy_from_slice(&frame[start..start + rows * 4]);
                overlay.over(x, column, run);
                for (n, pixel) in run.as_chunks::<4>().0.iter().rev().enumerate() {
                    band[n * row + x * 4..n * row + x * 4 + 4].copy_from_slice(pixel);
                }
            }
            for n in 0..rows {
                let y = top + n;
                page[y * stride + first * 4..y * stride + (last + 1) * 4]
                    .copy_from_slice(&band[n * row + first * 4..n * row + (last + 1) * 4]);
            }
        }
    }

    /// A page as a Frame, from a copy read in whole rows (its memory is slow
    /// a pixel at a time): on the gen 2 turned a quarter, as put() undoes.
    fn take(page: &[u8], stride: usize, side: usize, turned: bool) -> Frame {
        let row = side * 4;
        let mut panel = Vec::with_capacity(side * row);
        for y in 0..side {
            panel.extend_from_slice(&page[y * stride..y * stride + row]);
        }
        if turned {
            return panel;
        }
        let mut frame = Vec::with_capacity(side * row);
        for x in 0..side {
            for c in 0..side {
                let at = (side - 1 - c) * row + x * 4;
                frame.extend_from_slice(&panel[at..at + 4]);
            }
        }
        frame
    }

    /// The panning offset's row: the page shown.
    fn pan(&self) -> usize {
        sys("pan").ok().and_then(|s| s.split(',').nth(1)?.parse().ok()).unwrap_or(0)
    }

    /// The first byte of the visible page.
    fn page(&self) -> usize {
        match &self.flip {
            Some(flip) => flip.pages[flip.front] * self.stride,
            None => (self.pan() * self.stride).min(self.len.saturating_sub(self.stride * self.side)),
        }
    }

    /// Pans the display to the page starting at row `y`.
    fn pan_to(&mut self, y: usize) -> std::io::Result<()> {
        let mut var = [0u32; 40];
        // SAFETY: fb_var_screeninfo is 160 bytes; yoffset its sixth word.
        unsafe {
            if libc::ioctl(self.file.as_raw_fd(), FBIOGET_VSCREENINFO as _, var.as_mut_ptr()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            var[5] = y as u32;
            if libc::ioctl(self.file.as_raw_fd(), FBIOPAN_DISPLAY as _, var.as_mut_ptr()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    /// Whether the display shows a page other than the UI's own last frame:
    /// waking can pan it back to nlclient's.
    pub fn lost(&self) -> bool {
        match &self.flip {
            Some(flip) => self.pan() != flip.pages[flip.front],
            None => false,
        }
    }

    /// Maps fb0 again if it has grown to two pages since it was mapped: the
    /// gen 2's nlclient makes its second page as it sets up its display,
    /// which can come after this process opened it. Mapped at one page, the
    /// UI could neither flip nor reach the page nlclient left shown.
    fn grow(&mut self) {
        if self.len >= 2 * self.side * self.stride {
            return;
        }
        let Some(rows) = sys("virtual_size").ok().and_then(|s| s.split(',').nth(1)?.parse::<usize>().ok()) else {
            return;
        };
        let Some(len) = grown(self.len, self.stride, rows) else { return };
        // SAFETY: a shared mapping of the framebuffer device, len its size now.
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                self.file.as_raw_fd(),
                0,
            )
        };
        if map == libc::MAP_FAILED {
            crate::logf!("ui: /dev/fb0: mmap of {rows} rows: {}", std::io::Error::last_os_error());
            return;
        }
        // SAFETY: unmaps what was mapped before; nothing borrows it past a call.
        unsafe { libc::munmap(self.map.cast(), self.len) };
        crate::logf!("ui: fb0 grew to {rows} rows: mapped again");
        (self.map, self.len) = (map.cast(), len);
    }

    /// The UI takes the display: from now on frames are drawn unseen and
    /// flipped to. Without two pages it draws straight on the shown one.
    pub fn begin(&mut self) {
        self.grow();
        if !self.drawing {
            self.shown = self.save();
        }
        self.drawing = true;
        let rows = self.len / self.stride;
        if rows < 2 * self.side {
            return;
        }
        // The gen 2's nlclient goes on drawing while the UI owns the display
        // (its present is skipped, not its drawing): into private memory once
        // its patch has mapped some over its pages (nlclient_private), and
        // until then into the page it doesn't show, so the UI keeps to the
        // one shown, drawing straight on it. Asked to draw, nlclient presents,
        // which is when its patch goes private.
        let home = usize::from(self.pan() >= rows / 2);
        let pages = if self.turned || nlclient_private() { [0, rows / 2] } else { [self.pan(); 2] };
        let home = if pages[0] == pages[1] { 0 } else { home };
        self.flip = Some(Flip { pages, front: home, home, stale: [Some((0, self.side - 1)); 2] });
        if !self.turned && pages[0] == pages[1] {
            wake_display();
        }
        self.checked = std::time::Instant::now();
        self.missed_pans = 0;
    }

    /// On the gen 2: both pages to flip between once nlclient draws into
    /// private memory, or back to the one shown if it no longer does (a new
    /// nlclient). Checked a few times a second.
    fn recheck(&mut self) {
        if self.turned || self.checked.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.checked = std::time::Instant::now();
        let rows = self.len / self.stride;
        let private = nlclient_private();
        let pan = self.pan();
        let Some(flip) = self.flip.as_mut() else { return };
        let single = flip.pages[0] == flip.pages[1];
        if private && single {
            let home = usize::from(pan >= rows / 2);
            *flip = Flip { pages: [0, rows / 2], front: home, home, stale: [Some((0, self.side - 1)); 2] };
            crate::logf!("ui: nlclient draws aside: flipping between both pages");
        } else if !private && !single {
            let home = flip.pages[flip.home];
            *flip = Flip { pages: [home; 2], front: 0, home: 0, stale: [Some((0, self.side - 1)); 2] };
            crate::logf!("ui: nlclient draws on fb0 again: keeping to one page");
        }
    }

    /// Releases a temporary owner without replaying an older saved frame.
    /// nlclient presents its current native alert after the owner flag clears.
    pub fn yield_native(&mut self) {
        self.drawing = false;
        self.flip = None;
        self.missed_pans = 0;
    }

    /// Gives the display back showing `frame` (nlclient's) on nlclient's
    /// own page, as its EGL left it.
    pub fn end(&mut self, frame: &[u8]) {
        self.drawing = false;
        self.shown.copy_from_slice(frame);
        let flip = self.flip.take();
        let home = flip.as_ref().map(|flip| flip.pages[flip.home]);
        let start = home.map_or_else(|| self.page(), |y| y * self.stride);
        let (stride, side, turned) = (self.stride, self.side, self.turned);
        Self::put(&mut self.bytes()[start..], stride, side, turned, frame, 0, side - 1);
        if let Some(home) = home {
            if let Err(e) = self.pan_to(home) {
                crate::logf!("ui: pan: {e}");
            }
        }
    }

    /// Writes rows into the page to show next and flips to it: `rows`
    /// those changed (None, all), each given by `each`.
    fn present(&mut self, rows: Option<(usize, usize)>, mut each: impl FnMut(usize, &mut [u8])) {
        self.recheck();
        let (stride, side, turned) = (self.stride, self.side, self.turned);
        let row = side * 4;
        let changed = rows.unwrap_or((0, side - 1));
        for y in changed.0..=changed.1.min(side - 1) {
            each(y, &mut self.shown[y * row..(y + 1) * row]);
        }
        let changed = union(Some(changed), self.overlay_dirty.take());
        let (start, first, last, pan) = match self.flip.as_mut() {
            Some(flip) => {
                let (y, first, last) = flip.next_page(changed, side);
                (y * stride, first, last, Some(y))
            }
            None => {
                let (first, last) = changed.unwrap_or((0, side - 1));
                (self.page(), first, last, None)
            }
        };
        // SAFETY: map is len bytes, mapped for this Display's life; shown is a separate field.
        let page = unsafe { std::slice::from_raw_parts_mut(self.map.add(start), self.len - start) };
        prof::time(prof::Part::Copy, || {
            Self::put_with_overlay(page, stride, side, turned, &self.shown, self.overlay.as_ref(), first, last);
        });
        // For tools (utils/nest-screen.py): the frame about to show, whole,
        // where reading the framebuffer could catch the next one being drawn.
        if std::fs::remove_file(CAPTURE_REQUEST).is_ok() {
            let mut frame = self.shown.clone();
            if let Some(overlay) = &self.overlay {
                for row in &overlay.rows {
                    overlay.over(row.y, 0, &mut frame[row.y * side * 4..(row.y + 1) * side * 4]);
                }
            }
            let _ = crate::nlclient::settings_ui::publish("capture.raw", &frame);
            self.captured = Some(std::time::Instant::now());
        }
        // On the gen 2 /var/run is memory it can't spare (400 KB): a
        // capture is for a tool to read at once, and gone half a minute on.
        if !turned && self.captured.is_some_and(|at| at.elapsed() > Duration::from_secs(30)) {
            self.captured = None;
            let _ = std::fs::remove_file(CAPTURE);
        }
        if let Some(y) = pan {
            if let Err(e) = prof::time(prof::Part::Pan, || self.pan_to(y)) {
                crate::logf!("ui: pan: {e}");
            }
            if !turned {
                self.check_pan(y);
            }
        }
    }

    /// On the gen 2: whether the pan to `y` landed. Twice in a row not, the
    /// UI draws on the page that does show (and says so), rather than go on
    /// drawing where nothing is seen: a blank display under a live ring.
    fn check_pan(&mut self, y: usize) {
        let shown = self.pan();
        let give_up;
        (self.missed_pans, give_up) = missed_pan(self.missed_pans, shown, y);
        if !give_up {
            return;
        }
        crate::logf!("ui: panned to {y} but {shown} shows, twice: drawing on {shown}");
        if let Some(flip) = self.flip.as_mut() {
            *flip = Flip { pages: [shown; 2], front: 0, home: 0, stale: [Some((0, self.side - 1)); 2] };
        }
        // Not flipping between both again until nlclient is seen drawing
        // aside afresh (recheck), a little later.
        self.checked = std::time::Instant::now() + Duration::from_secs(5);
    }

    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: map is len bytes, mapped for this Display's life.
        unsafe { std::slice::from_raw_parts_mut(self.map, self.len) }
    }

    /// The visible page as a Frame: what nlclient shows.
    pub fn save(&mut self) -> Frame {
        self.grow();
        let (start, stride, side, turned) = (self.page(), self.stride, self.side, self.turned);
        let page = &self.bytes()[start..];
        prof::time(prof::Part::Read, || Self::take(page, stride, side, turned))
    }

    /// What shows: the UI's own last frame while it has the display (and
    /// it wasn't panned away), else the display read back.
    pub fn current(&mut self) -> Frame {
        if self.drawing && !self.lost() {
            return self.shown.clone();
        }
        self.save()
    }

    /// Shows a Frame.
    pub fn show(&mut self, frame: &[u8]) {
        let row = self.side * 4;
        self.present(None, |y, line| line.copy_from_slice(&frame[y * row..(y + 1) * row]));
    }

    /// Shows a Frame of which only rows `first` to `last` changed.
    pub fn show_rows(&mut self, frame: &[u8], first: usize, last: usize) {
        let row = self.side * 4;
        self.present(Some((first, last)), |y, line| line.copy_from_slice(&frame[y * row..(y + 1) * row]));
    }

    /// `from` sliding out and `to` in by `by` pixels, sideways as the
    /// display stands: the framebuffer's rows, as it is mounted turned.
    pub fn slide(&mut self, from: &[u8], to: &[u8], by: usize, clockwise: bool) {
        let (side, row) = (self.side, self.side * 4);
        let by = by.min(side);
        self.present(None, |y, line| line.copy_from_slice(slid(from, to, by, clockwise, side, row, y)));
    }
}

/// Pans in a row that didn't land, after one to `y` with `shown` showing,
/// and whether that is the second (counting starts again).
fn missed_pan(missed: u8, shown: usize, y: usize) -> (u8, bool) {
    match (shown == y, missed + 1) {
        (true, _) => (0, false),
        (false, 2..) => (0, true),
        (false, n) => (n, false),
    }
}

/// The length to map fb0 at again, when its `rows` of `stride` bytes are
/// more than the `len` mapped (Display::grow).
fn grown(len: usize, stride: usize, rows: usize) -> Option<usize> {
    let now = rows.checked_mul(stride)?;
    (now > len).then_some(now)
}

/// Frame row `y` of `from` slid `by` rows towards `to` (Display::slide).
fn slid<'a>(from: &'a [u8], to: &'a [u8], by: usize, clockwise: bool, side: usize, row: usize, y: usize) -> &'a [u8] {
    let (source, at) = if clockwise {
        if y + by < side {
            (from, y + by)
        } else {
            (to, y + by - side)
        }
    } else if y >= by {
        (from, y - by)
    } else {
        (to, y + side - by)
    };
    &source[at * row..(at + 1) * row]
}

/// `from` slid `by` rows towards `to`, into `out`, as Display::slide shows it.
pub fn slide_into(out: &mut [u8], from: &[u8], to: &[u8], by: usize, clockwise: bool) {
    let side = super::paint::side() as usize;
    let row = side * 4;
    let by = by.min(side);
    for (y, line) in out.chunks_exact_mut(row).enumerate().take(side) {
        line.copy_from_slice(slid(from, to, by, clockwise, side, row, y));
    }
}

impl Display {
    /// `to` over `from` at `alpha` of 256.
    pub fn fade(&mut self, from: &[u8], to: &[u8], alpha: u16) {
        let row = self.side * 4;
        let mut blended = vec![0u8; row];
        self.present(None, |y, line| {
            // Into a line written to the framebuffer whole: its memory is
            // slow a byte at a time.
            thaw_pixels::blend::mix(&mut blended, &from[y * row..(y + 1) * row], &to[y * row..(y + 1) * row], alpha);
            line.copy_from_slice(&blended);
        });
    }
}

/// The gen 3's display side; the gen 2's.
const SIDE: usize = 480;
const SMALL: usize = 320;

/// A screen as the framebuffer holds it: the panel's side (paint::side) in
/// rows of as many BGRX pixels, the picture turned a quarter anticlockwise,
/// as the gen 3's panel shows the framebuffer turned a quarter clockwise.
pub type Frame = Vec<u8>;

/// A screen drawn for the panel (paint::for_panel) as a Frame: as it is.
pub fn frame(canvas: super::paint::Canvas) -> Frame {
    canvas.pixmap.take()
}

impl Drop for Display {
    fn drop(&mut self) {
        // SAFETY: unmaps what open mapped.
        unsafe { libc::munmap(self.map.cast(), self.len) };
    }
}

pub struct Event {
    pub at: Instant,
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

pub struct Input {
    ring: File,
    button: File,
    grabbed: bool,
    controls: &'static Controls,
    clock: libc::clockid_t,
}

fn node(name: &str) -> Result<File, String> {
    let dir = std::fs::read_dir("/sys/class/input").map_err(|e| format!("/sys/class/input: {e}"))?;
    for entry in dir.flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if !file.starts_with("event") {
            continue;
        }
        let device = std::fs::read_to_string(entry.path().join("device/name")).unwrap_or_default();
        if device.trim() == name {
            let path = Path::new("/dev/input").join(&file);
            return std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path)
                .map_err(|e| format!("{}: {e}", path.display()));
        }
    }
    Err(format!("no input device {name}"))
}

use std::os::unix::fs::OpenOptionsExt;

fn grab(file: &File, yes: bool) -> std::io::Result<()> {
    // SAFETY: EVIOCGRAB takes an int by value.
    if unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGRAB as _, yes as libc::c_int) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Both readers must timestamp events with the same clock before their
/// streams can be merged. Older kernels do not support EVIOCSCLOCKID and
/// leave a newly opened reader on CLOCK_REALTIME.
fn input_clock(
    mut select: impl FnMut(usize, libc::clockid_t) -> std::io::Result<()>,
) -> Result<libc::clockid_t, String> {
    let selected = [select(0, libc::CLOCK_MONOTONIC).is_ok(), select(1, libc::CLOCK_MONOTONIC).is_ok()];
    if selected == [true, true] {
        return Ok(libc::CLOCK_MONOTONIC);
    }
    for (index, changed) in selected.into_iter().enumerate() {
        if changed {
            select(index, libc::CLOCK_REALTIME).map_err(|e| format!("restore input clock: {e}"))?;
        }
    }
    Ok(libc::CLOCK_REALTIME)
}

#[derive(Clone, Copy)]
struct EventTime {
    clock: Duration,
    at: Instant,
}

impl EventTime {
    fn now(clock: libc::clockid_t) -> Option<Self> {
        let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        let at = Instant::now();
        // SAFETY: time is valid writable storage for clock_gettime.
        if unsafe { libc::clock_gettime(clock, &mut time) } != 0 || time.tv_sec < 0 || time.tv_nsec < 0 {
            return None;
        }
        Some(Self { clock: Duration::new(time.tv_sec as u64, time.tv_nsec as u32), at })
    }

    fn decode(self, raw: &[u8; 16], controls: &Controls) -> Option<Event> {
        let seconds = i32::from_ne_bytes(raw[..4].try_into().unwrap());
        let micros = i32::from_ne_bytes(raw[4..8].try_into().unwrap());
        let at = if seconds >= 0 && (0..1_000_000).contains(&micros) {
            let stamp = Duration::new(seconds as u64, micros as u32 * 1_000);
            if stamp <= self.clock {
                self.at.checked_sub(self.clock - stamp)
            } else {
                self.at.checked_add(stamp - self.clock)
            }
            .unwrap_or(self.at)
        } else {
            self.at
        };
        let kind = u16::from_ne_bytes([raw[8], raw[9]]);
        let code = u16::from_ne_bytes([raw[10], raw[11]]);
        let value = i32::from_ne_bytes([raw[12], raw[13], raw[14], raw[15]]);
        let (code, value) = match (kind, code) {
            (EV_REL, code) if code == controls.ring_code => (REL_DIAL, value * controls.ring_sign),
            (EV_KEY, code) if code == controls.button_code => (KEY_ENTER, value),
            (EV_REL | EV_KEY, _) => (code, value),
            _ => return None,
        };
        Some(Event { at, kind, code, value })
    }
}

fn ordered(mut events: Vec<Event>) -> Vec<Event> {
    // A stable sort preserves each reader's order when timestamps tie.
    events.sort_by_key(|event| event.at);
    events
}

/// One input_event as the unit's 32-bit kernel lays it out.
fn encode(kind: u16, code: u16, value: i32) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[8..10].copy_from_slice(&kind.to_ne_bytes());
    out[10..12].copy_from_slice(&code.to_ne_bytes());
    out[12..16].copy_from_slice(&value.to_ne_bytes());
    out
}

impl Input {
    pub fn open() -> Result<Input, String> {
        let mut missing = Vec::new();
        for controls in &CONTROLS {
            match (node(controls.ring), node(controls.button)) {
                (Ok(ring), Ok(button)) => {
                    let files = [&ring, &button];
                    let clock = input_clock(|index, clock| {
                        // SAFETY: EVIOCSCLOCKID reads the clock id from a valid pointer.
                        if unsafe { libc::ioctl(files[index].as_raw_fd(), EVIOCSCLOCKID as _, &clock) } != 0 {
                            Err(std::io::Error::last_os_error())
                        } else {
                            Ok(())
                        }
                    })?;
                    return Ok(Input { ring, button, grabbed: false, controls, clock });
                }
                (Err(e), _) | (_, Err(e)) => missing.push(e),
            }
        }
        Err(missing.join(", "))
    }

    pub fn grab(&mut self, yes: bool) {
        if self.grabbed == yes {
            return;
        }
        for file in [&self.ring, &self.button] {
            if let Err(e) = grab(file, yes) {
                crate::logf!("ui: grab {yes}: {e}");
            }
        }
        self.grabbed = yes;
    }

    /// Waits up to `timeout` for input; returns what arrived.
    pub fn wait(&mut self, timeout: Duration) -> Vec<Event> {
        let mut fds = [
            libc::pollfd { fd: self.ring.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: self.button.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: fds is two valid pollfds.
        unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout.as_millis() as libc::c_int) };
        let reference = EventTime::now(self.clock);
        let fallback = Instant::now();
        let timed = reference.is_some();
        let reference = reference.unwrap_or(EventTime { clock: Duration::ZERO, at: fallback });
        let mut events = Vec::new();
        for file in [&mut self.ring, &mut self.button] {
            let mut buffer = [0u8; 16 * 32];
            while let Ok(read) = file.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                for raw in buffer[..read].as_chunks::<16>().0 {
                    if let Some(mut event) = reference.decode(raw, self.controls) {
                        if !timed {
                            event.at = fallback;
                        }
                        events.push(event);
                    }
                }
            }
        }
        ordered(events)
    }

    /// A turn of the ring for nlclient, as a hand makes one: `reports`
    /// reports of `raw` counts, 25 ms apart (its menus take no other).
    pub fn hand_turn(&mut self, raw: i32, reports: usize) {
        let c = self.controls;
        let report: Vec<u8> = [encode(EV_REL, c.ring_code, raw * c.ring_sign), encode(0, 0, 0)].concat();
        for _ in 0..reports {
            self.send(true, &report);
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// A press and release of the button, for nlclient.
    pub fn press(&mut self) {
        let key = self.controls.button_code;
        let down: Vec<u8> = [encode(EV_KEY, key, 1), encode(0, 0, 0)].concat();
        let up: Vec<u8> = [encode(EV_KEY, key, 0), encode(0, 0, 0)].concat();
        self.send(false, &down);
        std::thread::sleep(Duration::from_millis(120));
        self.send(false, &up);
    }

    fn send(&mut self, ring: bool, report: &[u8]) {
        let was = self.grabbed;
        self.grab(false);
        let file = if ring { &mut self.ring } else { &mut self.button };
        if let Err(e) = file.write_all(report) {
            crate::logf!("ui: inject: {e}");
        }
        // The write reached this process's reader too: it is not input.
        let mut discard = [0u8; 16 * 8];
        while matches!(file.read(&mut discard), Ok(n) if n > 0) {}
        self.grab(was);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_event(seconds: i32, micros: i32, kind: u16, code: u16, value: i32) -> [u8; 16] {
        let mut raw = encode(kind, code, value);
        raw[..4].copy_from_slice(&seconds.to_ne_bytes());
        raw[4..8].copy_from_slice(&micros.to_ne_bytes());
        raw
    }

    #[test]
    fn input_timestamps_preserve_a_batched_hold_and_cross_device_order() {
        let reference = EventTime { clock: Duration::from_secs(12), at: Instant::now() };
        let decode = |raw| reference.decode(&raw, &CONTROLS[0]).unwrap();
        // The ring reader is drained first, but its turn occurred between
        // the button reader's press and release, 800 ms apart.
        let events = ordered(vec![
            decode(input_event(11, 500_000, EV_REL, REL_DIAL, -2)),
            decode(input_event(11, 0, EV_KEY, KEY_ENTER, 1)),
            decode(input_event(11, 800_000, EV_KEY, KEY_ENTER, 0)),
        ]);
        assert_eq!(
            events.iter().map(|event| (event.kind, event.value)).collect::<Vec<_>>(),
            [(EV_KEY, 1), (EV_REL, -2), (EV_KEY, 0)]
        );
        assert_eq!(events[2].at.duration_since(events[0].at), Duration::from_millis(800));
        assert_eq!(reference.at.duration_since(events[0].at), Duration::from_secs(1));
    }

    #[test]
    fn input_timestamps_keep_ties_and_normalize_only_generation_codes() {
        let reference = EventTime { clock: Duration::from_secs(12), at: Instant::now() };
        let raw = [
            input_event(11, 900_000, EV_KEY, KEY_POWER, 1),
            input_event(11, 900_000, EV_KEY, KEY_POWER, 2),
            input_event(11, 900_000, EV_KEY, KEY_POWER, 0),
            input_event(12, 0, EV_REL, REL_X, 7),
            input_event(12, 1, EV_KEY, 99, 1),
        ];
        let events = ordered(raw.iter().map(|event| reference.decode(event, &CONTROLS[1]).unwrap()).collect());
        assert_eq!(
            events.iter().map(|event| (event.code, event.value)).collect::<Vec<_>>(),
            [(KEY_ENTER, 1), (KEY_ENTER, 2), (KEY_ENTER, 0), (REL_DIAL, 7), (99, 1)]
        );
        assert_eq!(events[4].at.duration_since(reference.at), Duration::from_micros(1));
    }

    #[test]
    fn invalid_input_timestamps_use_the_read_time() {
        let reference = EventTime { clock: Duration::from_secs(12), at: Instant::now() };
        for (seconds, micros) in [(-1, 0), (12, -1), (12, 1_000_000)] {
            let event = reference.decode(&input_event(seconds, micros, EV_KEY, KEY_ENTER, 1), &CONTROLS[0]).unwrap();
            assert_eq!(event.at, reference.at);
        }
    }

    #[test]
    fn input_clocks_use_monotonic_together_or_restore_realtime() {
        for supported in [[true, true], [true, false], [false, true], [false, false]] {
            let mut calls = Vec::new();
            let clock = input_clock(|index, clock| {
                calls.push((index, clock));
                if clock == libc::CLOCK_REALTIME || supported[index] {
                    Ok(())
                } else {
                    Err(std::io::Error::from_raw_os_error(libc::EINVAL))
                }
            })
            .unwrap();
            let mut expected = vec![(0, libc::CLOCK_MONOTONIC), (1, libc::CLOCK_MONOTONIC)];
            if supported == [true, true] {
                assert_eq!(clock, libc::CLOCK_MONOTONIC);
            } else {
                assert_eq!(clock, libc::CLOCK_REALTIME);
                expected.extend(
                    supported
                        .into_iter()
                        .enumerate()
                        .filter(|(_, supported)| *supported)
                        .map(|(index, _)| (index, libc::CLOCK_REALTIME)),
                );
            }
            assert_eq!(calls, expected);
        }
        assert!(
            input_clock(|index, clock| {
                if index == 0 && clock == libc::CLOCK_MONOTONIC {
                    Ok(())
                } else {
                    Err(std::io::Error::from_raw_os_error(libc::EINVAL))
                }
            })
            .is_err(),
            "mixed clocks must not be used when restoring fails"
        );
    }

    #[test]
    fn wake_observation_uses_actual_backlight_and_rejects_unknown_power() {
        let root = tempfile::tempdir().unwrap();
        let panel = root.path().join("panel");
        std::fs::create_dir(&panel).unwrap();
        assert_eq!(observed_lit_at(root.path()), None);
        std::fs::write(panel.join("brightness"), "120").unwrap();
        assert_eq!(observed_lit_at(root.path()), None, "a requested brightness alone does not prove lit");
        std::fs::write(panel.join("bl_power"), "0").unwrap();
        std::fs::write(panel.join("actual_brightness"), "0").unwrap();
        assert_eq!(observed_lit_at(root.path()), Some(false));
        std::fs::write(panel.join("actual_brightness"), "120").unwrap();
        assert_eq!(observed_lit_at(root.path()), Some(true));
        std::fs::write(panel.join("bl_power"), "4").unwrap();
        assert_eq!(observed_lit_at(root.path()), Some(false), "blanking overrides the requested brightness");
    }

    #[test]
    fn a_gen_2_page_is_the_frame_turned_back_a_quarter() {
        let (side, row) = (SMALL, SMALL * 4);
        let mut frame = vec![0u8; side * row];
        // Frame row 10 (upright column 10), column 20 (upright y 299).
        frame[10 * row + 20 * 4] = 9;
        let mut page = vec![0u8; side * row];
        Display::put(&mut page, row, side, false, &frame, 0, side - 1);
        // Shown upright at x 10, y 299: the panel's row 299, column 10.
        assert_eq!(page[299 * row + 10 * 4], 9);
        assert_eq!(Display::take(&page, row, side, false), frame, "read back as it was");
    }

    #[test]
    fn a_gen_2_page_turned_in_bands_is_every_pixel_turned() {
        let (side, row) = (SMALL, SMALL * 4);
        let frame: Vec<u8> = (0..side * row).map(|i| (i * 7 % 251) as u8).collect();
        for (first, last) in [(0, side - 1), (37, 121), (300, 319), (5, 5)] {
            let mut page = vec![0u8; side * row];
            let mut want = page.clone();
            Display::put(&mut page, row, side, false, &frame, first, last);
            for y in 0..side {
                for x in first..=last {
                    let at = x * row + (side - 1 - y) * 4;
                    want[y * row + x * 4..y * row + x * 4 + 4].copy_from_slice(&frame[at..at + 4]);
                }
            }
            assert!(page == want, "rows {first}..={last}");
        }
    }

    #[test]
    fn two_pans_in_a_row_that_dont_land_give_up_flipping() {
        assert_eq!(missed_pan(0, 320, 320), (0, false), "landed");
        assert_eq!(missed_pan(0, 320, 0), (1, false), "once may be a page still turning");
        assert_eq!(missed_pan(1, 320, 0), (0, true), "twice: draw where it shows");
        assert_eq!(missed_pan(1, 0, 0), (0, false), "a landing in between starts again");
    }

    #[test]
    fn a_framebuffer_grown_after_opening_is_mapped_again() {
        let stride = 320 * 4;
        assert_eq!(grown(320 * stride, stride, 640), Some(640 * stride), "nlclient made its second page");
        assert_eq!(grown(640 * stride, stride, 640), None, "both pages mapped already");
        assert_eq!(grown(320 * stride, stride, 320), None, "still one page");
    }

    #[test]
    fn a_gen_3_page_is_the_frame() {
        let (side, row) = (SIDE, SIDE * 4);
        let mut frame = vec![0u8; side * row];
        frame[10 * row + 20 * 4] = 9;
        let mut page = vec![0u8; side * row];
        Display::put(&mut page, row, side, true, &frame, 0, side - 1);
        assert_eq!(page, frame);
        assert_eq!(Display::take(&page, row, side, true), frame);
    }

    #[test]
    fn overlay_uses_premultiplied_alpha_and_only_its_visible_row_runs() {
        let side = 4;
        let mut layer = vec![0; side * side * 4];
        layer[20..24].copy_from_slice(&[50, 20, 0, 128]);
        layer[28..32].copy_from_slice(&[10, 30, 70, 255]);
        let overlay = Overlay::new(&layer, side).unwrap();
        assert_eq!(overlay.range(), Some((1, 1)));
        assert_eq!(overlay.rows.len(), 1);
        assert_eq!(overlay.rows[0].start, 1);
        assert_eq!(overlay.rows[0].pixels.len(), 12);
        let base = [30, 60, 90, 255].repeat(side);
        let mut line = base.clone();
        overlay.over(1, 0, &mut line);
        assert_eq!(&line[4..8], &[65, 50, 45, 255]);
        assert_eq!(&line[8..12], &base[8..12], "transparent gap");
        assert_eq!(&line[12..16], &[10, 30, 70, 255]);
        let mut partial = base[8..].to_vec();
        overlay.over(1, 2, &mut partial);
        assert_eq!(&partial, &line[8..], "a band starting inside the cached row");
        let mut untouched = base.clone();
        overlay.over(0, 0, &mut untouched);
        assert_eq!(untouched, base);
    }

    #[test]
    fn partial_overlay_writes_preserve_the_base_and_panel_orientation() {
        for (side, turned) in [(SMALL, false), (SIDE, true)] {
            let row = side * 4;
            let stride = row + 16;
            let base = [30, 60, 90, 255].repeat(side * side);
            let mut layer = vec![0; base.len()];
            for (y, x, color) in [(37, 4, [50, 20, 0, 128]), (38, 20, [20, 40, 60, 255])] {
                let at = y * row + x * 4;
                layer[at..at + 4].copy_from_slice(&color);
            }
            let overlay = Overlay::new(&layer, side).unwrap();
            let mut page = vec![7; stride * side];
            Display::put(&mut page, stride, side, turned, &base, 0, side - 1);
            Display::put_with_overlay(&mut page, stride, side, turned, &base, Some(&overlay), 37, 37);
            let mut wanted = base.clone();
            wanted[37 * row + 16..37 * row + 20].copy_from_slice(&[65, 50, 45, 255]);
            assert_eq!(Display::take(&page, stride, side, turned), wanted);
            let first = page.clone();
            Display::put_with_overlay(&mut page, stride, side, turned, &base, Some(&overlay), 37, 37);
            assert_eq!(page, first, "presenting again must not accumulate alpha");
            assert_eq!(base, [30, 60, 90, 255].repeat(side * side), "cached transition base stays clean");
            assert!((0..side).all(|y| page[y * stride + row..(y + 1) * stride].iter().all(|&byte| byte == 7)));
            Display::put_with_overlay(&mut page, stride, side, turned, &base, None, 37, 37);
            assert_eq!(Display::take(&page, stride, side, turned), base, "clearing in a single-page presentation");
        }
    }

    #[test]
    fn clearing_the_overlay_repairs_both_pages_during_later_partial_redraws() {
        for (side, turned) in [(SMALL, false), (SIDE, true)] {
            let row = side * 4;
            let base = [10, 20, 30, 255].repeat(side * side);
            let mut layer = vec![0; base.len()];
            layer[20 * row + 8..20 * row + 12].copy_from_slice(&[100, 80, 60, 255]);
            let overlay = Overlay::new(&layer, side).unwrap();
            let mut pages = [vec![0; base.len()], vec![0; base.len()]];
            let mut flip = Flip { pages: [0, side], front: 0, home: 0, stale: [Some((0, side - 1)); 2] };
            for _ in 0..2 {
                let (page, first, last) = flip.next_page(Some((0, side - 1)), side);
                Display::put_with_overlay(
                    &mut pages[page / side],
                    row,
                    side,
                    turned,
                    &base,
                    Some(&overlay),
                    first,
                    last,
                );
            }
            assert!(pages.iter().all(|page| Display::take(page, row, side, turned) != base));
            flip.invalidate(overlay.range());
            assert!(flip.stale.iter().all(|rows| rows.is_some_and(|(first, last)| first <= 20 && last >= 20)));
            for _ in 0..2 {
                let (page, first, last) = flip.next_page(Some((100, 100)), side);
                Display::put_with_overlay(&mut pages[page / side], row, side, turned, &base, None, first, last);
            }
            assert!(pages.iter().all(|page| Display::take(page, row, side, turned) == base));
        }
    }
}

#[cfg(test)]
mod owner_tests {
    use super::{foreign_owner, framebuffer_owner, process_marker};

    #[test]
    fn keeper_pid_can_be_followed_by_the_upstream_globals_address() {
        assert_eq!(process_marker("77 123456\n"), Some(77));
        assert_eq!(process_marker("77\n"), Some(77));
        assert_eq!(process_marker("1 123456"), None);
        assert_eq!(process_marker("x 123456"), None);
        assert_eq!(process_marker(""), None);
    }

    #[test]
    fn upstream_framebuffer_timestamps_are_not_process_acknowledgements() {
        assert_eq!(framebuffer_owner(Some("77"), "1796812345", "77 123456"), Some(77));
        assert_eq!(framebuffer_owner(None, "1796812345", "77 123456"), None);
        assert_eq!(framebuffer_owner(None, "77", "77 123456"), None, "a timestamp may equal a pid");
        assert_eq!(framebuffer_owner(None, "77", "77"), Some(77), "older Fledge acknowledgement");
        assert_eq!(framebuffer_owner(None, "77", "88"), None, "an earlier native process");
        assert_eq!(framebuffer_owner(Some(""), "77", "77"), None, "a new-format acknowledgement is authoritative");
    }

    #[test]
    fn only_an_owner_without_a_heartbeat_that_is_not_us_is_another_s() {
        assert_eq!(foreign_owner("4321\n"), Some(4321), "Doom's launcher");
        assert_eq!(foreign_owner("4321 17"), None, "an earlier nestlocal's, with its heartbeat");
        assert_eq!(foreign_owner(&std::process::id().to_string()), None, "ours");
        assert_eq!(foreign_owner(""), None);
        assert_eq!(foreign_owner("1"), None);
        assert_eq!(foreign_owner("x"), None);
    }
}

/// A running game owns the display and input while the native launcher waits.
pub fn doom_playing() -> bool {
    // This is called for every frame; inspect processes at most twice a second.
    static LAST: std::sync::Mutex<Option<(std::time::Instant, bool)>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if let Some((at, playing)) = *last {
        if at.elapsed() < Duration::from_millis(500) {
            return playing;
        }
    }
    let playing = !crate::pids("doomgeneric").is_empty() || !crate::pids("doom").is_empty();
    *last = Some((std::time::Instant::now(), playing));
    playing
}
