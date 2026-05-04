use std::net::{IpAddr, Ipv4Addr, SocketAddr};

pub fn default_bind_address() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50_051)
}

pub fn default_database_url() -> String {
    "sqlite://./.zen-agent/state.sqlite3".to_owned()
}
