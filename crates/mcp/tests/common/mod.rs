//! Exercise the real child process. An unexpected stdout line, protocol error,
//! missing response or extra response after EOF fails the test.
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

pub fn meta() -> Value {
    json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28",
        "io.modelcontextprotocol/clientCapabilities":{}})
}

pub struct Client {
    child: Child,
    lines: Receiver<String>,
    seq: u64,
    pub modern: bool,
    pub progress: Vec<Value>,
}

impl Client {
    pub fn spawn(roots: &[&Path]) -> Self {
        Self::spawn_with(roots, |_| {})
    }

    pub fn spawn_with(roots: &[&Path], configure: impl FnOnce(&mut Command)) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rattle-mcp"));
        for root in roots {
            command.arg("--root").arg(root);
        }
        configure(&mut command);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("RAYON_NUM_THREADS", "2")
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            lines,
            seq: 0,
            modern: true,
            progress: vec![],
        }
    }

    pub fn send(&mut self, bytes: &[u8]) {
        let input = self.child.stdin.as_mut().unwrap();
        input.write_all(bytes).unwrap();
        input.write_all(b"\n").unwrap();
        input.flush().unwrap();
    }

    pub fn read(&mut self) -> Value {
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(30))
            .expect("Missing response");
        let reply: Value = serde_json::from_str(&line).expect("stdout must contain only JSON");
        let image = reply["result"]["content"][1]["type"] == "image";
        assert!(
            line.len() < if image { 768 * 1024 } else { 100 * 1024 },
            "Unexpectedly large frame of {} bytes",
            line.len()
        );
        assert_eq!(reply["jsonrpc"], "2.0");
        reply
    }

    pub fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.seq += 1;
        self.send(
            json!({"jsonrpc":"2.0","id":self.seq,"method":method,"params":params})
                .to_string()
                .as_bytes(),
        );
        loop {
            let frame = self.read();
            if frame["method"] == "notifications/progress" {
                assert!(frame.get("id").is_none());
                self.progress.push(frame["params"].clone());
            } else {
                assert_eq!(frame["id"], self.seq, "{frame}");
                return frame;
            }
        }
    }

    pub fn tool(&mut self, name: &str, args: Value, err: bool) -> Value {
        let mut params = json!({"name":name,"arguments":args});
        if self.modern {
            params["_meta"] = meta();
        }
        let reply = self.rpc("tools/call", params);
        assert!(reply.get("error").is_none(), "{reply}");
        let result = &reply["result"];
        assert_eq!(result["isError"], err, "{result}");
        assert_eq!(
            result["content"].as_array().unwrap().len(),
            if name == "view" && !err { 2 } else { 1 }
        );
        assert_eq!(result["content"][0]["type"], "text");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.len() <= 32 * 1024);
        let data: Value = serde_json::from_str(text).unwrap();
        assert_eq!(data, result["structuredContent"]);
        if self.modern {
            assert_eq!(result["resultType"], "complete");
        }
        data
    }

    pub fn ok(&mut self, name: &str, args: Value) -> Value {
        self.tool(name, args, false)
    }

    pub fn error(&mut self, name: &str, args: Value, code: &str) -> Value {
        let data = self.tool(name, args, true);
        let error = &data["error"];
        assert_eq!(error["code"], code, "{error}");
        assert!(error["hint"].is_string() && error["message"].is_string());
        error.clone()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.child.stdin.take();
        if thread::panicking() {
            let _ = self.child.kill();
            let _ = self.child.wait();
            return;
        }
        let status = self.child.wait().unwrap();
        let mut diagnostics = String::new();
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut diagnostics)
            .unwrap();
        assert!(status.success(), "{diagnostics}");
        assert!(!diagnostics.contains("panicked"), "{diagnostics}");
        assert!(self.lines.iter().next().is_none(), "Extra output on stdout");
    }
}
