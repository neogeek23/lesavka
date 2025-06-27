// common/build.rs

fn main() {
    tonic_build::configure()
        .build_server(true)
        .build_client(true)
        .compile_protos(&["proto/lesavka.proto"], &["proto"])
        .expect("prost build failed");
}
