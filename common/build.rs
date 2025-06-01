fn main() {
    tonic_build::compile_protos("proto/navka.proto").unwrap();
}
