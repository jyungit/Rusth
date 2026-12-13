#![allow(unused_imports, dead_code)]

include!("../tests/local_server.rs");

#[tokio::main]
async fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let root = std::env::var_os("RUSTH_TEST_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::current_dir()
                .unwrap()
                .join("target")
                .join("test-server-root")
        });
    let port = std::env::var("RUSTH_TEST_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(22222);
    start_server_on_port(root, port).await;
    println!("Rusth local test SSH/SFTP server listening on 127.0.0.1:{port}");
    println!("Username: tester");
    println!("Password: test-password");
    println!("This server accepts any SSH public key and is for local development only.");
    std::future::pending::<()>().await;
}
