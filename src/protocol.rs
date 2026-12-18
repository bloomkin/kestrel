use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};

pub const SOCKET: &str = "/var/run/kestreld.sock";

// Each connection carries one newline-delimited request and reply.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Request {
    Add { name: String, hostname: String },
    Poll { id: String },
    Cancel { id: String },
    Remove { name: String },
    Rename { name: String, new: String },
    Connect { name: String },
    Disconnect { name: String },
    Status,
    Devices { tailnet: Option<String> },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "result", content = "data", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Error(String),
    Pending { id: String, url: Option<String> },
    Status(Snapshot),
    Devices(Vec<Device>),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: String,
    pub offline: bool,
    pub routed: bool,
    pub tailnets: Vec<Tailnet>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Tailnet {
    pub host: Option<String>,
    pub ip: Option<Ipv4Addr>,
    pub name: String,
    pub status: String,
    pub devices: usize,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub tailnet: String,
    pub name: String,
    pub ipv4: IpAddr,
    pub ipv6: IpAddr,
    pub fqdn: Option<String>,
    pub online: Option<bool>,
    pub os: String,
    pub os_version: String,
    pub distro: String,
    pub device_model: String,
    pub container: Option<bool>,
    pub desktop: Option<bool>,
    pub routed: bool,
}
