//! Host operating system, network and power integration.

pub(crate) mod arp;
pub(crate) mod boot_splash;
pub(crate) mod clock;
pub(crate) mod durable;
pub(crate) mod entropy;
pub(crate) mod hardware;
pub(crate) mod logger;
pub(crate) mod network;
pub(crate) mod power;
pub(crate) mod privacy;
pub(crate) mod state;
pub(crate) mod thread_sleep;
pub(crate) mod wake;
