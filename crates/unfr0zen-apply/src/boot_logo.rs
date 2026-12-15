//! Local access to the native gen 3 environment tools. This adapter cannot
//! select arbitrary devices, paths or variables and never writes raw flash.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use unfr0zen_core::boot_logo::{self, Access, Snapshot, ENV_SIZE};
use unfr0zen_core::{Error, Result};

fn failure(message: &str) -> Error {
    Error::Device(message.into())
}

fn number(text: &str) -> Option<u64> {
    // Native fw_env's configuration scanner uses %lx, including for fields
    // without a 0x prefix. Do not disagree with its geometry interpretation.
    u64::from_str_radix(text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")).unwrap_or(text), 16).ok()
}

fn devices(config: &str) -> Result<[&str; 2]> {
    let mut devices = Vec::new();
    for line in config.lines() {
        let fields: Vec<_> = line.split('#').next().unwrap_or("").split_whitespace().collect();
        if fields.is_empty() {
            continue;
        }
        if line.len() + 1 >= 128
            || !(3..=5).contains(&fields.len())
            || !matches!(fields[0], "/dev/mtd4" | "/dev/mtd5")
            || number(fields[1]) != Some(0)
            || number(fields[2]) != Some(ENV_SIZE as u64)
            || fields[3..].iter().any(|value| number(value).is_none_or(|value| value == 0))
        {
            return Err(failure("unexpected native boot environment configuration"));
        }
        devices.push(fields[0]);
    }
    if devices.len() != 2 || devices[0] == devices[1] {
        return Err(failure("expected two distinct native boot environment devices"));
    }
    Ok([devices[0], devices[1]])
}

fn mounted<'a>(table: &'a str, path: &Path) -> Option<(&'a str, &'a str)> {
    table.lines().rev().find_map(|line| {
        let fields: Vec<_> = line.split_whitespace().collect();
        (fields.len() >= 3 && Path::new(fields[1]) == path).then(|| (fields[0], fields[2]))
    })
}

pub struct Native {
    root: PathBuf,
    live: bool,
    mounted: Vec<PathBuf>,
    configuration: Option<String>,
}

impl Native {
    pub fn open(root: &Path, live: bool) -> Result<Self> {
        if !cfg!(all(target_os = "linux", target_arch = "arm"))
            || root != Path::new(if live { "/" } else { "/mnt" })
            || fs::canonicalize(root)? != root
        {
            return Err(failure("kernel logo configuration requires the native generation 3 root"));
        }
        let table = fs::read_to_string("/proc/mounts")?;
        if !matches!(mounted(&table, root), Some(("ubi0:root0" | "ubi0:root1", "ubifs"))) {
            return Err(failure("kernel logo root is not a mounted native root slot"));
        }
        let mut access = Self { root: root.into(), live, mounted: Vec::new(), configuration: None };
        for name in ["dev", "proc", "var", "var/lock", "etc", "sbin", "boot"] {
            if !fs::symlink_metadata(root.join(name))?.is_dir() {
                return Err(failure("unsafe native mount directory for kernel logo configuration"));
            }
        }
        if !live {
            access.mount_child("dev", "devtmpfs", "devtmpfs", Some("/dev"))?;
            access.mount_child("proc", "proc", "proc", None)?;
            // Old native fw_printenv locks /var/lock even for reads. Keep the
            // verified root read-only and use an owned, bounded RAM mount.
            let path = root.join("var/lock");
            match mounted(&fs::read_to_string("/proc/mounts")?, &path) {
                Some(("thaw-wifi-lock" | "thaw-boot-logo-lock", "tmpfs")) => {}
                Some(_) => return Err(failure("foreign native lock mount; kernel logo was not changed")),
                None => {
                    access.mount(&["-t", "tmpfs", "-o", "mode=1777,size=64k", "thaw-boot-logo-lock"], &path)?;
                }
            }
        }
        Ok(access)
    }

    fn mount_child(&mut self, child: &str, source: &str, kind: &str, bind: Option<&str>) -> Result<()> {
        let path = self.root.join(child);
        match mounted(&fs::read_to_string("/proc/mounts")?, &path) {
            Some((actual, actual_kind)) if actual == source && actual_kind == kind => Ok(()),
            Some(_) => Err(failure("foreign native device or process mount; kernel logo was not changed")),
            None => match bind {
                Some(source) => self.mount(&["--bind", source], &path),
                None => self.mount(&["-t", kind, source], &path),
            },
        }
    }

    fn mount(&mut self, arguments: &[&str], path: &Path) -> Result<()> {
        if !Command::new("mount")
            .args(arguments)
            .arg(path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?
            .success()
        {
            return Err(failure("cannot prepare native kernel logo access"));
        }
        self.mounted.push(path.into());
        Ok(())
    }

    fn command(&self, tool: &str) -> Command {
        if self.live {
            Command::new(tool)
        } else {
            let mut command = Command::new("chroot");
            command.arg(&self.root).arg(tool);
            command
        }
    }

    fn cleanup(&mut self) -> Result<()> {
        while let Some(path) = self.mounted.last() {
            if !Command::new("umount").arg(path).stdout(Stdio::null()).stderr(Stdio::null()).status()?.success() {
                return Err(failure("cannot release temporary kernel logo mount"));
            }
            self.mounted.pop();
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        self.cleanup()
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        if self.cleanup().is_err() {
            log::error!("Temporary native kernel logo mounts need inspection");
        }
    }
}

impl Access for Native {
    fn snapshot(&mut self) -> Result<Snapshot> {
        let config_path = self.root.join("etc/fw_env.config");
        if !fs::symlink_metadata(&config_path)?.is_file() {
            return Err(failure("native environment configuration is not a regular file"));
        }
        let config = fs::read_to_string(config_path)?;
        if self.configuration.as_ref().is_some_and(|before| before != &config) {
            return Err(failure("native environment configuration changed after preparation"));
        }
        let mut raw = Vec::new();
        for name in devices(&config)? {
            let (node, expected) = if name == "/dev/mtd4" { ("mtd4", "env0") } else { ("mtd5", "env1") };
            if fs::read_to_string(format!("/sys/class/mtd/{node}/name"))?.trim() != expected {
                return Err(failure("native environment device does not name its expected UBI volume"));
            }
            let path = self.root.join(name.trim_start_matches('/'));
            if !fs::symlink_metadata(&path)?.file_type().is_char_device() {
                return Err(failure("native environment device is not a character device"));
            }
            let mut data = vec![0; ENV_SIZE];
            File::open(path)?.read_exact(&mut data)?;
            raw.push(data);
        }
        let output = self.command("/sbin/fw_printenv").stderr(Stdio::null()).output()?;
        if !output.status.success() || output.stdout.len() > ENV_SIZE {
            return Err(failure("native boot environment could not be read"));
        }
        let values = boot_logo::parse_printenv(&output.stdout)?;
        boot_logo::verify_raw([&raw[0], &raw[1]], &values)?;
        let kernel = self.root.join("boot/kernel_fdt.itb");
        if !fs::symlink_metadata(&kernel)?.is_file() {
            return Err(failure("native signed kernel is not a regular file"));
        }
        let kernel_sha256 = unfr0zen_core::shell::sha256_hex_of(File::open(kernel)?)?;
        self.configuration = Some(config);
        Ok(Snapshot { values, kernel_sha256 })
    }

    fn write_scripts(&mut self, script: &[u8]) -> Result<()> {
        if self.configuration.as_deref() != Some(fs::read_to_string(self.root.join("etc/fw_env.config"))?.as_str()) {
            return Err(failure("native environment configuration changed before the batch write"));
        }
        let mut child = self
            .command("/sbin/fw_setenv")
            .args(["-s", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let written =
            child.stdin.take().ok_or_else(|| failure("native environment input unavailable"))?.write_all(script);
        let status = child.wait()?;
        if written.is_err() || !status.success() {
            return Err(failure("native environment batch was not confirmed"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_devices_require_the_reviewed_redundant_layout() {
        assert_eq!(devices("/dev/mtd4 0 0x10000\n/dev/mtd5 0 10000\n").unwrap(), ["/dev/mtd4", "/dev/mtd5"]);
        for invalid in [
            "/dev/mtd4 0 0x10000\n/dev/mtd4 0 0x10000\n",
            "/dev/mtd0 0 0x10000\n/dev/mtd5 0 0x10000\n",
            "/dev/mtd4 1 0x10000\n/dev/mtd5 0 0x10000\n",
            "/dev/mtd4 0 0x20000\n/dev/mtd5 0 0x10000\n",
        ] {
            assert!(devices(invalid).is_err());
        }
    }

    #[test]
    fn mount_checks_match_the_exact_target_instead_of_a_parent() {
        let table = "devtmpfs /dev devtmpfs rw 0 0\nproc /mnt/proc proc rw 0 0\n";
        assert_eq!(mounted(table, Path::new("/mnt/proc")), Some(("proc", "proc")));
        assert_eq!(mounted(table, Path::new("/mnt/dev")), None);
    }
}
