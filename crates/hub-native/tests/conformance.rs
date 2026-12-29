use hub_native::{Config, Server};

#[tokio::test(flavor = "multi_thread")]
async fn direct_hub_passes_the_shared_suite() {
    let dir = tempfile::tempdir().unwrap();
    // Passkeys are bound to the port as well, so it has to be known before binding.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let origin = format!("http://localhost:{port}");
    let server = Server::bind(Config {
        public_url: origin.clone(),
        listen: ([127, 0, 0, 1], port).into(),
        database: dir.path().join("hub.sqlite"),
        tls: None,
        behind_proxy: false,
        client_address_header: None,
    })
    .await
    .unwrap();
    let code = server.first_setup_code().await.unwrap().expect("a new hub has no owner");
    tokio::spawn(server.run(std::future::pending()));
    conformance::run(&origin, &code, conformance::Unread::Discarded).await;
}
