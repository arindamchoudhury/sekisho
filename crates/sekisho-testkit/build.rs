//! Generates the OTLP trace receiver's types from `proto/`, a subset of
//! opentelemetry-proto v1.12.0 (see the files), for the mock's OTLP sink.
//!
//! `protox` compiles the protos in Rust, so no `protoc` is needed.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto");
    let descriptors = protox::compile(
        ["opentelemetry/proto/collector/trace/v1/trace_service.proto"],
        ["proto"],
    )?;
    tonic_prost_build::configure()
        .build_server(true)
        .build_client(false)
        .compile_fds(descriptors)?;
    Ok(())
}
