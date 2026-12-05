use opengrip_core::{DbError, SshAuth, SshTunnelConfig};
use russh::client::{self, Config, Handle, Handler};
use russh::keys::{PrivateKeyWithHashAlg, PublicKey, load_secret_key};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

struct TunnelHandler;

impl Handler for TunnelHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &PublicKey,
    ) -> Result<bool, Self::Error> {
        // TODO(v0.3): verify host keys against ~/.ssh/known_hosts with interactive TOFU prompt.
        Ok(true)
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
        let mut cfg = Config::default();
        cfg.keepalive_interval = Some(std::time::Duration::from_secs(30));

        let mut session =
            client::connect(Arc::new(cfg), (ssh.host.as_str(), ssh.port), TunnelHandler)
                .await
                .map_err(|e| DbError::ConnectionFailed(format!("SSH connect failed: {e}")))?;

        authenticate_session(&mut session, ssh).await?;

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
        {
            if res.success() {
                return Ok(());
            }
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
    if let Some(rest) = s.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return std::path::PathBuf::from(home).join(rest);
        }
    }
    path.to_path_buf()
}
