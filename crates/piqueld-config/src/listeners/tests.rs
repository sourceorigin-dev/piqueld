use super::*;

#[tokio::test]
async fn bind_conflict_is_fatal_and_releases_previous_listeners() {
    let occupied = TcpListener::bind("[::1]:0")
        .await
        .expect("the listener binds");
    let port = occupied
        .local_addr()
        .expect("the listener has an address")
        .port();
    let config = ServerConfig {
        listen_mode: ListenMode::Localhost,
        port,
        ..ServerConfig::default()
    };
    let error = config.bind_tcp().await.expect_err("the tcp bind fails");
    assert!(error.to_string().contains(&format!("[::1]:{port}")));
    TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .expect("the listener binds");
}
