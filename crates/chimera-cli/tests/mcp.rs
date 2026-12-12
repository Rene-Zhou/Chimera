use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use chimera_locator::Locator;
use serde_json::{Value, json};
use tempfile::tempdir;

struct Server {
    child: Child,
    messages: Receiver<String>,
}

impl Server {
    fn start(directory: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_chimera"))
            .arg("mcp")
            .env("CHIMERA_STATE_DIR", directory.join("state"))
            .env("CHIMERA_CACHE_DIR", directory.join("cache"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (sender, messages) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self { child, messages }
    }

    fn send(&mut self, message: Value) {
        let input = self.child.stdin.as_mut().unwrap();
        writeln!(input, "{message}").unwrap();
        input.flush().unwrap();
    }

    fn request(&mut self, id: u32, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params}));
        let response = self.messages.recv_timeout(Duration::from_secs(25)).unwrap();
        let response: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["jsonrpc"], "2.0");
        assert_eq!(response["id"], id);
        assert!(response["error"].is_null(), "{response}");
        response["result"].clone()
    }

    fn tool(&mut self, id: u32, name: &str, arguments: Value) -> Value {
        self.request(
            id,
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn stdio_initializes_lists_and_calls_tools() {
    let directory = tempdir().unwrap();
    let mut server = Server::start(directory.path());
    let result = server.request(
        1,
        "initialize",
        json!({
            "protocolVersion":"2025-06-18",
            "capabilities":{},
            "clientInfo":{"name":"chimera-cli-test", "version":"1"}
        }),
    );
    assert_eq!(result["serverInfo"]["name"], "chimera");
    assert!(result["capabilities"]["tools"].is_object());
    server.send(json!({"jsonrpc":"2.0", "method":"notifications/initialized"}));

    let result = server.request(2, "tools/list", json!({}));
    let tools = result["tools"].as_array().unwrap();
    let mut names: Vec<_> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "cite", "info", "library", "read", "resolve", "search", "toc"
        ]
    );
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
    }

    let book = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/chm-built/chmcmd/basic-utf8.chm");
    let result = server.tool(
        3,
        "search",
        json!({
            "book":book, "query":"brass shutter", "exact":true, "scope":"1", "limit":1
        }),
    );
    let hits = &result["structuredContent"];
    assert_eq!(hits["schema_version"], 1);
    assert_eq!(hits["total_pages"], 1);
    let path = &hits["hits"][0]["path"];
    assert_eq!(path, "/beacon.htm");

    let result = server.tool(4, "read", json!({"book":book, "target":path}));
    let page = &result["structuredContent"];
    assert_eq!(page["title"], "Beacon");
    assert!(page["text"].as_str().unwrap().contains("brass shutter"));

    let result = server.tool(
        5,
        "cite",
        json!({"book":book, "target":path, "quote":"brass shutter"}),
    );
    let citation = &result["structuredContent"];
    let locator: Locator = serde_json::from_value(citation["locator"].clone()).unwrap();
    assert_eq!(locator.quote.as_ref().unwrap().exact, "brass shutter");
    assert_eq!(
        Locator::from_deep_link(citation["deep_link"].as_str().unwrap()).unwrap(),
        locator
    );
    assert!(result["content"][0]["text"].is_string());

    let missing = server.tool(6, "read", json!({"book":book, "target":"/missing.htm"}));
    assert_eq!(missing["isError"], true);
    assert_eq!(missing["structuredContent"]["exit_code"], 4);
}
