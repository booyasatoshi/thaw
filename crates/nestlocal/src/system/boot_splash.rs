//! One early, synchronous boot image before the native display starts.
//! This path does not initialize the network, controller, sensors or HVAC.

#[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
mod frame {
    pub const SIDE: usize = 480;
    pub const LOGO_SIDE: usize = 188;
    pub const ARTWORK: &[u8] = include_bytes!(concat!(env!("UNFR0ZEN_ROOT"), "/assets/boot/boot-splash.png"));
    pub const IMAGE_SHA256: &str = "cc0bd414065495af3eb4dfd09d81c2c3aa6ce04f51d63de467ad56c91480c049";

    #[derive(Debug)]
    pub struct Layout {
        pub start: usize,
        pub stride: usize,
        pub memory: usize,
    }

    /// The known Gen 3 packed true-color mode. Refuse other hardware and
    /// layouts rather than changing their mode, palette or panning offset.
    pub fn layout(var: &[u32; 40], stride: u32, memory: u32, kind: u32, visual: u32) -> Result<Layout, String> {
        let color = |at: usize, offset| var[at..at + 3] == [offset, 8, 0];
        if var[0..3] != [480, 640, 480]
            || !(640..=1280).contains(&var[3])
            || var[4] != 0
            || var[5].checked_add(640).is_none_or(|end| end > var[3])
            || var[6] != 32
            || var[7] != 0
            || var[20] != 0
            || !color(8, 16)
            || !color(11, 8)
            || !color(14, 0)
            || !(var[17..20] == [24, 8, 0] || var[18] == 0)
            || kind != 0
            || visual != 2
            || !(1920..=8192).contains(&stride)
            || memory == 0
        {
            return Err("unsupported framebuffer mode".into());
        }
        let stride = stride as usize;
        let start = (var[5] as usize).checked_mul(stride).ok_or("framebuffer offset overflow")?;
        let end = start
            .checked_add((SIDE - 1).checked_mul(stride).ok_or("framebuffer size overflow")?)
            .and_then(|end| end.checked_add(SIDE * 4))
            .ok_or("framebuffer size overflow")?;
        // The native driver reserves 32 MiB even for its two much smaller
        // pages. Map only their reported extent, never the whole reservation.
        let virtual_bytes = stride.checked_mul(var[3] as usize).ok_or("framebuffer size overflow")?;
        let mapped = (memory as usize).min(virtual_bytes);
        if mapped > 16 * 1024 * 1024 || end > mapped {
            return Err("visible framebuffer exceeds mapped memory".into());
        }
        Ok(Layout { start, stride, memory: mapped })
    }

    /// Expand the approved indexed PNG and composite its alpha over black.
    /// Center within the visible 480-square face, not the 640-row mode.
    pub fn image() -> Result<Vec<u8>, String> {
        let mut decoder =
            png::Decoder::new_with_limits(std::io::Cursor::new(ARTWORK), png::Limits { bytes: 512 * 1024 });
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(|_| "invalid boot PNG")?;
        if (reader.info().width, reader.info().height) != (LOGO_SIDE as u32, LOGO_SIDE as u32) {
            return Err("unexpected boot PNG dimensions".into());
        }
        let size = reader
            .output_buffer_size()
            .filter(|&size| size <= LOGO_SIDE * LOGO_SIDE * 4)
            .ok_or("boot PNG exceeds limit")?;
        let mut pixels = vec![0; size];
        let info = reader.next_frame(&mut pixels).map_err(|_| "invalid boot PNG frame")?;
        let channels = match info.color_type {
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            _ => return Err("unsupported boot PNG color type".into()),
        };
        if info.bit_depth != png::BitDepth::Eight || info.buffer_size() != LOGO_SIDE * LOGO_SIDE * channels {
            return Err("unexpected boot PNG layout".into());
        }
        let mut upright = vec![0; SIDE * SIDE * 3];
        let inset = (SIDE - LOGO_SIDE) / 2;
        for y in 0..LOGO_SIDE {
            for x in 0..LOGO_SIDE {
                let source = (y * LOGO_SIDE + x) * channels;
                let target = ((y + inset) * SIDE + x + inset) * 3;
                let alpha = if channels == 4 { pixels[source + 3] as u16 } else { 255 };
                for channel in 0..3 {
                    upright[target + channel] = ((pixels[source + channel] as u16 * alpha + 127) / 255) as u8;
                }
            }
        }
        Ok(rotated(&upright))
    }

    pub fn paint(memory: &mut [u8], layout: &Layout, pixels: &[u8]) -> Result<(), String> {
        if memory.len() != layout.memory || pixels.len() != SIDE * SIDE * 4 {
            return Err("framebuffer or image length changed".into());
        }
        for row in 0..SIDE {
            let start = layout.start + row * layout.stride;
            let target = memory.get_mut(start..start + SIDE * 4).ok_or("framebuffer row exceeds mapping")?;
            target.copy_from_slice(&pixels[row * SIDE * 4..(row + 1) * SIDE * 4]);
        }
        Ok(())
    }

    /// Gen 3's framebuffer rows run down the upright image's columns.
    fn rotated(upright: &[u8]) -> Vec<u8> {
        let mut output = vec![0; SIDE * SIDE * 4];
        for row in 0..SIDE {
            for column in 0..SIDE {
                let source = ((SIDE - 1 - column) * SIDE + row) * 3;
                let at = (row * SIDE + column) * 4;
                output[at..at + 4].copy_from_slice(&[upright[source + 2], upright[source + 1], upright[source], 255]);
            }
        }
        output
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use sha2::{Digest, Sha256};

        fn mode() -> [u32; 40] {
            let mut var = [0; 40];
            var[..7].copy_from_slice(&[480, 640, 480, 1280, 0, 640, 32]);
            var[8..20].copy_from_slice(&[16, 8, 0, 8, 8, 0, 0, 8, 0, 24, 8, 0]);
            var
        }

        #[test]
        fn respects_current_page_stride_and_memory_boundary() {
            let display = layout(&mode(), 2048, 2048 * 1280, 0, 2).unwrap();
            assert_eq!(display.start, 640 * 2048);
            assert_eq!(display.stride, 2048);
            assert_eq!(display.memory, 2048 * 1280);
            let exact = 640 * 2048 + 479 * 2048 + 1920;
            assert!(layout(&mode(), 2048, exact, 0, 2).is_ok());
            assert!(layout(&mode(), 2048, exact - 1, 0, 2).is_err());
        }

        #[test]
        fn refuses_unrecognized_pixel_formats_and_invalid_offsets() {
            for (word, value) in [(0, 320), (3, 639), (4, 1), (5, 641), (6, 16), (7, 1), (8, 0), (10, 1), (20, 1)] {
                let mut var = mode();
                var[word] = value;
                assert!(layout(&var, 1920, 1920 * 1280, 0, 2).is_err(), "word {word}");
            }
            assert!(layout(&mode(), 1919, 1920 * 1280, 0, 2).is_err());
            assert!(layout(&mode(), 1920, 1920 * 1280, 1, 2).is_err());
            assert!(layout(&mode(), 1920, 1920 * 1280, 0, 3).is_err());
        }

        #[test]
        fn native_32_mib_reservation_maps_only_the_two_reported_pages() {
            let display = layout(&mode(), 1920, 32 * 1024 * 1024, 0, 2).unwrap();
            assert_eq!(display.memory, 1920 * 1280);
            assert_eq!(display.start, 1920 * 640);
            assert!(display.memory < 32 * 1024 * 1024);
            let mut memory = vec![91; display.memory];
            paint(&mut memory, &display, &image().unwrap()).unwrap();
            assert!(memory[..display.start].iter().all(|&byte| byte == 91));
        }

        #[test]
        fn paints_only_visible_pixels_preserving_other_pages_and_row_padding() {
            let display = layout(&mode(), 2048, 2048 * 1280, 0, 2).unwrap();
            let mut memory = vec![91; display.memory];
            let pixels = vec![17; SIDE * SIDE * 4];
            paint(&mut memory, &display, &pixels).unwrap();
            assert!(memory[..display.start].iter().all(|&byte| byte == 91));
            for row in 0..SIDE {
                let start = display.start + row * display.stride;
                assert!(memory[start..start + SIDE * 4].iter().all(|&byte| byte == 17));
                assert!(memory[start + SIDE * 4..start + display.stride].iter().all(|&byte| byte == 91));
            }
            assert!(memory[display.start + SIDE * display.stride..].iter().all(|&byte| byte == 91));
            let before = memory.clone();
            assert!(paint(&mut memory, &display, &pixels[..pixels.len() - 1]).is_err());
            assert_eq!(memory, before);
        }

        #[test]
        fn rotates_asymmetric_pixels_and_encodes_bgrx() {
            let mut upright = vec![0; SIDE * SIDE * 3];
            upright[..3].copy_from_slice(&[11, 22, 33]);
            let bottom_right = (SIDE * SIDE - 1) * 3;
            upright[bottom_right..bottom_right + 3].copy_from_slice(&[44, 55, 66]);
            let frame = rotated(&upright);
            assert_eq!(&frame[(SIDE - 1) * 4..SIDE * 4], &[33, 22, 11, 255]);
            assert_eq!(&frame[(SIDE - 1) * SIDE * 4..(SIDE - 1) * SIDE * 4 + 4], &[66, 55, 44, 255]);
        }

        #[test]
        fn uses_approved_artwork_and_keeps_it_inside_the_centered_face() {
            let digest: String = Sha256::digest(ARTWORK).iter().map(|byte| format!("{byte:02x}")).collect();
            assert_eq!(digest, IMAGE_SHA256);
            let frame = image().unwrap();
            assert_eq!(frame.len(), SIDE * SIDE * 4);
            assert!(frame.chunks_exact(4).any(|pixel| pixel[..3] != [0, 0, 0]));
            let inset = (SIDE - LOGO_SIDE) / 2;
            for row in 0..SIDE {
                for column in 0..SIDE {
                    if !(inset..inset + LOGO_SIDE).contains(&row) || !(inset..inset + LOGO_SIDE).contains(&column) {
                        let at = (row * SIDE + column) * 4;
                        assert_eq!(&frame[at..at + 4], &[0, 0, 0, 255]);
                    }
                }
            }
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
pub fn run() -> Result<(), String> {
    linux::run()
}

#[cfg(not(all(target_os = "linux", target_arch = "arm")))]
pub fn run() -> Result<(), String> {
    Err("boot splash requires a Gen 3 thermostat".into())
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
mod linux {
    use super::frame;
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::path::Path;
    use std::time::Duration;

    const MARKER: &str = "/var/run/unfr0zen/boot-splash.done";
    const RECEIPT: &str = "/var/run/unfr0zen/boot-splash.status";

    /// Linux's UAPI uses unsigned long for the two physical addresses.
    #[repr(C)]
    #[derive(Default)]
    struct Fixed {
        id: [u8; 16],
        smem_start: libc::c_ulong,
        smem_len: u32,
        kind: u32,
        type_aux: u32,
        visual: u32,
        xpanstep: u16,
        ypanstep: u16,
        ywrapstep: u16,
        line_length: u32,
        mmio_start: libc::c_ulong,
        mmio_len: u32,
        accel: u32,
        capabilities: u16,
        reserved: [u16; 2],
    }

    fn receipt(status: &str, reason: &str) {
        let value = serde_json::json!({"status": status, "reason": reason,
            "image_sha256": frame::IMAGE_SHA256, "width": frame::LOGO_SIDE,
            "height": frame::LOGO_SIDE, "hold_ms": 750});
        let _ = std::fs::write(RECEIPT, value.to_string());
    }

    fn light() {
        let Ok(entries) = std::fs::read_dir("/sys/class/backlight") else { return };
        for entry in entries.flatten() {
            let directory = entry.path();
            let read = |name| std::fs::read_to_string(directory.join(name)).ok()?.trim().parse::<u32>().ok();
            if read("brightness") == Some(0) {
                if let Some(maximum) = read("max_brightness").filter(|&value| (1..=65535).contains(&value)) {
                    let _ = std::fs::write(directory.join("brightness"), ((maximum / 2).max(1)).to_string());
                }
            }
            let _ = std::fs::write(directory.join("bl_power"), "0\n");
        }
    }

    pub fn run() -> Result<(), String> {
        if crate::device::current().generation != 3 {
            return Err("boot splash requires a Gen 3 thermostat".into());
        }
        // rcS invokes this synchronously before starting nlclient. A manual
        // invocation during normal operation must never take its display.
        if !crate::pids("nlclient").is_empty() || Path::new(MARKER).exists() {
            return Ok(());
        }
        std::fs::create_dir_all("/var/run/unfr0zen").map_err(|e| e.to_string())?;
        let pixels = frame::image().inspect_err(|_| receipt("failed", "artwork_invalid"))?;
        let file = OpenOptions::new().read(true).write(true).open("/dev/fb0").map_err(|e| {
            receipt("failed", "framebuffer_io");
            e.to_string()
        })?;
        let mut fixed = Fixed::default();
        let mut var = [0u32; 40];
        // SAFETY: fixed and var have the Linux UAPI layouts for these queries.
        if unsafe {
            libc::ioctl(file.as_raw_fd(), 0x4602, &mut fixed) != 0
                || libc::ioctl(file.as_raw_fd(), 0x4600, var.as_mut_ptr()) != 0
        } {
            receipt("failed", "framebuffer_io");
            return Err("cannot query framebuffer".into());
        }
        let layout = frame::layout(&var, fixed.line_length, fixed.smem_len, fixed.kind, fixed.visual)
            .inspect_err(|_| receipt("failed", "unsupported_framebuffer"))?;
        if !crate::pids("nlclient").is_empty() {
            receipt("skipped", "native_running");
            return Ok(());
        }
        let mut marker = match OpenOptions::new().write(true).create_new(true).open(MARKER) {
            Ok(marker) => marker,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Ok(()),
            Err(error) => return Err(error.to_string()),
        };
        // SAFETY: map only the device-reported bounded framebuffer memory.
        let mapped = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                layout.memory,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if mapped == libc::MAP_FAILED {
            receipt("failed", "framebuffer_io");
            return Err("cannot map framebuffer".into());
        }
        // SAFETY: this mutable slice covers the bounded device mapping. rcS has
        // not started another userspace display owner; the slice ends before unmap.
        let painted = unsafe {
            frame::paint(std::slice::from_raw_parts_mut(mapped.cast::<u8>(), layout.memory), &layout, &pixels)
        };
        // SAFETY: unmap the same mapping; no references survive the copy above.
        unsafe { libc::munmap(mapped, layout.memory) };
        painted.inspect_err(|_| receipt("failed", "framebuffer_io"))?;
        // SAFETY: FBIOBLANK takes its blanking value as the scalar third argument.
        if unsafe { libc::ioctl(file.as_raw_fd(), 0x4611, 0) } != 0 {
            receipt("failed", "unblank_failed");
            return Err("cannot unblank framebuffer".into());
        }
        light();
        // rcS waits here, so no other renderer starts during this bounded hold.
        std::thread::sleep(Duration::from_millis(750));
        let _ = marker.write_all(b"framebuffer submitted\n");
        receipt("displayed", "finished");
        Ok(())
    }
}
