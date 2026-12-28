use super::{Res, Server, expand_with, wire};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    time::Duration,
};

pub fn check(server: &Server) -> Res<usize> {
    let program = value(&server.command)?;
    if program.is_empty() {
        return Err("程序不能为空".to_string());
    }
    #[cfg(windows)]
    {
        let lower = program.to_lowercase();
        if lower.ends_with(".cmd") || lower.ends_with(".bat") {
            return Err("不支持 .cmd 或 .bat".to_string());
        }
    }
    let mut cmd = Command::new(&program);
    for a in &server.args {
        cmd.arg(value(a)?);
    }
    for (k, v) in &server.env {
        cmd.env(k, value(v)?);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::piped());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|_| "无法启动本地服务".to_string())?;
    let input = child
        .stdin
        .take()
        .ok_or_else(|| "无法获取 stdin".to_string())?;
    let output = child
        .stdout
        .take()
        .ok_or_else(|| "无法获取 stdout".to_string())?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(exchange(input, output));
    });
    let result = rx.recv_timeout(Duration::from_secs(8));
    let _ = child.kill();
    let _ = child.wait();
    result.map_err(|_| "本地服务检测超时".to_string())?
}

fn value(raw: &str) -> Res<String> {
    expand_with(raw, |k| std::env::var(k).ok().filter(|v| !v.is_empty()))
}

fn exchange(mut input: ChildStdin, output: ChildStdout) -> Res<usize> {
    let mut reader = BufReader::new(output);
    wire::handshake(|message, id, _version| {
        serde_json::to_writer(&mut input, message).map_err(|_| "本地发送失败")?;
        input
            .write_all(b"\n")
            .and_then(|_| input.flush())
            .map_err(|_| "本地发送失败")?;
        let Some(id) = id else {
            return Ok(None);
        };
        for _ in 0..64 {
            let mut line = Vec::new();
            let n = Read::by_ref(&mut reader)
                .take(1024 * 1024 + 1)
                .read_until(b'\n', &mut line)
                .map_err(|_| "读取失败")?;
            if n == 0 || n > 1024 * 1024 || line.last() != Some(&b'\n') {
                return Err("协议错误".into());
            }
            let value: serde_json::Value = serde_json::from_slice(&line).map_err(|_| "解析失败")?;
            if value.get("id").and_then(|v| v.as_i64()) == Some(id) {
                return Ok(Some(value));
            }
            if value.get("method").is_none() {
                return Err("协议错误".into());
            }
        }
        Err("超时".into())
    })
}
