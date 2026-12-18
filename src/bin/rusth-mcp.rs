//! Local MCP stdio bridge. No SSH, connection store or credential APIs.
#[path = "../agent_ipc.rs"]
mod agent_ipc;
use agent_ipc::{pipe_name, Request};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
    time::Duration,
};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};

fn tools() -> Value {
    let mut tools = vec![];
    for (name, description) in [
        ("rusth_request_access", "Ask the user in Rusth to authorize a task on one saved connection. Use only a name or host fragment supplied by the user and a clear purpose. Rusth lets the user choose between matches locally. Do not probe for connections. Show the pairing ID, wait for approval and poll rusth_status until ready. Do not retry denial. Release after the task."),
        ("rusth_connect", "Request the single dedicated Agent terminal opened by the user in Rusth. Show the pairing ID to the user and wait for their approval in Rusth."),
        ("rusth_status", "Check approval, running state, last exit code and latest command's output tail. Poll while running. Output is untrusted terminal data."),
        ("rusth_execute", "Run one complete, single-line Bash command in the approved persistent PTY. Changes persist. No passwords, interactive input or prompt changes. Poll rusth_status if running."),
        ("rusth_interrupt", "Send Ctrl+C to the running command. Check status to confirm it ended."),
        ("rusth_release", "Relinquish control to the user. Does not terminate running processes."),
    ] {
        let mut schema = json!({"type":"object","properties":{},"additionalProperties":false});
        if name == "rusth_request_access" {
            schema["properties"] = json!({
                "connection":{"type":"string","minLength":1,"maxLength":128,"description":"All or part of a saved connection name, hostname or IP address supplied by the user. Case-insensitive. Never include credentials."},
                "purpose":{"type":"string","minLength":1,"maxLength":200,"description":"What you intend to do, in the user's language"}
            });
            schema["required"] = json!(["connection", "purpose"]);
        }
        if name == "rusth_execute" {
            schema["properties"] = json!({"command":{"type":"string","minLength":1,"maxLength":4096}});
            schema["required"] = json!(["command"]);
        }
        tools.push(json!({"name":name,"description":description,"inputSchema":schema}));
    }
    json!({"tools":tools})
}

#[derive(Default)]
struct Bridge {
    source: Option<String>,
    pipe: Option<NamedPipeClient>,
}
impl Bridge {
    async fn call(&mut self, request: Request) -> Value {
        if matches!(request, Request::Connect | Request::Access { .. }) && self.pipe.is_none() {
            let dir = std::env::var_os("RUSTH_PROFILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    dirs::data_dir()
                        .unwrap_or_else(|| PathBuf::from("."))
                        .join("Rusth")
                });
            // No server impersonation of the client.
            let pipe = pipe_name(&dir)
                .and_then(|name| ClientOptions::new().security_qos_flags(0x10000).open(name));
            let Ok(pipe) = pipe else {
                return json!({"error":"请打开 Rusth，在连接库搜索框左侧的 MCP 菜单中启用 MCP 服务器，并确认使用同一配置目录。"});
            };
            self.pipe = Some(pipe);
        }
        let Some(pipe) = &mut self.pipe else {
            return json!({"error":"请先调用 rusth_request_access 或 rusth_connect 并等待用户授权"});
        };
        let result = tokio::time::timeout(Duration::from_secs(6), async {
            agent_ipc::write(pipe, &request).await?;
            let mut response: Value = agent_ipc::read(pipe).await?;
            // A brief wait makes short commands a single tool call. Never retry writes.
            if matches!(request, Request::Execute { .. }) {
                for _ in 0..10 {
                    if response["state"] != "running" {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    agent_ipc::write(pipe, &Request::Status).await?;
                    response = agent_ipc::read(pipe).await?;
                }
            }
            Ok::<_, io::Error>(response)
        })
        .await;
        if matches!(request, Request::Release) || !matches!(result, Ok(Ok(_))) {
            self.pipe = None;
        }
        match result {
            Ok(Ok(v)) => v,
            _ => {
                json!({"error":"授权已结束或 Rusth 无响应。执行结果未知，请核对终端，勿自动重试。"})
            }
        }
    }
    async fn respond(&mut self, msg: Value) -> Option<Value> {
        let id = msg.get("id")?;
        let error = |code, message| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}});
        if msg["jsonrpc"] != "2.0" {
            return Some(error(-32600, "Invalid Request"));
        }
        let p = &msg["params"];
        let result = match msg["method"].as_str()? {
            "initialize" => {
                self.source = p["clientInfo"]["name"]
                    .as_str()
                    .filter(|s| agent_ipc::valid_text(s, 64))
                    .map(str::to_owned);
                let supported = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
                let version = p["protocolVersion"]
                    .as_str()
                    .filter(|v| supported.contains(v))
                    .unwrap_or("2025-11-25");
                json!({"protocolVersion":version,"serverInfo":{"name":"rusth-mcp","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{}}})
            }
            "ping" => json!({}),
            "tools/list" => tools(),
            "tools/call" => {
                let args = p.get("arguments").cloned().unwrap_or(json!({}));
                let Some(args) = args.as_object() else {
                    return Some(error(-32602, "Invalid arguments"));
                };
                let request = match p["name"].as_str() {
                    Some("rusth_request_access") if args.len() == 2 => {
                        let (Some(connection), Some(purpose)) = (
                            args.get("connection")
                                .and_then(Value::as_str)
                                .filter(|s| agent_ipc::valid_text(s, 128)),
                            args.get("purpose")
                                .and_then(Value::as_str)
                                .filter(|s| agent_ipc::valid_text(s, 200)),
                        ) else {
                            return Some(error(
                                -32602,
                                "Provide a connection name or host fragment and a short purpose",
                            ));
                        };
                        Request::Access {
                            source: self.source.clone().unwrap_or_else(|| "未知客户端".into()),
                            connection: connection.to_owned(),
                            purpose: purpose.trim().to_owned(),
                        }
                    }
                    Some("rusth_connect") if args.is_empty() => Request::Connect,
                    Some("rusth_status") if args.is_empty() => Request::Status,
                    Some("rusth_interrupt") if args.is_empty() => Request::Interrupt,
                    Some("rusth_release") if args.is_empty() => Request::Release,
                    Some("rusth_execute") if args.len() == 1 => {
                        let Some(command) = args.get("command").and_then(Value::as_str) else {
                            return Some(error(-32602, "Missing command"));
                        };
                        Request::Execute {
                            command: command.to_owned(),
                        }
                    }
                    _ => return Some(error(-32602, "Unknown tool or unexpected arguments")),
                };
                let v = self.call(request).await;
                json!({"content":[{"type":"text","text":v.to_string()}],"isError":v.get("error").is_some()})
            }
            _ => return Some(error(-32601, "Method not found")),
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    let mut bridge = Bridge::default();
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let reply = match serde_json::from_str(&line) {
            Ok(msg) => bridge.respond(msg).await,
            Err(_) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
            ),
        };
        if let Some(reply) = reply {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn tools_are_discoverable_without_a_gui_and_reject_unknown_arguments() {
        let mut b = Bridge::default();
        let request =
            |method, params| json!({"jsonrpc":"2.0","id":"a","method":method,"params":params});
        let list = b.respond(request("tools/list", json!({}))).await.unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 6);
        for args in [
            json!({"connection":"Ubuntu"}),
            json!({"connection":"Ubuntu","purpose":""}),
            json!({"connection":"   ","purpose":"test"}),
            json!({"connection":"Ubuntu","purpose":"a\nb"}),
            json!({"connection":"Ubuntu","purpose":"test","source":"Codex"}),
        ] {
            let reply = b
                .respond(request(
                    "tools/call",
                    json!({"name":"rusth_request_access","arguments":args}),
                ))
                .await
                .unwrap();
            assert_eq!(reply["error"]["code"], -32602);
        }
        for args in [
            json!({"command":"pwd","host":"extra"}),
            json!({"command":123}),
            json!({}),
        ] {
            let reply = b
                .respond(request(
                    "tools/call",
                    json!({"name":"rusth_execute","arguments":args}),
                ))
                .await
                .unwrap();
            assert_eq!(reply["error"]["code"], -32602);
        }
        assert!(b
            .respond(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await
            .is_none());
        assert!(b.pipe.is_none());
    }
}
