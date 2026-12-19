//! Local MCP stdio bridge. SSH and local transfers stay in Rusth.
#[path = "../agent_ipc.rs"]
mod agent_ipc;
#[path = "rusth_mcp/catalog.rs"]
mod catalog;
use agent_ipc::{pipe_name, Request};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
    time::Duration,
};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use uuid::Uuid;

struct Channel {
    id: String,
    target: Option<String>,
    key: Ed25519KeyPair,
    pipe: Option<NamedPipeClient>,
    check_required: bool,
}

fn identity(
    key: &Ed25519KeyPair,
    trusted: Option<&Ed25519KeyPair>,
    nonce: [u8; 32],
) -> agent_ipc::Identity {
    let session = key.public_key().as_ref().try_into().unwrap();
    let message = agent_ipc::challenge(&nonce, &session);
    agent_ipc::Identity {
        session,
        signature: key.sign(&message).as_ref().to_vec(),
        client: trusted.map(|signer| {
            (
                signer.public_key().as_ref().try_into().unwrap(),
                signer.sign(&message).as_ref().to_vec(),
            )
        }),
    }
}

fn configured_key() -> io::Result<Option<Ed25519KeyPair>> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let Some(encoded) = std::env::var_os("RUSTH_MCP_KEY") else {
        return Ok(None);
    };
    let bad = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "RUSTH_MCP_KEY 无效，请重新复制 Rusth 的客户端配置",
        )
    };
    let der = STANDARD
        .decode(encoded.to_str().ok_or_else(bad)?)
        .map_err(|_| bad())?;
    Ok(Some(Ed25519KeyPair::from_pkcs8(&der).map_err(|_| bad())?))
}

impl Channel {
    fn new(target: Option<String>) -> io::Result<Self> {
        let der = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
            .map_err(|_| io::Error::other("无法创建会话"))?;
        Ok(Self {
            id: Uuid::new_v4().to_string(),
            target,
            key: Ed25519KeyPair::from_pkcs8(der.as_ref())
                .map_err(|_| io::Error::other("无法创建会话"))?,
            pipe: None,
            check_required: false,
        })
    }
    async fn open(&mut self) -> io::Result<()> {
        let trusted = configured_key()?;
        let dir = std::env::var_os("RUSTH_PROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::data_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("Rusth")
            });
        let mut pipe = ClientOptions::new()
            .security_qos_flags(0x10000)
            .open(pipe_name(&dir)?)?;
        agent_ipc::write(&mut pipe, &Request::Hello).await?;
        let nonce: [u8; 32] = agent_ipc::read(&mut pipe).await?;
        agent_ipc::write(&mut pipe, &identity(&self.key, trusted.as_ref(), nonce)).await?;
        self.pipe = Some(pipe);
        Ok(())
    }

    async fn call(&mut self, request: &Request) -> Value {
        if self.check_required && !matches!(request, Request::Status | Request::ForceRelease) {
            return json!({"error":"上一项操作的结果未知，请先查询 rusth_status","code":"status_required","next_action":"rusth_status"});
        }
        let can_retry = self.pipe.is_some() && matches!(request, Request::Status);
        let result = self.exchange(request).await;
        if can_retry && result["code"] == "connection_lost" {
            // Status is the only operation that may be replayed.
            return self.exchange(request).await;
        }
        result
    }

    async fn exchange(&mut self, request: &Request) -> Value {
        if self.pipe.is_none() {
            match tokio::time::timeout(Duration::from_secs(6), self.open()).await {
                Ok(Ok(())) => (),
                Ok(Err(e)) if e.kind() == io::ErrorKind::InvalidInput => {
                    return json!({"error":e.to_string()})
                }
                _ => {
                    return json!({"error":"请确认 Rusth 已启用 MCP、两个程序版本及配置目录相同。","code":"unavailable"})
                }
            }
        }
        let pipe = self.pipe.as_mut().unwrap();
        let timeout = if matches!(request, Request::File { .. }) {
            60
        } else {
            6
        };
        let result = tokio::time::timeout(Duration::from_secs(timeout), async {
            agent_ipc::write(pipe, request).await?;
            let mut response: Value = agent_ipc::read(pipe).await?;
            if matches!(
                request,
                Request::Execute { .. } | Request::ExecuteScript { .. }
            ) {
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
        match result {
            Ok(Ok(v)) => {
                self.check_required = false;
                v
            }
            _ => {
                self.pipe = None;
                self.check_required = true;
                json!({"error":"连接中断，操作结果未知。请先查询 rusth_status，勿重放命令或写入。","code":"connection_lost","next_action":"rusth_status"})
            }
        }
    }
}

#[derive(Default)]
struct Bridge {
    source: Option<String>,
    channels: Vec<Channel>,
}

impl Bridge {
    async fn shutdown(&mut self) {
        // A clean stdio EOF ends the task. Only an unexpected transport
        // interruption should start the recovery window.
        for channel in &mut self.channels {
            if let Some(pipe) = channel.pipe.as_mut() {
                let _ = agent_ipc::write(pipe, &Request::ForceRelease).await;
                let _ = agent_ipc::read::<Value>(pipe).await;
            }
        }
    }

    async fn call(&mut self, request: Request, session: Option<&str>) -> Value {
        if matches!(request, Request::ListConnections) {
            return match Channel::new(None) {
                Ok(mut channel) => channel.call(&request).await,
                Err(e) => json!({"error": e.to_string()}),
            };
        }
        let opening = matches!(request, Request::Access { .. } | Request::Connect);
        let target = match &request {
            Request::Access { connection, .. } => Some(connection.trim().to_lowercase()),
            _ => None,
        };
        let index = if let Some(id) = session {
            self.channels.iter().position(|c| c.id == id)
        } else if opening {
            self.channels.iter().position(|c| c.target == target)
        } else if self.channels.len() == 1 {
            Some(0)
        } else if self.channels.len() > 1 {
            return json!({"error":"已连接多个目标，请指定 session_id","code":"session_required",
                "sessions":self.channels.iter().map(|c| json!({"session_id":c.id,"connection":c.target})).collect::<Vec<_>>()});
        } else {
            None
        };
        let new = index.is_none();
        let index = match index {
            Some(i) => i,
            None if opening && session.is_none() => {
                let Ok(channel) = Channel::new(target) else {
                    return json!({"error":"无法创建会话"});
                };
                self.channels.push(channel);
                self.channels.len() - 1
            }
            None => {
                return json!({"error":"请先调用 rusth_request_access 或 rusth_connect 并使用有效的 session_id","code":"no_session"})
            }
        };
        let channel = &mut self.channels[index];
        let mut result = if opening && !new {
            // The original query may have been a fragment resolved by the user.
            // Only poll the channel already bound to that same query.
            channel.call(&Request::Status).await
        } else {
            channel.call(&request).await
        };
        let failed_open =
            result.get("error").is_some() && result["code"] != "connection_lost" && new;
        if !failed_open {
            result["session_id"] = json!(channel.id);
        }
        if failed_open
            || matches!(result["state"].as_str(), Some("released" | "denied"))
            || result["code"] == "session_ended"
        {
            self.channels.remove(index);
        }
        result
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
            "tools/list" => catalog::tools(),
            "tools/call" => {
                let Some(name) = p["name"].as_str() else {
                    return Some(error(-32602, "Missing tool name"));
                };
                let Value::Object(mut args) = p.get("arguments").cloned().unwrap_or(json!({}))
                else {
                    return Some(error(-32602, "Invalid arguments"));
                };
                let id = args.remove("session_id");
                let session = match &id {
                    None => None,
                    Some(Value::String(s))
                        if Uuid::parse_str(s).is_ok()
                            && !matches!(
                                name,
                                "rusth_connect" | "rusth_request_access" | "rusth_list_connections"
                            ) =>
                    {
                        Some(s.as_str())
                    }
                    _ => return Some(error(-32602, "Unexpected or invalid session_id")),
                };
                let Some(request) = catalog::parse(name, args, self.source.as_deref()) else {
                    return Some(error(-32602, "Unknown tool or invalid arguments. Check paths, content size and required parameters."));
                };
                let v = self.call(request, session).await;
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
    let _ = tokio::time::timeout(Duration::from_secs(2), bridge.shutdown()).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tools_have_unique_names_and_every_example_parses() {
        let examples = [
            ("rusth_status", json!({})),
            ("rusth_list_connections", json!({})),
            (
                "rusth_request_access",
                json!({"connection":"demo-web","purpose":"测试"}),
            ),
            ("rusth_connect", json!({})),
            ("rusth_execute", json!({"command":"pwd"})),
            ("rusth_execute_script", json!({"script":"set -e\npwd"})),
            ("rusth_get_output", json!({"offset":0})),
            ("rusth_file_info", json!({"path":"/etc/hosts"})),
            ("rusth_list_directory", json!({"path":"/"})),
            ("rusth_read_file", json!({"path":"/etc/hosts","offset":2})),
            (
                "rusth_upload_file",
                json!({"path":"/tmp/a","content":"text"}),
            ),
            (
                "rusth_upload_directory",
                json!({"path":"/tmp/build","local_path":r"C:\build"}),
            ),
            (
                "rusth_download_file",
                json!({"path":"/tmp/a","local_path":r"C:\build\a"}),
            ),
            (
                "rusth_transfer_status",
                json!({"transfer_id":Uuid::new_v4().to_string()}),
            ),
            (
                "rusth_cancel_transfer",
                json!({"transfer_id":Uuid::new_v4().to_string()}),
            ),
            ("rusth_interrupt", json!({})),
            ("rusth_release", json!({"force":true})),
        ];
        let catalog = catalog::tools();
        let tools = catalog["tools"].as_array().unwrap();
        assert_eq!(tools.len(), examples.len());
        for (name, args) in examples {
            assert_eq!(tools.iter().filter(|t| t["name"] == name).count(), 1);
            let args = args.as_object().unwrap().clone();
            let request = catalog::parse(name, args.clone(), None).unwrap();
            let encoded = serde_json::to_value(request).unwrap();
            assert!(serde_json::from_value::<Request>(encoded).is_ok());
            let mut extra = args;
            extra.insert("surprise".into(), json!(true));
            assert!(catalog::parse(name, extra, None).is_none(), "{name}");
        }
    }

    #[tokio::test]
    async fn a_lost_reply_does_not_resubmit_writes_or_switch_hosts() {
        let mut a = Channel::new(Some("first".into())).unwrap();
        a.check_required = true;
        let id = a.id.clone();
        let mut bridge = Bridge {
            source: None,
            channels: vec![a, Channel::new(Some("second".into())).unwrap()],
        };
        let command = || Request::Execute {
            command: "pwd".into(),
        };
        assert_eq!(
            bridge.call(command(), None).await["code"],
            "session_required"
        );
        assert_eq!(
            bridge.call(command(), Some(&id)).await["code"],
            "status_required"
        );
        assert_eq!(
            bridge.call(command(), Some("unknown")).await["code"],
            "no_session"
        );
        assert_eq!(bridge.channels.len(), 2);
    }
    #[tokio::test]
    async fn local_upload_and_transfer_controls_require_a_grant() {
        let mut bridge = Bridge::default();
        let id = uuid::Uuid::new_v4().to_string();
        for (name, arguments) in [
            (
                "rusth_upload_file",
                json!({"local_path":r"E:\build\app.zip","path":"/tmp/app.zip"}),
            ),
            ("rusth_transfer_status", json!({"transfer_id":id})),
            ("rusth_cancel_transfer", json!({"transfer_id":id})),
        ] {
            let reply = bridge
                .respond(json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":name,"arguments":arguments}}))
                .await
                .unwrap();
            assert_eq!(reply["result"]["isError"], true, "{reply}");
            assert!(reply["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("rusth_request_access"));
        }
    }
    #[test]
    fn upload_requires_explicit_overwrite_and_valid_content() {
        use agent_ipc::{FileRequest, UPLOAD_LIMIT};
        let request = |content: &str, encoding: &str| {
            serde_json::from_value::<FileRequest>(
            json!({"tool":"rusth_upload_file","path":"/tmp/demo","content":content,"encoding":encoding})
        ).unwrap()
        };
        let file = request("你好", "utf8");
        assert!(file.validate());
        assert!(matches!(
            file,
            FileRequest::RusthUploadFile {
                overwrite: false,
                ..
            }
        ));
        assert!(!request("?", "base64").validate());
        assert!(request(&"x".repeat(UPLOAD_LIMIT), "utf8").validate());
        assert!(!request(&"x".repeat(UPLOAD_LIMIT + 1), "utf8").validate());
    }

    #[tokio::test]
    async fn tools_are_discoverable_without_a_gui_and_reject_unknown_arguments() {
        let mut b = Bridge::default();
        let request =
            |method, params| json!({"jsonrpc":"2.0","id":"a","method":method,"params":params});
        let list = b.respond(request("tools/list", json!({}))).await.unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 17);
        for (tool, args) in [
            (
                "rusth_execute_script",
                json!({"script":"invalid\u{0}command"}),
            ),
            (
                "rusth_execute_script",
                json!({"script":"x".repeat(agent_ipc::SCRIPT_LIMIT+1)}),
            ),
            (
                "rusth_download_file",
                json!({"local_path":r"E:\root\..\outside","path":"/tmp/remote"}),
            ),
            (
                "rusth_upload_directory",
                json!({"local_path":r"C:\dir\file:stream","path":"/tmp/remote"}),
            ),
            (
                "rusth_upload_file",
                json!({"local_path":r"C:\file","path":"/file","encoding":"base64"}),
            ),
            ("rusth_get_output", json!({"op":"release"})),
            ("rusth_release", json!({"force":"true"})),
            (
                "rusth_list_connections",
                json!({"session_id":Uuid::new_v4().to_string()}),
            ),
            (
                "rusth_upload_file",
                json!({"local_path":r"C:\file","path":"/file","content":"x"}),
            ),
            (
                "rusth_upload_file",
                json!({"local_path":r"\\host\share\file","path":"/file"}),
            ),
            ("rusth_transfer_status", json!({"transfer_id":"invalid"})),
            ("rusth_read_file", json!({"path":"relative"})),
            ("rusth_read_file", json!({"path":"/file","offset":-1})),
            (
                "rusth_upload_file",
                json!({"path":"/file","local_path":"secret"}),
            ),
            (
                "rusth_upload_file",
                json!({"path":"/file","content":"x","overwrite":"true"}),
            ),
        ] {
            let reply = b
                .respond(request("tools/call", json!({"name":tool,"arguments":args})))
                .await
                .unwrap();
            assert_eq!(reply["error"]["code"], -32602);
        }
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
        assert!(b.channels.is_empty());
    }
}
