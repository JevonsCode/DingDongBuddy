use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{ChildStdin, ChildStdout, Command, Stdio},
    time::Duration,
};

pub(crate) struct Connection<R: Read, W: Write> {
    read: BufReader<R>,
    write: W,
    id: u64,
}
impl<R: Read, W: Write> Connection<R, W> {
    pub(crate) fn start(input: R, output: W, capabilities: Value) -> Result<Self> {
        let mut rpc = Self {
            read: BufReader::new(input),
            write: output,
            id: 0,
        };
        rpc.request("initialize",json!({"clientInfo":{"name":"dingdong","title":"DingDong","version":env!("CARGO_PKG_VERSION")},"capabilities":capabilities}))?;
        rpc.send(&json!({"method":"initialized","params":{}}))?;
        Ok(rpc)
    }
    fn send(&mut self, message: &Value) -> Result<()> {
        serde_json::to_writer(&mut self.write, message)?;
        self.write.write_all(b"\n")?;
        self.write.flush()?;
        Ok(())
    }
    pub(crate) fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let reply = self.exchange(method, params)?;
        Self::result(reply)
    }
    fn result(mut reply: Value) -> Result<Value> {
        ensure!(reply.get("error").is_none(), "客户端拒绝了该请求");
        reply
            .get_mut("result")
            .map(Value::take)
            .context("客户端未返回结果")
    }

    // A non-persisted job has a specific protocol response. Do not infer a
    // background job from a missing, malformed or otherwise unavailable reply.
    pub(super) fn inspect_thread(&mut self, id: &str) -> Result<Option<Value>> {
        let reply = self.exchange("thread/read", json!({"threadId":id,"includeTurns":false}))?;
        if reply["error"]["message"].as_str().is_some_and(|s| {
            s.trim().split_once(':').is_some_and(|(kind, value)| {
                kind.eq_ignore_ascii_case("thread not loaded") && value.trim() == id
            })
        }) {
            return Ok(None);
        }
        Self::result(reply).map(Some)
    }

    fn exchange(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        self.send(&json!({"id":self.id,"method":method,"params":params}))?;
        for _ in 0..64 {
            let mut line = Vec::new();
            (&mut self.read)
                .take(1_048_577)
                .read_until(b'\n', &mut line)?;
            ensure!(
                !line.is_empty() && line.len() <= 1_048_576 && line.last() == Some(&b'\n'),
                "客户端返回的数据不完整"
            );
            let reply: Value = serde_json::from_slice(&line).context("客户端协议无效")?;
            if reply["id"].as_u64() != Some(self.id) {
                continue;
            }
            return Ok(reply);
        }
        anyhow::bail!("未收到客户端确认")
    }
}

pub(crate) fn run<T: Send + 'static>(
    program: &Path,
    home: Option<&Path>,
    timeout: Duration,
    exchange: impl FnOnce(ChildStdout, ChildStdin) -> Result<T> + Send + 'static,
) -> Result<T> {
    let mut cmd = Command::new(program);
    if let Some(root) = home {
        cmd.current_dir(root);
    }
    cmd.args(["app-server", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().context("无法连接 Codex App Server")?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stdin = child.stdin.take().expect("piped stdin");
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(exchange(stdout, stdin));
    });
    let answer = rx.recv_timeout(timeout);
    let _ = child.kill();
    let _ = child.wait();
    answer.context("读取 Codex 信息超时")?
}
