//! Local configuration evidence, never an account or network-isolation check.
//! Only allowlisted fields leave these readers; file contents and parse errors
//! can contain credentials and must never be logged or serialized.

use std::fs::File;
use std::io::{self, Read};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{json, Value};

const SETTINGS_BYTES: usize = 512 * 1024;
const TEXT_BYTES: usize = 64 * 1024;
const OPTIONS_BYTES: usize = 128 * 1024;
const BINARY_BYTES: usize = 32 * 1024 * 1024;
const SCAN_CHUNK: usize = 64 * 1024;
const GOOGLE_CHECK: &[u8] = b"http://clients3.google.com/generate_204\0";
const CLOUDFLARE_CHECK: &[u8] = b"http://cp.cloudflare.com/generate_204\0";
const CLOUD_HOSTS: [&str; 7] = [
    "frontdoor.nest.com",
    "home.nest.com",
    "www.nest.com",
    "time.nest.com",
    "tvd.nest.com",
    "clients3.google.com",
    "embeddedassistant.googleapis.com",
];

struct Paths {
    settings: PathBuf,
    client: PathBuf,
    options: PathBuf,
    hosts: PathBuf,
    nlclient: PathBuf,
    connmand: PathBuf,
    ntpd: PathBuf,
    connman: PathBuf,
}

/// Keeps no MQTT credentials, certificate paths, account identifiers or raw
/// URLs. Native configuration is reread on each sample. Binary checks are a
/// bounded snapshot, explicitly dated and cached for this monitor's lifetime.
pub(super) struct Configuration {
    paths: Paths,
    origin: Value,
    listen: Value,
    destinations: Value,
    connectivity: OnceLock<Value>,
    firewall: OnceLock<Value>,
    boot_artwork: OnceLock<Value>,
}

impl Configuration {
    pub(super) fn new(config: &crate::flags::Config) -> Self {
        let broker = if config.mqtt_tls || !config.mqtt_ca.is_empty() {
            crate::mqtt::tls::tls_broker(&config.mqtt)
        } else {
            config.mqtt.clone()
        };
        let mut mqtt = configured_endpoint(&broker, "tcp", 1883);
        if config.mqtt.is_empty() {
            mqtt["status"] = "disabled".into();
            mqtt["destination"] = Value::Null;
            mqtt["tls"] = Value::Null;
        } else if !broker
            .split_once("://")
            .is_some_and(|(scheme, _)| matches!(scheme, "tcp" | "mqtt" | "ssl" | "tls" | "mqtts"))
        {
            mqtt["status"] = "malformed".into();
            mqtt["destination"] = Value::Null;
            mqtt["tls"] = Value::Null;
        } else {
            mqtt["tls"] = mqtt["destination"]["scheme"].as_str().map(|s| matches!(s, "ssl" | "tls" | "mqtts")).into();
        }
        let mut listen = configured_endpoint(&config.listen, "https", 443);
        listen["scope"] = "configured_listener".into();
        Self {
            paths: Paths {
                settings: config.settings.clone().into(),
                client: "/etc/nestlabs/client.config".into(),
                options: "/etc/unfr0zen/options.json".into(),
                hosts: "/etc/hosts".into(),
                nlclient: "/nestlabs/sbin/nlclient".into(),
                connmand: "/usr/sbin/connmand".into(),
                ntpd: "/etc/ntp.conf".into(),
                connman: "/etc/connman/main.conf".into(),
            },
            origin: configured_endpoint(&config.origin, "https", 443),
            listen,
            destinations: json!({
                "mqtt":mqtt,
                "ntp":configured_endpoint(&config.ntp_server,"ntp",123),
                "releases":configured_endpoint(&config.releases,"https",443),
            }),
            connectivity: OnceLock::new(),
            firewall: OnceLock::new(),
            boot_artwork: OnceLock::new(),
        }
    }

    pub(super) fn collect(&self) -> Value {
        let mut destinations = self.destinations.clone();
        destinations["stock_ntp"] = json!({
            "ntpd":stock_ntp(&self.paths.ntpd,false),
            "connman":stock_ntp(&self.paths.connman,true),
        });
        json!({
            "credentials":{
                "native_device_auth":credentials(&self.paths.settings),
                "account_association":"not_checked",
                "account_association_reason":"device_credentials_do_not_identify_account",
            },
            "native_routing":{
                "registration":registration(&self.paths.client),
                "daemon_origin":self.origin,
                "daemon_listen":self.listen,
            },
            "blocking":{
                "requested":requested_blocking(&self.paths.options),
                "hosts":hosts(&self.paths.hosts),
                "connectivity_checks":self.connectivity.get_or_init(||json!({
                    "nlclient":connectivity(&self.paths.nlclient,"/nestlabs/sbin/nlclient"),
                    "connmand":connectivity(&self.paths.connmand,"/usr/sbin/connmand"),
                })),
                "firewall":self.firewall.get_or_init(super::enforcement::collect),
            },
            "destinations":destinations,
            "boot_artwork":self.boot_artwork.get_or_init(super::boot_artwork::collect),
        })
    }
}

fn file_status(error: io::Error) -> &'static str {
    if error.kind() == io::ErrorKind::NotFound {
        "missing"
    } else {
        "unreadable"
    }
}

fn regular_file(path: &Path) -> Result<File, &'static str> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    // A replaced configuration path must not stall the monitor on a FIFO.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(file_status)?;
    if !file.metadata().map_err(file_status)?.is_file() {
        return Err("unreadable");
    }
    Ok(file)
}

pub(super) fn bounded_file(path: &Path, limit: usize) -> Result<Vec<u8>, &'static str> {
    let file = regular_file(path)?;
    let metadata = file.metadata().map_err(file_status)?;
    if metadata.len() > limit as u64 {
        return Err("too_large");
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(file_status)?;
    if bytes.len() > limit {
        Err("too_large")
    } else {
        Ok(bytes)
    }
}

fn text_file(path: &Path) -> Result<String, &'static str> {
    String::from_utf8(bounded_file(path, TEXT_BYTES)?).map_err(|_| "malformed")
}

fn xml_text(path: &Path, limit: usize) -> Result<String, &'static str> {
    let bytes = bounded_file(path, limit)?;
    // Stock settings use Latin-1 on some releases. No other legacy encoding
    // is inferred, since a failed decode must not become absent credentials.
    let prefix = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let latin1 = if prefix.starts_with(b"<?xml") && prefix.get(5).is_some_and(u8::is_ascii_whitespace) {
        let header = &prefix[..prefix.len().min(256)];
        let end = header.windows(2).position(|pair| pair == b"?>").ok_or("malformed")?;
        let header = std::str::from_utf8(&header[..end]).map_err(|_| "malformed")?;
        match header.split_once("encoding") {
            Some((_, rest)) => {
                let rest = rest.trim_start().strip_prefix('=').ok_or("malformed")?.trim_start();
                let quote = rest.chars().next().filter(|quote| matches!(quote, '\'' | '"')).ok_or("malformed")?;
                let encoding = rest[1..].split_once(quote).ok_or("malformed")?.0;
                match encoding.to_ascii_lowercase().as_str() {
                    "iso-8859-1" => true,
                    "utf-8" | "us-ascii" => false,
                    _ => return Err("malformed"),
                }
            }
            None => false,
        }
    } else {
        false
    };
    if latin1 {
        Ok(bytes.into_iter().map(char::from).collect())
    } else {
        String::from_utf8(bytes).map_err(|_| "malformed")
    }
}

fn xml(text: &str) -> Result<roxmltree::Document<'_>, &'static str> {
    roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: 16_384, ..Default::default() },
    )
    .map_err(|_| "malformed")
}

fn credentials(path: &Path) -> Value {
    let read = || -> Result<(&'static str, &'static str), &'static str> {
        let text = xml_text(path, SETTINGS_BYTES)?;
        let doc = xml(&text)?;
        if !doc.root_element().has_tag_name("settings") {
            return Err("malformed");
        }
        let mut present = [None, None];
        for node in doc.descendants().filter(|node| node.has_tag_name("s")) {
            let index = match node.attribute("key") {
                Some("assigned_cred_id") => 0,
                Some("assigned_cred_secret") => 1,
                _ => continue,
            };
            if present[index].is_some() {
                return Err("malformed");
            }
            present[index] = Some(!node.attribute("value").ok_or("malformed")?.is_empty());
        }
        let state = |present| if present == Some(true) { "present" } else { "absent" };
        Ok((state(present[0]), state(present[1])))
    };
    let (status, id, secret) = match read() {
        Ok((id, secret)) => ("checked", id, secret),
        Err(status) => (status, "unknown", "unknown"),
    };
    json!({"source":"native_settings","status":status,"assigned_cred_id":id,"assigned_cred_secret":secret})
}

fn registration(path: &Path) -> Value {
    let read = || -> Result<Value, &'static str> {
        let text = xml_text(path, TEXT_BYTES)?;
        let doc = xml(&text)?;
        let mut entries = doc
            .descendants()
            .filter(|node| node.has_tag_name("a") && node.attribute("key") == Some("cloudregisterurl"));
        let entry = entries.next().ok_or("missing")?;
        if entries.next().is_some() {
            return Err("malformed");
        }
        let destination =
            sanitize_endpoint(entry.attribute("value").ok_or("malformed")?, "https", 443).ok_or("malformed")?;
        if !matches!(destination["scheme"].as_str(), Some("http" | "https")) {
            return Err("malformed");
        }
        Ok(destination)
    };
    match read() {
        Ok(destination) => {
            let route =
                destination["host"].as_str().and_then(|host| host.parse::<IpAddr>().ok()).map_or("unknown", |ip| {
                    if ip.to_canonical().is_loopback() {
                        "loopback"
                    } else {
                        "non_loopback"
                    }
                });
            json!({"source":"native_client_config","status":"checked","destination":destination,"route":route})
        }
        Err(status) => json!({"source":"native_client_config","status":status,"destination":null,"route":"unknown"}),
    }
}

fn configured_endpoint(raw: &str, scheme: &str, port: u16) -> Value {
    let destination = sanitize_endpoint(raw, scheme, port);
    json!({
        "source":"daemon_configuration",
        "status":if raw.is_empty(){"disabled"}else if destination.is_some(){"checked"}else{"malformed"},
        "destination":destination,
    })
}

/// Retains only a validated scheme, host and port. Credentials and URL suffixes
/// are discarded before validation, and errors never carry the input string.
pub(super) fn sanitize_endpoint(raw: &str, default_scheme: &str, default_port: u16) -> Option<Value> {
    if raw.len() > 4096 || raw.bytes().any(|b| b.is_ascii_control()) {
        return None;
    }
    let raw = raw.trim();
    let (scheme, rest) = raw.split_once("://").unwrap_or((default_scheme, raw));
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https" | "tcp" | "mqtt" | "ssl" | "tls" | "mqtts" | "ntp") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let port = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        "ssl" | "tls" | "mqtts" => 8883,
        "mqtt" | "tcp" => 1883,
        "ntp" => 123,
        _ => default_port,
    };
    let port = if scheme == default_scheme { default_port } else { port };
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (host, suffix) = rest.split_once(']')?;
        let ip: std::net::Ipv6Addr = host.parse().ok()?;
        let port = if suffix.is_empty() { port } else { suffix.strip_prefix(':')?.parse::<u16>().ok()? };
        (ip.to_string(), port)
    } else if let Ok(ip) = authority.parse::<IpAddr>() {
        (ip.to_string(), port)
    } else {
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, port.parse::<u16>().ok()?),
            None => (authority, port),
        };
        let host = host.trim_end_matches('.');
        if host.is_empty()
            || host.len() > 253
            || !host.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && label.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                    && label.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
                    && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return None;
        }
        (host.to_ascii_lowercase(), port)
    };
    (port != 0).then(|| json!({"scheme":scheme,"host":host,"port":port}))
}

fn requested_blocking(path: &Path) -> Value {
    #[derive(Deserialize)]
    struct Options {
        block_cloud: bool,
    }
    let read = || -> Result<bool, &'static str> {
        let bytes = bounded_file(path, OPTIONS_BYTES)?;
        serde_json::from_slice::<Options>(&bytes).map(|options| options.block_cloud).map_err(|_| "malformed")
    };
    match read() {
        Ok(block_cloud) => json!({"source":"setup_record","status":"checked","block_cloud":block_cloud}),
        Err(status) => json!({"source":"setup_record","status":status,"block_cloud":null}),
    }
}

fn hosts(path: &Path) -> Value {
    #[derive(Default)]
    struct Entry {
        ipv4: bool,
        ipv6: bool,
        conflict: bool,
        malformed: bool,
    }
    let mut entries: [Entry; 7] = Default::default();
    let status = match text_file(path) {
        Ok(text) => {
            for line in text.lines() {
                let mut words = line.split('#').next().unwrap_or_default().split_ascii_whitespace();
                let address = words.next().unwrap_or_default().parse::<IpAddr>();
                for alias in words {
                    let Some(index) = CLOUD_HOSTS.iter().position(|host| alias.eq_ignore_ascii_case(host)) else {
                        continue;
                    };
                    let entry = &mut entries[index];
                    match address {
                        Ok(IpAddr::V4(ip)) if ip.is_unspecified() => entry.ipv4 = true,
                        Ok(IpAddr::V6(ip)) if ip.is_unspecified() => entry.ipv6 = true,
                        Ok(_) => entry.conflict = true,
                        Err(_) => entry.malformed = true,
                    }
                }
            }
            if entries.iter().any(|entry| entry.malformed) {
                "malformed"
            } else {
                "checked"
            }
        }
        Err(status) => status,
    };
    let checked = status == "checked";
    let rows: Vec<_> = CLOUD_HOSTS
        .iter()
        .zip(&entries)
        .map(|(host, entry)| {
            json!({
                "host":host,
                "ipv4_sink":checked.then_some(entry.ipv4),
                "ipv6_sink":checked.then_some(entry.ipv6),
                "conflict":checked.then_some(entry.conflict),
            })
        })
        .collect();
    json!({
        "source":"hosts_file","status":status,"scope":"seven_exact_vendor_names",
        "ipv4_complete":checked.then(||entries.iter().all(|e|e.ipv4&&!e.conflict)),
        "ipv6_complete":checked.then(||entries.iter().all(|e|e.ipv6&&!e.conflict)),
        "entries":rows,
    })
}

fn connectivity(path: &Path, source: &'static str) -> Value {
    let read = || -> Result<(bool, bool), &'static str> {
        let file = regular_file(path)?;
        let metadata = file.metadata().map_err(file_status)?;
        if metadata.len() > BINARY_BYTES as u64 {
            return Err("too_large");
        }
        scan_checks(file.take(BINARY_BYTES as u64 + 1), BINARY_BYTES)
    };
    let (status, google, cloudflare) = match read() {
        Ok((google, cloudflare)) => ("checked", Some(google), Some(cloudflare)),
        Err(status) => (status, None, None),
    };
    let checked_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|time| time.as_secs())
        .filter(|time| *time >= 1_577_836_800);
    json!({
        "source":source,"status":status,"checked_at":checked_at,"sampling":"once_per_monitor",
        "method":"recognized_nul_terminated_url_scan","google_url_present":google,"cloudflare_url_present":cloudflare,
    })
}

fn scan_checks(mut reader: impl Read, limit: usize) -> Result<(bool, bool), &'static str> {
    let overlap = GOOGLE_CHECK.len().max(CLOUDFLARE_CHECK.len()) - 1;
    let mut buffer = vec![0; SCAN_CHUNK + overlap];
    let (mut tail, mut total, mut google, mut cloudflare) = (0, 0, false, false);
    loop {
        let read = reader.read(&mut buffer[tail..]).map_err(file_status)?;
        if read == 0 {
            return Ok((google, cloudflare));
        }
        total += read;
        if total > limit {
            return Err("too_large");
        }
        let length = tail + read;
        let bytes = &buffer[..length];
        google |= bytes.windows(GOOGLE_CHECK.len()).any(|bytes| bytes == GOOGLE_CHECK);
        cloudflare |= bytes.windows(CLOUDFLARE_CHECK.len()).any(|bytes| bytes == CLOUDFLARE_CHECK);
        tail = length.min(overlap);
        buffer.copy_within(length - tail..length, 0);
    }
}

fn stock_ntp(path: &Path, connman: bool) -> Value {
    let read = || -> Result<Vec<Value>, &'static str> {
        let text = text_file(path)?;
        let mut destinations = Vec::new();
        let mut general = false;
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if connman && line.starts_with('[') {
                general = line == "[General]";
            }
            let servers: Vec<_> = if connman {
                match line.split_once('=') {
                    Some((key, servers)) if general && key.trim() == "FallbackTimeservers" => {
                        servers.split(',').map(str::trim).collect()
                    }
                    _ => continue,
                }
            } else {
                let mut words = line.split_whitespace();
                if !matches!(words.next(), Some("server" | "pool")) {
                    continue;
                }
                vec![words.next().ok_or("malformed")?]
            };
            for server in servers {
                if server.is_empty() {
                    continue;
                }
                if destinations.len() >= 16 {
                    return Err("too_large");
                }
                destinations.push(sanitize_endpoint(server, "ntp", 123).ok_or("malformed")?);
            }
        }
        Ok(destinations)
    };
    let source = if connman { "/etc/connman/main.conf" } else { "/etc/ntp.conf" };
    match read() {
        Ok(destinations) => json!({"source":source,"status":"checked","destinations":destinations}),
        Err(status) => json!({"source":source,"status":status,"destinations":null}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &tempfile::TempDir, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn endpoints_discard_secrets_and_reject_invalid_authorities() {
        let endpoint =
            sanitize_endpoint("https://account:secret@example.com:8443/private?token=secret#secret", "https", 443)
                .unwrap();
        assert_eq!(endpoint, json!({"scheme":"https","host":"example.com","port":8443}));
        assert_eq!(
            sanitize_endpoint("tls://[2001:db8::1]:8883/private", "tcp", 1883),
            Some(json!({"scheme":"tls","host":"2001:db8::1","port":8883}))
        );
        assert_eq!(sanitize_endpoint("::1", "ntp", 123), Some(json!({"scheme":"ntp","host":"::1","port":123})));
        for invalid in [
            "",
            "https://host:bad",
            "https://bad host/",
            "https://[::1]oops/",
            "file:///secret",
            "https://host:0",
            "https://host\nsecret",
        ] {
            assert_eq!(sanitize_endpoint(invalid, "https", 443), None, "{invalid:?}");
        }
    }

    #[test]
    fn credential_presence_never_serializes_values_or_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "settings",
            r#"<?xml version="1.0"?><settings><s key="assigned_cred_secret" value="SECRET_CANARY"/><s key="account_id" value="ACCOUNT_CANARY"/><s key="assigned_cred_id" value="AUTH_CANARY"/></settings>"#,
        );
        let value = credentials(&path);
        assert_eq!(value["status"], "checked");
        assert_eq!(value["assigned_cred_id"], "present");
        assert_eq!(value["assigned_cred_secret"], "present");
        assert!(!value.to_string().contains("CANARY"));
        std::fs::write(&path, r#"<settings><s key="assigned_cred_id" value=""/></settings>"#).unwrap();
        assert_eq!(credentials(&path)["assigned_cred_id"], "absent");
        assert_eq!(credentials(&path)["assigned_cred_secret"], "absent");
    }

    #[test]
    fn unavailable_and_ambiguous_credentials_remain_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing");
        assert_eq!(credentials(&path)["status"], "missing");
        assert_eq!(credentials(dir.path())["status"], "unreadable");
        for input in [
            r#"<settings><s key="assigned_cred_id" value="secret"/>"#,
            r#"<settings><s key="assigned_cred_id"/></settings>"#,
            r#"<settings><s key="assigned_cred_id" value="secret"/><s key="assigned_cred_id" value="other"/></settings>"#,
            r#"<other><s key="assigned_cred_id" value="secret"/></other>"#,
            r#"<!DOCTYPE settings [<!ENTITY secret "CANARY">]><settings/>"#,
        ] {
            std::fs::write(&path, input).unwrap();
            let value = credentials(&path);
            assert_eq!(value["status"], "malformed");
            assert_eq!(value["assigned_cred_id"], "unknown");
            assert_eq!(value["assigned_cred_secret"], "unknown");
        }
        std::fs::write(&path, b"<settings>\xff</settings>").unwrap();
        assert_eq!(credentials(&path)["status"], "malformed");
        let file = File::create(&path).unwrap();
        file.set_len(SETTINGS_BYTES as u64 + 1).unwrap();
        assert_eq!(credentials(&path)["status"], "too_large");
    }

    #[test]
    fn latin1_settings_and_native_registration_are_read_without_disclosing_urls() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes =
            b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><settings><s key=\"assigned_cred_id\" value=\"".to_vec();
        bytes.extend_from_slice(b"\xe9\"/></settings>");
        let path = write(&dir, "settings", bytes);
        assert_eq!(credentials(&path)["assigned_cred_id"], "present");
        let path = write(
            &dir,
            "client",
            r#"<config><a key="cloudregisterurl" value="https://auth:SECRET_CANARY@127.0.0.1/entry?key=SECRET_CANARY"/></config>"#,
        );
        let value = registration(&path);
        assert_eq!(value["route"], "loopback");
        assert_eq!(value["destination"]["host"], "127.0.0.1");
        assert!(!value.to_string().contains("CANARY"));
        std::fs::write(&path,r#"<config><a key="cloudregisterurl" value="https://127.0.0.1/entry"/><a key="cloudregisterurl" value="https://frontdoor.nest.com/entry"/></config>"#).unwrap();
        assert_eq!(registration(&path)["status"], "malformed");
    }

    #[test]
    fn hosts_require_both_families_exact_names_and_no_conflicting_mapping() {
        let dir = tempfile::tempdir().unwrap();
        let text: String = CLOUD_HOSTS.iter().map(|host| format!("0.0.0.0 {host}\n:: {host}\n")).collect();
        let path = write(&dir, "hosts", &text);
        assert_eq!(hosts(&path)["ipv4_complete"], true);
        assert_eq!(hosts(&path)["ipv6_complete"], true);
        std::fs::write(&path, format!("{text}203.0.113.9 frontdoor.nest.com # conflict outside marked section\n"))
            .unwrap();
        assert_eq!(hosts(&path)["ipv4_complete"], false);
        assert_eq!(hosts(&path)["ipv6_complete"], false);
        assert_eq!(hosts(&path)["entries"][0]["conflict"], true);
        std::fs::write(&path, "0.0.0.0 notfrontdoor.nest.com frontdoor.nest.com.example\n").unwrap();
        assert_eq!(hosts(&path)["entries"][0]["ipv4_sink"], false);
        let unicode: String = CLOUD_HOSTS.iter().map(|host| format!("0.0.0.0\u{a0}{host}\n::\u{a0}{host}\n")).collect();
        std::fs::write(&path, unicode).unwrap();
        assert_eq!(hosts(&path)["ipv4_complete"], false);
        assert_eq!(hosts(&path)["ipv6_complete"], false);
        std::fs::write(&path, "invalid frontdoor.nest.com\n").unwrap();
        assert_eq!(hosts(&path)["status"], "malformed");
        assert!(hosts(&path)["ipv4_complete"].is_null());
        assert!(hosts(&dir.path().join("missing"))["ipv6_complete"].is_null());
    }

    #[test]
    fn setup_request_is_separate_from_effective_policy_and_discards_other_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            &dir,
            "options",
            r#"{"block_cloud":true,"mqtt_password":"SECRET_CANARY","account_id":"ACCOUNT_CANARY"}"#,
        );
        let value = requested_blocking(&path);
        assert_eq!(value["block_cloud"], true);
        assert!(!value.to_string().contains("CANARY"));
        for text in [
            r#"{"block_cloud":"true"}"#,
            r#"{"block_cloud":true,"block_cloud":false}"#,
            r#"{"password":"secret"}"#,
            "{",
        ] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(requested_blocking(&path)["status"], "malformed");
            assert!(requested_blocking(&path)["block_cloud"].is_null());
        }
    }

    #[test]
    fn known_connectivity_strings_are_bounded_and_detected_across_chunks() {
        let mut bytes = vec![b'x'; SCAN_CHUNK - 8];
        bytes.extend_from_slice(GOOGLE_CHECK);
        bytes.extend_from_slice(CLOUDFLARE_CHECK);
        assert_eq!(scan_checks(bytes.as_slice(), BINARY_BYTES), Ok((true, true)));
        assert_eq!(
            scan_checks(&b"http://clients3.google.com/generate_204/SECRET_CANARY\0"[..], BINARY_BYTES),
            Ok((false, false))
        );
        assert_eq!(scan_checks(bytes.as_slice(), 4), Err("too_large"));
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, "native", CLOUDFLARE_CHECK);
        let value = connectivity(&path, "/usr/bin/nlclient");
        assert_eq!(value["google_url_present"], false);
        assert_eq!(value["cloudflare_url_present"], true);
        assert_eq!(value["sampling"], "once_per_monitor");
        assert!(connectivity(&dir.path().join("missing"), "/usr/bin/nlclient")["google_url_present"].is_null());
    }

    #[test]
    fn stock_time_sources_only_publish_sanitized_destinations() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(&dir, "ntp", "# server ignored\nserver time.lan iburst\npool 192.0.2.1\n");
        assert_eq!(stock_ntp(&path, false)["destinations"].as_array().unwrap().len(), 2);
        let path = write(
            &dir,
            "connman",
            "[Other]\nFallbackTimeservers=ignored.lan\n[General]\nFallbackTimeservers=time.lan,192.0.2.1\n",
        );
        assert_eq!(stock_ntp(&path, true)["destinations"].as_array().unwrap().len(), 2);
        std::fs::write(&path, "[General]\nFallbackTimeservers=bad server\n").unwrap();
        assert_eq!(stock_ntp(&path, true)["status"], "malformed");
    }

    #[test]
    fn complete_inventory_never_claims_account_or_firewall_verification() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::flags::parse(&[]).unwrap();
        config.settings = dir.path().join("SECRET_CANARY").to_string_lossy().into();
        config.origin = "https://user:SECRET_CANARY@127.0.0.1/private?token=SECRET_CANARY".into();
        config.mqtt = "tcp://mqtt.lan:8883".into();
        config.mqtt_tls = true;
        config.mqtt_user = "ACCOUNT_CANARY".into();
        config.mqtt_password_file = "SECRET_CANARY".into();
        let mut monitor = Configuration::new(&config);
        let missing = dir.path().join("missing");
        monitor.paths = Paths {
            settings: missing.clone(),
            client: missing.clone(),
            options: missing.clone(),
            hosts: missing.clone(),
            nlclient: missing.clone(),
            connmand: missing.clone(),
            ntpd: missing.clone(),
            connman: missing,
        };
        let value = monitor.collect();
        assert_eq!(value["credentials"]["account_association"], "not_checked");
        assert_eq!(value["blocking"]["firewall"]["status"], "not_measured");
        assert_eq!(value["destinations"]["mqtt"]["tls"], true);
        assert_eq!(value["destinations"]["mqtt"]["destination"]["scheme"], "ssl");
        assert!(!value.to_string().contains("CANARY"));
    }
}
