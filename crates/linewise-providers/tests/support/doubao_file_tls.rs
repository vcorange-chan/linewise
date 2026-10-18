use super::*;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::{net::TcpListener, path::PathBuf, sync::Arc};

struct LocalAudio(PathBuf);
impl Drop for LocalAudio {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn rustls_file_upload_continues_without_per_packet_server_responses() {
    let directory =
        std::env::temp_dir().join(format!("omp-doubao-tls-pacing-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let _audio = LocalAudio(directory.clone());
    let path = directory.join("synthetic.wav");
    let pcm = vec![17u8; 6400 * 4];
    let mut wave = b"RIFF".to_vec();
    wave.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    wave.extend_from_slice(b"WAVEfmt ");
    wave.extend_from_slice(&16u32.to_le_bytes());
    wave.extend_from_slice(&1u16.to_le_bytes());
    wave.extend_from_slice(&1u16.to_le_bytes());
    wave.extend_from_slice(&16000u32.to_le_bytes());
    wave.extend_from_slice(&32000u32.to_le_bytes());
    wave.extend_from_slice(&2u16.to_le_bytes());
    wave.extend_from_slice(&16u16.to_le_bytes());
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    wave.extend_from_slice(&pcm);
    std::fs::write(&path, &wave).unwrap();
    let input = AudioRequest {
        operation: "transcribe_audio".into(),
        audio_path: path.to_string_lossy().into_owned(),
        source_hash: linewise_core::cachekey::content_hash(&wave),
        language: "en-US".into(),
    };
    // These committed keys/certificates are public synthetic test material;
    // they are not loaded into any OS trust store or used by production.
    let server_config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![CertificateDer::from(
            include_bytes!("doubao-tls/server.der").to_vec(),
        )],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            include_bytes!("doubao-tls/server-key.der").to_vec(),
        )),
    )
    .unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(CertificateDer::from(
            include_bytes!("doubao-tls/ca.der").to_vec(),
        ))
        .unwrap();
    let client_config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "wss://{}/api/v3/sauc/bigmodel_async",
        listener.local_addr().unwrap()
    );
    let reply = frame(9, 2, true, br#"{"result":{"text":"synthetic result"}}"#);
    let expected_reply = reply.clone();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let connection = rustls::ServerConnection::new(Arc::new(server_config)).unwrap();
        let tls = rustls::StreamOwned::new(connection, stream);
        let mut socket = tungstenite::accept(tls).unwrap();
        assert!(matches!(socket.read().unwrap(), Message::Binary(_)));
        let mut flags = Vec::new();
        let mut data = Vec::new();
        let mut read_error = None;
        loop {
            match socket.read() {
                Ok(Message::Binary(packet)) => {
                    assert_eq!(&packet[..1], &[0x11]);
                    assert_eq!(packet[1] >> 4, 2);
                    flags.push(packet[1] & 15);
                    data.extend_from_slice(&packet[8..]);
                    if packet[1] & 2 != 0 {
                        socket.send(Message::Binary(reply.into())).unwrap();
                        break;
                    }
                    // No response is sent until the terminal audio packet.
                }
                other => {
                    read_error = Some(format!("{other:?}"));
                    break;
                }
            }
        }
        (flags, data, read_error)
    });
    let config = CloudAsrConfig {
        provider: CloudAsrKind::DoubaoStreamingFile,
        endpoint,
        model: "bigmodel".into(),
        credential_ref: "synthetic-local-only".into(),
        timeout_ms: 2000,
    };
    let result = send_file_using_connector(
        &config,
        Secret::new("synthetic-local-only".into()).unwrap(),
        &input,
        "local-rustls-pacing",
        Some(tungstenite::Connector::Rustls(Arc::new(client_config))),
    );
    let (flags, received, read_error) = server.join().unwrap();
    assert_eq!(
        flags,
        vec![0, 0, 0, 2],
        "server: {read_error:?}; client: {result:?}"
    );
    assert_eq!(received, pcm);
    assert!(read_error.is_none());
    assert_eq!(result.unwrap(), expected_reply);
}
