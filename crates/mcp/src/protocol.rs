//! One bounded JSON-RPC frame per line. Only the dispatcher writes stdout.
//! The reader can receive cancellation even during a mesh build, export or wait.
use std::{
    collections::HashMap,
    io::{self, BufRead, Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
        Arc, Weak,
    },
    thread,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

use crate::{schema, studies::Server, Failure};

const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 2] = ["2025-11-25", "2025-06-18"];
const VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const INFO: &str = "io.modelcontextprotocol/clientInfo";
const INSTRUCTIONS: &str = "Use study_open to mesh a preset or a workspace file. Set solve:true for a quick run. Inspect faces before editing by ID. Pass expected_revision on edits and solves. Poll job until succeeded, then reuse job_id in results, probe or write. Use view for an optional PNG of a study face or job field. Save study_json before disconnecting. Units: mm, N, MPa. Positive pressure acts inward.";
pub const MAX_INPUT: usize = 1024 * 1024;
const MAX_TOOL_OUTPUT: usize = 32 * 1024;
const MAX_PNG: usize = 512 * 1024;

pub enum Output {
    Data(Value),
    Image { data: Value, png: Vec<u8> },
}

#[derive(Default)]
pub struct Call {
    cancelled: Arc<AtomicBool>,
    token: Option<Value>,
}

impl Call {
    pub fn cancel_flag(&self) -> &rattle_core::Cancel {
        &self.cancelled
    }

    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn check(&self) -> crate::Result<()> {
        if self.cancelled() {
            Err(Failure::new(
                "cancelled",
                "Request cancelled",
                "Inspect the current revision.",
            ))
        } else {
            Ok(())
        }
    }

    pub fn progress(&self, iteration: usize, residual: f64) {
        if let Some(token) = &self.token {
            if !self.cancelled() {
                let _ = send(
                    &json!({"jsonrpc":"2.0","method":"notifications/progress","params":{
                        "progressToken":token, "progress":iteration,
                        "message":format!("Iteration {iteration}, relative residual {residual:.3e}")
                    }}),
                );
            }
        }
    }
}

fn send(message: &Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, message)?;
    out.write_all(b"\n")?;
    out.flush()
}

type Rpc = std::result::Result<Value, Value>;

fn error(code: i32, message: &str) -> Value {
    json!({"code":code,"message":message})
}

fn invalid(message: &str) -> Value {
    error(-32602, message)
}

fn valid_id(id: &Value) -> bool {
    id.is_i64() || id.is_u64() || id.as_str().is_some_and(|s| s.len() <= 256)
}

fn read_requests(tx: SyncSender<(Rpc, Call)>) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut frame = Vec::new();
    let mut pending = HashMap::<String, Weak<AtomicBool>>::new();
    loop {
        frame.clear();
        let n = input
            .by_ref()
            .take(MAX_INPUT as u64 + 1)
            .read_until(b'\n', &mut frame)?;
        if n == 0 {
            return Ok(());
        }
        let request = if n > MAX_INPUT {
            if frame.last() != Some(&b'\n') {
                input.skip_until(b'\n')?;
            }
            Err(error(
                -32600,
                "Request exceeds 1 MiB. Send a smaller frame or open a study file.",
            ))
        } else {
            serde_json::from_slice::<Value>(&frame).map_err(|_| error(-32700, "Invalid JSON"))
        };
        let call = Call::default();
        if let Ok(ref req) = request {
            if req["jsonrpc"] == "2.0" && req["method"].is_string() && req.get("id").is_none() {
                if req["method"] == "notifications/cancelled" {
                    let key = req["params"]["requestId"].to_string();
                    if let Some(signal) = pending.get(&key).and_then(Weak::upgrade) {
                        signal.store(true, Ordering::Relaxed);
                    }
                }
                // Includes notifications/initialized. Notifications never execute tools.
                continue;
            }
            if valid_id(&req["id"]) {
                pending.retain(|_, signal| signal.strong_count() > 0);
                pending.insert(req["id"].to_string(), Arc::downgrade(&call.cancelled));
            }
        }
        if tx.send((request, call)).is_err() {
            return Ok(());
        }
    }
}

pub fn serve(mut server: Server) -> anyhow::Result<()> {
    let (tx, rx) = mpsc::sync_channel(16);
    let reader = thread::Builder::new()
        .name("mcp-stdin".into())
        .spawn(move || read_requests(tx))?;
    let mut legacy = false;
    for (request, mut call) in rx {
        if call.cancelled() {
            continue;
        }
        let mut id = Value::Null;
        let reply = request.and_then(|req| {
            if !valid_id(&req["id"]) || req["jsonrpc"] != "2.0" || !req["method"].is_string() {
                return Err(error(
                    -32600,
                    "Expected a JSON-RPC 2.0 request with a string or integer id",
                ));
            }
            id = req["id"].clone();
            dispatch(&mut server, &mut legacy, req, &mut call)
        });
        if !call.cancelled() {
            let frame = match reply {
                Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
                Err(error) => json!({"jsonrpc":"2.0","id":id,"error":error}),
            };
            send(&frame)?;
        }
    }
    reader
        .join()
        .map_err(|_| anyhow::anyhow!("stdin reader failed"))??;
    Ok(())
}

fn implementation(value: &Value) -> bool {
    value["name"].is_string() && value["version"].is_string()
}

fn dispatch(server: &mut Server, legacy: &mut bool, req: Value, call: &mut Call) -> Rpc {
    let method = req["method"].as_str().unwrap();
    let empty = json!({});
    let params = req.get("params").unwrap_or(&empty);
    if !params.is_object() || params.get("_meta").is_some_and(|m| !m.is_object()) {
        return Err(invalid("params and _meta must be objects"));
    }
    let meta = &params["_meta"];
    let server_info = json!({"name":"rattle-mcp","version":env!("CARGO_PKG_VERSION")});
    let capabilities = json!({"tools":{"listChanged":false}});
    if method == "initialize" {
        let version = params["protocolVersion"]
            .as_str()
            .ok_or_else(|| invalid("Missing protocolVersion"))?;
        if !params["capabilities"].is_object() || !implementation(&params["clientInfo"]) {
            return Err(invalid(
                "Provide capabilities and clientInfo with name and version",
            ));
        }
        *legacy = true;
        return Ok(json!({
            "protocolVersion":if LEGACY.contains(&version) { version } else { LEGACY[0] },
            "serverInfo":server_info,"capabilities":capabilities,"instructions":INSTRUCTIONS
        }));
    }
    let modern = !*legacy
        || method == "server/discover"
        || [VERSION, CAPABILITIES, INFO]
            .iter()
            .any(|k| meta.get(*k).is_some());
    if modern {
        let version = meta[VERSION].as_str().ok_or_else(||invalid(
            "Include params._meta['io.modelcontextprotocol/protocolVersion'] or use legacy initialize"))?;
        if version != MODERN {
            return Err(
                json!({"code":-32022,"message":"Unsupported protocol version",
                "data":{"supported":[MODERN, LEGACY[0], LEGACY[1]],"requested":crate::short(version,64)}}),
            );
        }
        if !meta[CAPABILITIES].is_object() || meta.get(INFO).is_some_and(|v| !implementation(v)) {
            return Err(invalid("Include io.modelcontextprotocol/clientCapabilities ({} is valid) and optionally clientInfo with name and version"));
        }
    }
    if let Some(token) = meta.get("progressToken") {
        if !valid_id(token) {
            return Err(invalid("progressToken must be a string or integer"));
        }
        call.token = Some(token.clone());
    }
    let mut result = match method {
        "ping" => json!({}),
        "server/discover" => json!({"supportedVersions":[MODERN, LEGACY[0], LEGACY[1]],
            "capabilities":capabilities,"instructions":INSTRUCTIONS}),
        "tools/list" => {
            if params.get("cursor").is_some() {
                return Err(invalid("All tools fit in one page. Omit cursor."));
            }
            json!({"tools":schema::tools()})
        }
        "tools/call" => {
            let name = params["name"]
                .as_str()
                .ok_or_else(|| invalid("Expected tool name"))?;
            let args = params.get("arguments").unwrap_or(&empty);
            if !args.is_object() {
                return Err(invalid("arguments must be an object"));
            }
            let definition = schema::tools()
                .iter()
                .find(|t| t["name"] == name)
                .ok_or_else(|| invalid("Unknown tool. See tools/list."))?;
            tool_result(
                schema::validate(&definition["inputSchema"], args)
                    .and_then(|_| server.call(name, args, call)),
            )
        }
        _ => return Err(error(-32601, "Method not found")),
    };
    if modern {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo":server_info});
        if matches!(method, "server/discover" | "tools/list") {
            result["ttlMs"] = json!(3600000);
            result["cacheScope"] = json!("public");
        }
    }
    Ok(result)
}

fn tool_result(result: crate::Result<Output>) -> Value {
    let (mut data, png, mut failed) = match result {
        Ok(Output::Data(data)) => (data, None, false),
        Ok(Output::Image { data, png }) if png.len() <= MAX_PNG => (data, Some(png), false),
        Ok(Output::Image { .. }) => (
            json!({"error":{"code":"response_limit",
            "message":"PNG exceeds 512 KiB","hint":"Try another direction or a coarser mesh."}}),
            None,
            true,
        ),
        Err(Failure(error)) => (json!({"error":error}), None, true),
    };
    let mut text = data.to_string();
    if text.len() > MAX_TOOL_OUTPUT {
        failed = true;
        data = json!({"error":{"code":"response_limit","message":"Result exceeds 32 KiB",
            "hint":"Use a smaller page limit or write an export."}});
        text = data.to_string();
    }
    let mut content = vec![json!({"type":"text","text":text})];
    if let Some(png) = png.filter(|_| !failed) {
        content.push(json!({"type":"image","mimeType":"image/png","data":STANDARD.encode(png)}));
    }
    json!({"content":content,"structuredContent":data,"isError":failed})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn either_size_limit_drops_the_image_and_reports_only_a_compact_error() {
        for (text_len, png_len) in [(MAX_TOOL_OUTPUT, 10), (10, MAX_PNG + 1)] {
            let result = tool_result(Ok(Output::Image {
                data: json!({"value":"x".repeat(text_len)}),
                png: vec![0; png_len],
            }));
            assert_eq!(result["isError"], true);
            assert_eq!(
                result["structuredContent"]["error"]["code"],
                "response_limit"
            );
            assert_eq!(result["content"].as_array().unwrap().len(), 1);
            assert!(result.to_string().len() < 1024);
        }
    }
}
