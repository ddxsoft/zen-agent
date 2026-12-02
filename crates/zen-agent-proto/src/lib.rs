mod skill_codes;

pub const PROTO_BOUNDARY_PHASE: &str = "p5-m1-extension-ingress";

pub mod control {
    tonic::include_proto!("zenagent.control.v1");
}

pub const FILE_DESCRIPTOR_SET: &[u8] =
    tonic::include_file_descriptor_set!("zen_agent_control_plane");
