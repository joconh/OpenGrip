use opengrip_core::{DbError, SshAuth, SshTunnelConfig};
use russh::client::{self, Config, Handle, Handler};
use russh::keys::{PrivateKeyWithHashAlg, PublicKey, load_secret_key};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

struct TunnelHandler {
    host: String,
    port: u16,
    known_hosts_path: Option<std::path::PathBuf>,
    key_error: Arc<std::sync::Mutex<Option<String>>>,
}

impl Handler for TunnelHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKey,
    ) -> Result<bool, Self::Error> {
        let check = match &self.known_hosts_path {
            Some(path) => russh::keys::known_hosts::check_known_hosts_path(
                &self.host,
                self.port,
                server_public_key,
                path,
            ),
            None => russh::keys::known_hosts::check_known_hosts(
                &self.host,
                self.port,
                server_public_key,
            ),
        };
        match check {
            Ok(true) => Ok(true),
            Ok(false) => {
                // Trust-on-first-use (TOFU): persist new host key to known_hosts.
                let learn = match &self.known_hosts_path {
                    Some(path) => russh::keys::known_hosts::learn_known_hosts_path(
                        &self.host,
                        self.port,
                        server_public_key,
                        path,
                    ),
                    None => russh::keys::known_hosts::learn_known_hosts(
                        &self.host,
                        self.port,
                        server_public_key,
                    ),
                };
                if let Err(err) = learn {
                    tracing::warn!(
                        "Failed to record SSH host key for {}:{}: {err}",
                        self.host,
                        self.port
                    );
                }
                Ok(true)
            }
            Err(russh::keys::Error::KeyChanged { line }) => {
                let msg = format!(
                    "SSH host key changed for {}:{} (known_hosts line {line}). Connection refused to protect against MITM.",
                    self.host, self.port
                );
                if let Ok(mut slot) = self.key_error.lock() {
                    *slot = Some(msg);
                }
                Ok(false)
            }
            Err(err) => {
                let msg = format!(
                    "SSH host key verification failed for {}:{}: {err}",
                    self.host, self.port
                );
                if let Ok(mut slot) = self.key_error.lock() {
                    *slot = Some(msg);
                }
                Ok(false)
            }
        }
    }
}

/// Active SSH local port-forwarding tunnel bound to `127.0.0.1:<local_port>`.
/// Dropping this handle cleanly terminates the listener and SSH session.
pub struct SshTunnel {
    local_port: u16,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl SshTunnel {
    pub async fn start(
        ssh: &SshTunnelConfig,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<Self, DbError> {
        Self::start_with_known_hosts(ssh, remote_host, remote_port, None).await
    }

    pub async fn start_with_known_hosts(
        ssh: &SshTunnelConfig,
        remote_host: &str,
        remote_port: u16,
        known_hosts_path: Option<std::path::PathBuf>,
    ) -> Result<Self, DbError> {
        Self::start_with_timeout(
            ssh,
            remote_host,
            remote_port,
            known_hosts_path,
            crate::CONNECT_TIMEOUT,
        )
        .await
    }

    pub(crate) async fn start_with_timeout(
        ssh: &SshTunnelConfig,
        remote_host: &str,
        remote_port: u16,
        known_hosts_path: Option<std::path::PathBuf>,
        timeout: std::time::Duration,
    ) -> Result<Self, DbError> {
        let cfg = Config {
            keepalive_interval: Some(std::time::Duration::from_secs(30)),
            ..Config::default()
        };

        let key_error = Arc::new(std::sync::Mutex::new(None));
        let handler = TunnelHandler {
            host: ssh.host.clone(),
            port: ssh.port,
            known_hosts_path,
            key_error: Arc::clone(&key_error),
        };

        let mut session = tokio::time::timeout(
            timeout,
            client::connect(Arc::new(cfg), (ssh.host.as_str(), ssh.port), handler),
        )
        .await
        .map_err(|_| {
            DbError::ConnectionFailed(format!(
                "SSH connect timed out after {:.1}s to {}:{}",
                timeout.as_secs_f64(),
                ssh.host,
                ssh.port
            ))
        })?
        .map_err(|e| {
            if let Some(msg) = key_error.lock().ok().and_then(|g| g.clone()) {
                DbError::ConnectionFailed(msg)
            } else {
                DbError::ConnectionFailed(format!("SSH connect failed: {e}"))
            }
        })?;

        tokio::time::timeout(timeout, authenticate_session(&mut session, ssh))
            .await
            .map_err(|_| {
                DbError::ConnectionFailed(format!(
                    "SSH authentication timed out after {:.1}s",
                    timeout.as_secs_f64()
                ))
            })??;

        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| DbError::ConnectionFailed(format!("SSH local bind failed: {e}")))?;
        let local_port = listener
            .local_addr()
            .map_err(|e| DbError::ConnectionFailed(e.to_string()))?
            .port();

        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
        let session = Arc::new(session);
        let target_host = remote_host.to_string();
        let target_port = u32::from(remote_port);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => {
                        let _ = session
                            .disconnect(russh::Disconnect::ByApplication, "OpenGrip closed tunnel", "en")
                            .await;
                        break;
                    }
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((mut local_stream, peer_addr)) => {
                                let session = Arc::clone(&session);
                                let host = target_host.clone();
                                tokio::spawn(async move {
                                    match session
                                        .channel_open_direct_tcpip(
                                            host,
                                            target_port,
                                            peer_addr.ip().to_string(),
                                            u32::from(peer_addr.port()),
                                        )
                                        .await
                                    {
                                        Ok(channel) => {
                                            let mut ssh_stream = channel.into_stream();
                                            let _ = tokio::io::copy_bidirectional(
                                                &mut local_stream,
                                                &mut ssh_stream,
                                            )
                                            .await;
                                        }
                                        Err(err) => {
                                            tracing::warn!("SSH direct-tcpip failed: {err}");
                                        }
                                    }
                                });
                            }
                            Err(err) => {
                                tracing::warn!("SSH tunnel accept error: {err}");
                                break;
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            local_port,
            shutdown_tx: Some(shutdown_tx),
        })
    }

    pub fn local_port(&self) -> u16 {
        self.local_port
    }
}

impl Drop for SshTunnel {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

async fn authenticate_session(
    session: &mut Handle<TunnelHandler>,
    ssh: &SshTunnelConfig,
) -> Result<(), DbError> {
    let user = ssh.username.as_str();
    match &ssh.auth {
        SshAuth::Password(password) => {
            let res = session
                .authenticate_password(user, password)
                .await
                .map_err(|e| DbError::ConnectionFailed(format!("SSH password auth failed: {e}")))?;
            if !res.success() {
                return Err(DbError::ConnectionFailed(
                    "SSH server rejected username/password".to_string(),
                ));
            }
            Ok(())
        }
        SshAuth::KeyFile { path, passphrase } => {
            let expanded = expand_tilde(path);
            let pass_opt = (!passphrase.is_empty()).then_some(passphrase.as_str());
            let key = load_secret_key(&expanded, pass_opt).map_err(|e| {
                DbError::ConnectionFailed(format!(
                    "Failed to load SSH key {}: {e}",
                    expanded.display()
                ))
            })?;
            let best_hash = session
                .best_supported_rsa_hash()
                .await
                .map_err(|e| {
                    DbError::ConnectionFailed(format!("SSH hash negotiation failed: {e}"))
                })?
                .flatten();
            let res = session
                .authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), best_hash))
                .await
                .map_err(|e| DbError::ConnectionFailed(format!("SSH key auth failed: {e}")))?;
            if !res.success() {
                return Err(DbError::ConnectionFailed(format!(
                    "SSH server rejected key {}",
                    expanded.display()
                )));
            }
            Ok(())
        }
        SshAuth::Agent => authenticate_via_agent(session, user).await,
    }
}

#[cfg(unix)]
async fn authenticate_via_agent(
    session: &mut Handle<TunnelHandler>,
    user: &str,
) -> Result<(), DbError> {
    let mut agent = russh::keys::agent::client::AgentClient::connect_env()
        .await
        .map_err(|e| DbError::ConnectionFailed(format!("Could not connect to ssh-agent: {e}")))?;
    let identities = agent
        .request_identities()
        .await
        .map_err(|e| DbError::ConnectionFailed(format!("ssh-agent identity list failed: {e}")))?;
    let best_hash = session
        .best_supported_rsa_hash()
        .await
        .map_err(|e| DbError::ConnectionFailed(format!("SSH hash negotiation failed: {e}")))?
        .flatten();

    for identity in identities {
        let russh::keys::agent::AgentIdentity::PublicKey { key, .. } = identity else {
            continue;
        };
        let hash_alg = match key.algorithm() {
            russh::keys::Algorithm::Rsa { .. } => best_hash,
            _ => None,
        };
        if let Ok(res) = session
            .authenticate_publickey_with(user, key, hash_alg, &mut agent)
            .await
            && res.success()
        {
            return Ok(());
        }
    }

    Err(DbError::ConnectionFailed(
        "SSH authentication failed: no ssh-agent identity was accepted".to_string(),
    ))
}

#[cfg(not(unix))]
async fn authenticate_via_agent(
    _session: &mut Handle<TunnelHandler>,
    _user: &str,
) -> Result<(), DbError> {
    Err(DbError::ConnectionFailed(
        "ssh-agent is only supported on Unix systems".to_string(),
    ))
}

fn expand_tilde(path: &std::path::Path) -> std::path::PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return std::path::PathBuf::from(home).join(rest);
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::Channel;
    use russh::keys::{PrivateKey, ssh_key};
    use russh::server::{self, Auth, Msg, Session};
    use std::path::Path;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    fn test_ed25519_key(seed: [u8; 32]) -> PrivateKey {
        let priv_key = ssh_key::private::Ed25519PrivateKey::from_bytes(&seed);
        let keypair = ssh_key::private::Ed25519Keypair::from(priv_key);
        PrivateKey::from(keypair)
    }

    #[test]
    fn expand_tilde_resolves_home_prefix_and_leaves_others() {
        assert_eq!(
            expand_tilde(Path::new("/abs/id_ed25519")),
            std::path::PathBuf::from("/abs/id_ed25519")
        );
        assert_eq!(
            expand_tilde(Path::new("rel/key")),
            std::path::PathBuf::from("rel/key")
        );
        if let Ok(home) = std::env::var("HOME") {
            assert_eq!(
                expand_tilde(Path::new("~/.ssh/id_ed25519")),
                std::path::PathBuf::from(home).join(".ssh/id_ed25519")
            );
        }
    }

    #[derive(Clone)]
    struct TestSshServer {
        expected_user: String,
        expected_password: String,
        authorized_key: PublicKey,
    }

    impl server::Server for TestSshServer {
        type Handler = TestSshHandler;

        fn new_client(&mut self, _peer: Option<std::net::SocketAddr>) -> Self::Handler {
            TestSshHandler {
                expected_user: self.expected_user.clone(),
                expected_password: self.expected_password.clone(),
                authorized_key: self.authorized_key.clone(),
            }
        }
    }

    struct TestSshHandler {
        expected_user: String,
        expected_password: String,
        authorized_key: PublicKey,
    }

    impl server::Handler for TestSshHandler {
        type Error = russh::Error;

        async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
            if user == self.expected_user && password == self.expected_password {
                Ok(Auth::Accept)
            } else {
                Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: false,
                })
            }
        }

        async fn auth_publickey(
            &mut self,
            user: &str,
            public_key: &PublicKey,
        ) -> Result<Auth, Self::Error> {
            if user == self.expected_user && public_key == &self.authorized_key {
                Ok(Auth::Accept)
            } else {
                Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: false,
                })
            }
        }

        async fn channel_open_direct_tcpip(
            &mut self,
            channel: Channel<Msg>,
            host_to_connect: &str,
            port_to_connect: u32,
            _originator_address: &str,
            _originator_port: u32,
            _session: &mut Session,
        ) -> Result<bool, Self::Error> {
            let target = format!("{host_to_connect}:{port_to_connect}");
            let Ok(mut upstream) = TcpStream::connect(&target).await else {
                return Ok(false);
            };
            tokio::spawn(async move {
                let mut stream = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
            });
            Ok(true)
        }
    }

    async fn spawn_echo_server() -> (u16, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    loop {
                        match stream.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if stream.write_all(&buf[..n]).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
        });
        (port, handle)
    }

    async fn spawn_ssh_server(authorized_key: PublicKey) -> (u16, tokio::task::JoinHandle<()>) {
        let host_key = test_ed25519_key([0x11; 32]);
        let mut cfg = server::Config::default();
        cfg.keys.push(host_key);
        let cfg = Arc::new(cfg);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut srv = TestSshServer {
            expected_user: "ops".into(),
            expected_password: "secret".into(),
            authorized_key,
        };
        let handle = tokio::spawn(async move {
            while let Ok((stream, addr)) = listener.accept().await {
                let handler = server::Server::new_client(&mut srv, Some(addr));
                let cfg = Arc::clone(&cfg);
                tokio::spawn(async move {
                    let _ = server::run_stream(cfg, stream, handler).await;
                });
            }
        });
        (port, handle)
    }

    #[tokio::test]
    async fn ssh_tunnel_password_keyfile_bidirectional_echo_and_drop_shutdown() {
        let client_key = test_ed25519_key([0x22; 32]);
        let pub_key = client_key.public_key().clone();
        let tmp = tempfile::tempdir().unwrap();
        let key_path = tmp.path().join("id_ed25519");
        let openssh_pem = client_key.to_openssh(ssh_key::LineEnding::LF).unwrap();
        std::fs::write(&key_path, openssh_pem.as_bytes()).unwrap();

        let (echo_port, echo_task) = spawn_echo_server().await;
        let (ssh_port, ssh_task) = spawn_ssh_server(pub_key).await;

        let known_hosts = tmp.path().join("known_hosts");

        // 1. Password auth rejected
        let bad_pw = SshTunnelConfig::password("127.0.0.1", ssh_port, "ops", "wrong");
        let err = SshTunnel::start_with_known_hosts(
            &bad_pw,
            "127.0.0.1",
            echo_port,
            Some(known_hosts.clone()),
        )
        .await
        .err()
        .unwrap();
        assert!(err.to_string().contains("rejected username/password"));

        // 2. Password auth accepted + bidirectional TCP echo + shutdown on Drop
        let good_pw = SshTunnelConfig::password("127.0.0.1", ssh_port, "ops", "secret");
        let tunnel = SshTunnel::start_with_known_hosts(
            &good_pw,
            "127.0.0.1",
            echo_port,
            Some(known_hosts.clone()),
        )
        .await
        .unwrap();
        assert!(known_hosts.exists());
        let local_port = tunnel.local_port();
        {
            let mut client = TcpStream::connect(("127.0.0.1", local_port)).await.unwrap();
            client.write_all(b"ping-over-ssh").await.unwrap();
            let mut buf = [0u8; 13];
            client.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"ping-over-ssh");
        }
        drop(tunnel);
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        assert!(TcpStream::connect(("127.0.0.1", local_port)).await.is_err());

        // 3. KeyFile auth accepted + bidirectional echo
        let key_cfg = SshTunnelConfig::key_file("127.0.0.1", ssh_port, "ops", &key_path, "");
        let key_tunnel = SshTunnel::start_with_known_hosts(
            &key_cfg,
            "127.0.0.1",
            echo_port,
            Some(known_hosts.clone()),
        )
        .await
        .unwrap();
        {
            let mut client = TcpStream::connect(("127.0.0.1", key_tunnel.local_port()))
                .await
                .unwrap();
            client.write_all(b"key-auth-ok").await.unwrap();
            let mut buf = [0u8; 11];
            client.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"key-auth-ok");
        }
        drop(key_tunnel);

        // 4. Missing key file returns ConnectionFailed
        let missing_key = SshTunnelConfig::key_file(
            "127.0.0.1",
            ssh_port,
            "ops",
            tmp.path().join("does_not_exist"),
            "",
        );
        let err = SshTunnel::start_with_known_hosts(
            &missing_key,
            "127.0.0.1",
            echo_port,
            Some(known_hosts.clone()),
        )
        .await
        .err()
        .unwrap();
        assert!(err.to_string().contains("Failed to load SSH key"));

        // 5. Changed host key is rejected (MITM protection)
        let mismatch_kh = tmp.path().join("known_hosts_mismatch");
        let wrong_host_key = test_ed25519_key([0x99; 32]).public_key().clone();
        russh::keys::known_hosts::learn_known_hosts_path(
            "127.0.0.1",
            ssh_port,
            &wrong_host_key,
            &mismatch_kh,
        )
        .unwrap();
        let err =
            SshTunnel::start_with_known_hosts(&good_pw, "127.0.0.1", echo_port, Some(mismatch_kh))
                .await
                .err()
                .unwrap();
        assert!(
            err.to_string().contains("host key changed"),
            "unexpected error: {err}"
        );

        echo_task.abort();
        ssh_task.abort();
    }

    #[tokio::test]
    async fn ssh_tunnel_times_out_on_silent_listener() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accept_task = tokio::spawn(async move {
            let Ok((sock, _)) = listener.accept().await else {
                return;
            };
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            drop(sock);
        });
        let ssh = SshTunnelConfig::password("127.0.0.1", port, "ops", "pw");
        let err = SshTunnel::start_with_timeout(
            &ssh,
            "127.0.0.1",
            5432,
            None,
            std::time::Duration::from_millis(120),
        )
        .await
        .err()
        .unwrap();
        assert!(
            err.to_string().contains("timed out"),
            "expected timeout error, got: {err}"
        );
        accept_task.abort();
    }
}
