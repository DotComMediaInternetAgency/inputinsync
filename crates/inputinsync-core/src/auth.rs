//! Mutual authentication for the KVM peer stream (`:7445`).
//!
//! Pairing gives both devices a shared random key. Every TCP connection that
//! sends anything other than `PAIR_HELLO` must first prove that it holds the
//! key, without sending it: `AUTH_HELLO` -> `AUTH_CHALLENGE` -> `AUTH_PROOF` ->
//! `AUTH_RESULT`. The traffic itself is not encrypted.

use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use inputinsync_protocol::WireMessage;
use rand::Rng;
use sha2::Sha256;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

const CLIENT_ROLE: &[u8] = b"inputinsync-client";
const SERVER_ROLE: &[u8] = b"inputinsync-server";

pub(crate) type Nonce = [u8; 32];

/// A new random 256-bit value, used for both nonces and pairing keys.
pub(crate) fn random_bytes() -> Nonce {
    rand::rng().random()
}

pub(crate) fn generate_key() -> String {
    random_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

fn mac_for(key: &str, role: &[u8], server_nonce: &Nonce, client_nonce: &Nonce) -> Hmac<Sha256> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts any key length");
    mac.update(role);
    mac.update(server_nonce);
    mac.update(client_nonce);
    mac
}

/// Whether `proof` shows that the connecting client holds `key`.
pub(crate) fn verify_client(
    key: &str,
    server_nonce: &Nonce,
    client_nonce: &Nonce,
    proof: &[u8; 32],
) -> bool {
    mac_for(key, CLIENT_ROLE, server_nonce, client_nonce)
        .verify_slice(proof)
        .is_ok()
}

/// The server's answer, proving that it holds the same key.
pub(crate) fn server_proof(key: &str, server_nonce: &Nonce, client_nonce: &Nonce) -> [u8; 32] {
    mac_for(key, SERVER_ROLE, server_nonce, client_nonce)
        .finalize()
        .into_bytes()
        .into()
}

pub(crate) async fn write_frame<W: AsyncWrite + Unpin>(
    stream: &mut W,
    msg: &WireMessage,
) -> Result<(), String> {
    let frame = msg.encode().map_err(|e| e.to_string())?;
    let len = (frame.len() as u32).to_le_bytes();
    stream.write_all(&len).await.map_err(|e| e.to_string())?;
    stream.write_all(&frame).await.map_err(|e| e.to_string())
}

/// Reads one length-prefixed frame of at most `max_len` bytes.
pub(crate) async fn read_frame<R: AsyncRead + Unpin>(
    stream: &mut R,
    max_len: usize,
) -> Result<WireMessage, String> {
    let mut len_buf = [0u8; 4];
    stream
        .read_exact(&mut len_buf)
        .await
        .map_err(|e| e.to_string())?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > max_len {
        return Err("invalid frame length".into());
    }
    let mut payload = vec![0u8; len];
    stream
        .read_exact(&mut payload)
        .await
        .map_err(|e| e.to_string())?;
    WireMessage::decode(&payload).map_err(|e| e.to_string())
}

/// The other device no longer accepts this pairing key.
pub(crate) const REJECTED: &str = "that device no longer recognises this one; connect again";

async fn handshake(stream: &mut TcpStream, key: &str) -> Result<(), String> {
    write_frame(stream, &WireMessage::AuthHello).await?;
    let WireMessage::AuthChallenge { nonce } = read_frame(stream, 64).await? else {
        return Err("peer does not support authentication; update InputInSync on it".into());
    };
    let client_nonce = random_bytes();
    let mac = mac_for(key, CLIENT_ROLE, &nonce, &client_nonce)
        .finalize()
        .into_bytes()
        .into();
    write_frame(
        stream,
        &WireMessage::AuthProof {
            nonce: client_nonce,
            mac,
        },
    )
    .await?;
    match read_frame(stream, 64).await? {
        WireMessage::AuthResult {
            accepted: true,
            mac,
        } if mac_for(key, SERVER_ROLE, &nonce, &client_nonce)
            .verify_slice(&mac)
            .is_ok() =>
        {
            Ok(())
        }
        _ => Err(REJECTED.into()),
    }
}

/// Opens a connection that is ready to carry control messages.
pub(crate) async fn connect(addr: &str, key: &str, timeout: Duration) -> Result<TcpStream, String> {
    tokio::time::timeout(timeout, async {
        let mut stream = TcpStream::connect(addr).await.map_err(|e| e.to_string())?;
        // Pointer messages are tiny and must not wait to be batched.
        stream.set_nodelay(true).map_err(|e| e.to_string())?;
        handshake(&mut stream, key).await?;
        Ok(stream)
    })
    .await
    .map_err(|_| "connection timed out".to_string())?
}
