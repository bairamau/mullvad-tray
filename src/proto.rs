#[allow(clippy::all, dead_code)]
pub mod management_interface {
    // tonic-prost-build prefixes prost primitive wrapper mappings with `super::` inside client mods.
    #[allow(unused_imports)]
    use std::primitive::{bool, i32, u32};
    tonic::include_proto!("mullvad_daemon.management_interface");
}
