fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/rusth.rc");
    let version = env!("CARGO_PKG_VERSION");
    println!("cargo:rerun-if-changed=CHANGELOG.md");
    // Match the package version, never the build date or a previous release.
    let heading = format!("## [{version}](");
    let date = include_str!("CHANGELOG.md")
        .lines()
        .find(|line| line.starts_with(&heading))
        .and_then(|line| line.rsplit_once(" · "))
        .map_or("", |(_, date)| date.trim());
    println!("cargo:rustc-env=RUSTH_RELEASE_DATE={date}");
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
