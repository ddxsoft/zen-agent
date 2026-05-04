pub const PROTO_BOUNDARY_PHASE: &str = "p3-m3-background-jobs";

pub mod control {
    tonic::include_proto!("zenagent.control.v1");
}

pub const FILE_DESCRIPTOR_SET: &[u8] =
    tonic::include_file_descriptor_set!("zen_agent_control_plane");
