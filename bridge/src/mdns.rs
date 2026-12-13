use mdns_sd::{ServiceDaemon, ServiceInfo};
use thiserror::Error;
use tracing::{info, warn};

pub const SERVICE_TYPE: &str = "_m5ptt._tcp.local.";
pub const INSTANCE_NAME: &str = "ptt-bridge";

#[derive(Debug, Error)]
pub enum MdnsError {
    #[error("mDNS error: {0}")]
    Daemon(#[from] mdns_sd::Error),
}

pub struct MdnsAdvertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

impl MdnsAdvertiser {
    pub fn start(port: u16) -> Result<Self, MdnsError> {
        let daemon = ServiceDaemon::new()?;
        let hostname = format!("{INSTANCE_NAME}.local.");
        let properties = [("v", "1")];
        let info = ServiceInfo::new(
            SERVICE_TYPE,
            INSTANCE_NAME,
            &hostname,
            "",
            port,
            &properties[..],
        )?
        .enable_addr_auto();

        let fullname = info.get_fullname().to_string();
        daemon.register(info)?;
        info!("Advertising mDNS service {fullname} on port {port}");

        Ok(Self { daemon, fullname })
    }

    pub fn shutdown(self) {
        if let Err(err) = self.daemon.unregister(&self.fullname) {
            warn!("failed to unregister mDNS service {}: {err}", self.fullname);
        }
        let _ = self.daemon.shutdown();
    }
}
