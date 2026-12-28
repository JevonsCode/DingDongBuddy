use super::{Credential, Identity, srp};
use crate::wire::{Cipher, MAX_FRAME_BYTES};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    net::{Shutdown, TcpStream},
    time::Duration,
};
pub(super) const DIRECTED: &str = "dingdong-lan-directed-v1";
pub(super) struct Wire(pub BufReader<TcpStream>);
impl Wire {
    pub(super) fn new(stream: TcpStream) -> Result<Self> {
        // Winsock inherits FIONBIO from the polling listener. Proofs arrive in separate reads.
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(4)))?;
        stream.set_write_timeout(Some(Duration::from_secs(4)))?;
        Ok(Self(BufReader::new(stream)))
    }
    pub(super) fn read(&mut self) -> Result<Value> {
        let mut bytes = Vec::new();
        loop {
            let chunk = self.0.fill_buf()?;
            ensure!(!chunk.is_empty(), "电脑连接已关闭");
            let end = chunk.iter().position(|c| *c == b'\n');
            let n = end.unwrap_or(chunk.len());
            ensure!(bytes.len() + n <= MAX_FRAME_BYTES, "电脑消息过大");
            bytes.extend_from_slice(&chunk[..n]);
            self.0.consume(n + usize::from(end.is_some()));
            if end.is_some() {
                break;
            }
        }
        let msg: Value = serde_json::from_slice(&bytes)?;
        ensure!(msg.is_object(), "电脑消息格式无效");
        Ok(msg)
    }
    pub(super) fn write(&mut self, v: &Value) -> Result<()> {
        write(self.0.get_mut(), v)
    }
    pub(super) fn proof(&mut self, cipher: &Cipher) -> Result<Value> {
        cipher.open(self.read()?["proof"].as_str().context("电脑认证消息无效")?)
    }
    pub(super) fn prove(&mut self, cipher: &Cipher, data: Value) -> Result<()> {
        self.write(&json!({"proof":cipher.seal(&data)?}))
    }
}
pub(super) fn write(stream: &mut TcpStream, value: &Value) -> Result<()> {
    let mut frame = serde_json::to_vec(value)?;
    ensure!(frame.len() <= MAX_FRAME_BYTES, "电脑消息过大");
    frame.push(b'\n');
    stream.write_all(&frame)?;
    Ok(())
}
pub(super) fn pair_client(w: &mut Wire, me: &Identity, id: &str, code: &str) -> Result<Credential> {
    let client = srp::Client::new()?;
    w.write(&json!({"type":"pair","a":client.public()}))?;
    let auth = w.read()?;
    let key = client.finish(
        auth["b"].as_str().context("配对挑战无效")?,
        auth["salt"].as_str().context("配对挑战无效")?,
        code,
    )?;
    w.prove(&key, json!({"type":"pair-client","hostId":id,"device":me}))?;
    let proof = w.proof(&key)?;
    ensure!(proof["type"] == "pair-host", "配对验证失败");
    let peer = Identity::from(&proof["device"], &me.id)?;
    ensure!(peer.id == id, "配对电脑的身份已变化");
    Credential::from_proof(peer, &proof, false)
}
pub(super) fn pair_host(
    w: &mut Wire,
    me: &Identity,
    request: &Value,
    code: &str,
) -> Result<(Credential, Cipher)> {
    let (salt, public, key) = srp::server(request["a"].as_str().context("配对挑战无效")?, code)?;
    w.write(&json!({"salt":salt,"b":public}))?;
    let proof = w.proof(&key)?;
    ensure!(
        proof["type"] == "pair-client" && proof["hostId"] == me.id,
        "配对验证失败"
    );
    Ok((
        Credential {
            peer: Identity::from(&proof["device"], &me.id)?,
            room: srp::token::<18>()?,
            secret: srp::token::<32>()?,
            host: true,
        },
        key,
    ))
}
pub(super) fn connect_peer(w: &mut Wire, me: &Identity, cred: &Credential) -> Result<String> {
    let key = Cipher::new(&cred.secret)?;
    let client = srp::token::<32>()?;
    w.write(&json!({"type":"connect","room":cred.room,"id":me.id,"nonce":client}))?;
    let proof = w.proof(&key)?;
    ensure!(
        proof["type"] == "host-proof"
            && proof["clientNonce"] == client
            && proof["hostId"] == cred.peer.id,
        "电脑认证失败"
    );
    let nonce = super::bounded(&proof["nonce"], 64)?.to_owned();
    w.prove(
        &key,
        json!({"type":"peer-proof","nonce":nonce,"clientNonce":client,"id":me.id}),
    )?;
    let ready = w.proof(&key)?;
    ensure!(
        ready["type"] == "ready" && ready["nonce"] == nonce,
        "电脑认证失败"
    );
    Ok(nonce)
}
pub(super) fn accept_peer(
    w: &mut Wire,
    me: &Identity,
    cred: &Credential,
    request: &Value,
) -> Result<String> {
    let key = Cipher::new(&cred.secret)?;
    let nonce = srp::token::<32>()?;
    let client = super::bounded(&request["nonce"], 64)?;
    w.prove(
        &key,
        json!({"type":"host-proof","nonce":nonce,"clientNonce":client,"hostId":me.id}),
    )?;
    let reply = w.proof(&key)?;
    ensure!(
        reply["type"] == "peer-proof"
            && reply["nonce"] == nonce
            && reply["clientNonce"] == client
            && reply["id"] == cred.peer.id,
        "电脑认证失败"
    );
    w.prove(&key, json!({"type":"ready","nonce":nonce}))?;
    Ok(nonce)
}
pub struct Writer {
    stream: TcpStream,
    cipher: Cipher,
    local: String,
    nonce: String,
    sequence: u64,
}
impl Writer {
    pub(super) fn new(w: &Wire, cred: &Credential, me: &Identity, nonce: String) -> Result<Self> {
        Ok(Self {
            stream: w.0.get_ref().try_clone()?,
            cipher: Cipher::new(&cred.secret)?,
            local: me.id.clone(),
            nonce,
            sequence: 0,
        })
    }
    pub fn send(&mut self, body: &Value) -> Result<()> {
        let data = self.cipher.seal(
            &json!({"nonce":self.nonce,"sequence":self.sequence,"from":self.local,"message":body}),
        )?;
        write(&mut self.stream, &json!({"data":data}))?;
        self.sequence += 1;
        Ok(())
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}
