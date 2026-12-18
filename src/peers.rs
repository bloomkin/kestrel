use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use tailscale::NodeInfo;
use ts_control::NodeStatus;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Host {
    pub os: String,
    pub os_version: String,
    pub distro: String,
    pub device_model: String,
    pub container: Option<bool>,
    pub desktop: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub stable_id: String,
    pub name: String,
    pub fqdn: Option<String>,
    pub ipv4: Ipv4Addr,
    pub ipv6: Ipv6Addr,
    pub online: Option<bool>,
    pub host: Host,
}

pub(crate) fn valid_label(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

// Restrict supplemental resolvers to actual tailnet zones, even if a map
// contains a malformed hostname or a non-Tailscale domain.
fn magic_name(name: &str, domain: Option<&str>) -> Option<String> {
    let domain = domain?.to_ascii_lowercase();
    let label = domain.strip_suffix(".ts.net")?;
    (valid_label(name) && valid_label(label))
        .then(|| format!("{}.{domain}", name.to_ascii_lowercase()))
}

impl Peer {
    pub fn addresses(&self) -> [IpAddr; 2] {
        [self.ipv4.into(), self.ipv6.into()]
    }

    pub fn from_node(node: &NodeInfo) -> Self {
        Self {
            stable_id: node.stable_id.0.clone(),
            name: node.hostname.clone(),
            fqdn: magic_name(&node.hostname, node.tailnet.as_deref()),
            ipv4: node.tailnet_address.ipv4.addr(),
            ipv6: node.tailnet_address.ipv6.addr(),
            host: Host {
                os: node.os.clone(),
                os_version: node.os_version.clone(),
                distro: node.distro.clone(),
                device_model: node.device_model.clone(),
                container: node.container,
                desktop: node.desktop,
            },
            online: match node.status {
                NodeStatus::Online => Some(true),
                NodeStatus::Offline(_) => Some(false),
                NodeStatus::Unknown => None,
            },
        }
    }
}
