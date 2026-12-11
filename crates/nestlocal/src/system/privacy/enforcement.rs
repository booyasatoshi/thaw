//! Kernel support is distinct from effective firewall rules and router policy.
//! Read only the running kernel's bounded configuration; never load modules or
//! invoke firewall tools, which can change state even when listing rules.

use std::io::Read;
use std::path::Path;

use serde_json::{json, Value};

const COMPRESSED_BYTES: usize = 256 * 1024;
const CONFIG_BYTES: usize = 512 * 1024;

fn option(text: &str, name: &str) -> &'static str {
    let enabled = format!("{name}=y");
    let module = format!("{name}=m");
    let disabled = format!("# {name} is not set");
    let mut values = text.lines().filter_map(|line| {
        if line == enabled {
            Some("enabled")
        } else if line == module {
            Some("module")
        } else if line == disabled {
            Some("disabled")
        } else {
            None
        }
    });
    match (values.next(), values.next()) {
        (Some(value), None) => value,
        _ => "unknown",
    }
}

pub(super) fn collect() -> Value {
    let read = || -> Result<(&'static str, &'static str), &'static str> {
        let bytes = super::configuration::bounded_file(Path::new("/proc/config.gz"), COMPRESSED_BYTES)?;
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_slice())
            .take(CONFIG_BYTES as u64 + 1)
            .read_to_end(&mut decoded)
            .map_err(|_| "malformed")?;
        if decoded.len() > CONFIG_BYTES {
            return Err("too_large");
        }
        let text = String::from_utf8(decoded).map_err(|_| "malformed")?;
        let netfilter = option(&text, "CONFIG_NETFILTER");
        let ipv6 = option(&text, "CONFIG_IPV6");
        Ok((netfilter, ipv6))
    };
    let (status, netfilter, ipv6) = match read() {
        Ok((netfilter, ipv6)) => ("checked", netfilter, ipv6),
        Err(status) => (status, "unknown", "unknown"),
    };
    json!({
        "status":"not_measured",
        "device_rules":if netfilter == "disabled" {"unsupported"} else {"not_checked"},
        "device_rules_reason":match netfilter {
            "disabled" => "kernel_netfilter_disabled",
            "enabled" | "module" => "rules_not_inspected",
            _ => "kernel_support_unknown",
        },
        "router_policy":"not_checked","router_policy_reason":"not_visible_from_device",
        "kernel":{
            "source":"linux_kernel_config","status":status,
            "netfilter":netfilter,"ipv6":ipv6,"sampling":"once_per_monitor",
        },
    })
}
