use std::sync::Arc;
use std::time::Duration;

pub fn internet_agent(connect: Duration, read: Duration) -> ureq::Agent {
    builder(connect, read, true).build()
}

pub fn no_redirect_agent(connect: Duration, read: Duration) -> ureq::Agent {
    builder(connect, read, true).redirects(0).build()
}

fn builder(connect: Duration, read: Duration, env_proxy: bool) -> ureq::AgentBuilder {
    let mut builder = ureq::AgentBuilder::new()
        .timeout_connect(connect)
        .timeout_read(read)
        .try_proxy_from_env(env_proxy);
    match native_tls::TlsConnector::new() {
        Ok(tls) => builder = builder.tls_connector(Arc::new(tls)),
        Err(e) => eprintln!("katydid-sidecar: TLS unavailable, HTTPS downloads will fail: {e}"),
    }
    builder
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn https_requests_reach_the_tls_handshake() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0u8; 5];
                let _ = s.read(&mut buf);
                buf
            } else {
                [0u8; 5]
            }
        });
        let agent = builder(Duration::from_secs(2), Duration::from_secs(2), false).build();
        let err = agent
            .get(&format!("https://127.0.0.1:{port}/x"))
            .call()
            .expect_err("plain TCP is not a TLS server");
        let msg = err.to_string();
        assert!(!msg.contains("no TLS backend"), "{msg}");
        let first = server.join().unwrap();
        assert_eq!(first[0], 0x16, "the client must send a TLS ClientHello");
    }

    #[test]
    #[ignore]
    fn downloads_over_real_https() {
        let agent = internet_agent(Duration::from_secs(10), Duration::from_secs(20));
        let resp = agent
            .get("https://raw.githubusercontent.com/RRimoe/Katydid/main/VERSION")
            .call()
            .unwrap();
        assert_eq!(resp.status(), 200);
    }
}
