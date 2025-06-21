

fn main() {
    tonic_build::configure()
        .build_server(true)
        .build_client(true)
        .compile_protos(&["proto/navka.proto"], &["proto"])
        .expect("prost build failed");
}
