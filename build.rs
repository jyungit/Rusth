fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/rusth.rc");
    let version = env!("CARGO_PKG_VERSION");
    let fields = [
        format!("RUSTH_VERSION=\"{version}\""),
        format!("RUSTH_MAJOR={}", env!("CARGO_PKG_VERSION_MAJOR")),
        format!("RUSTH_MINOR={}", env!("CARGO_PKG_VERSION_MINOR")),
        format!("RUSTH_PATCH={}", env!("CARGO_PKG_VERSION_PATCH")),
    ];
    embed_resource::compile("assets/rusth.rc", fields)
        .manifest_required()
        .expect("failed to embed Rusth resources");
}
