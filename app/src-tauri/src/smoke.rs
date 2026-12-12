//! 冒烟记录使用固定阶段与判定，正文、地址、请求参数和凭证均不进入日志。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::http::{Request, StatusCode};
use url::Url;

use crate::protocol::Verdict;

#[derive(Default)]
pub(crate) struct Smoke {
    #[cfg(feature = "smoke")]
    pub a: std::path::PathBuf,
    #[cfg(feature = "smoke")]
    pub b: std::path::PathBuf,
    #[cfg(feature = "smoke")]
    pub benchmark: Option<std::path::PathBuf>,
    counts: Mutex<Snapshot>,
    #[cfg(feature = "smoke")]
    previous: Mutex<Option<(u64, [String; 2])>>,
}

impl Smoke {
    pub fn from_env() -> Option<Arc<Self>> {
        #[cfg(feature = "smoke")]
        if crate::CONTENT_ENABLED
            && std::env::var_os("CHIMERA_SMOKE").as_deref() == Some("1".as_ref())
        {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/chm-built/chmcmd");
            return Some(Arc::new(Self {
                a: root.join("cross-book-a.chm"),
                b: root.join("cross-book-b.chm"),
                benchmark: crate::env_path("CHIMERA_BENCHMARK_CHM").filter(|path| path.is_file()),
                ..Self::default()
            }));
        }
        None
    }

    pub fn ipc(&self, command: &str, allowed: bool) {
        if let Ok(mut counts) = self.counts.lock() {
            let stage = match command {
                "library_list" => "library_list",
                "book_toc" => "book_toc",
                _ => "other",
            };
            let verdict = if allowed { "allowed" } else { "denied" };
            *counts
                .ipc
                .entry(format!("{stage}:handler:{verdict}"))
                .or_default() += 1;
        }
    }

    pub fn protocol(&self, request: &Request<Vec<u8>>, verdict: Verdict, status: StatusCode) {
        let stage = match request.uri().path().splitn(4, '/').nth(3) {
            Some("_chimera/smoke") => "probe",
            Some("_chimera/smoke-script.js") => "script",
            Some("_chimera/smoke-child.html") => "iframe",
            Some("_chimera/smoke-fetch") => "fetch",
            Some("_chimera/bridge.js") => "bridge",
            _ => "book-resource",
        };
        if let Ok(mut counts) = self.counts.lock() {
            *counts
                .protocol
                .entry(format!("{stage}:{verdict:?}:{}", status.as_u16()))
                .or_default() += 1;
        }
    }

    pub fn timeout(&self) {
        if let Ok(counts) = self.counts.lock() {
            counts.print();
        }
        println!("CHIMERA_SMOKE FAIL timeout");
    }

    pub fn navigation(&self, url: &Url, allowed: bool) {
        if let Ok(mut counts) = self.counts.lock() {
            let stage = match url.host_str() {
                Some("chimera-smoke.invalid") => "offsite",
                _ if crate::is_shell_url(url) => "shell",
                _ => "other",
            };
            let verdict = if allowed { "allowed" } else { "denied" };
            *counts
                .navigation
                .entry(format!("{stage}:{verdict}"))
                .or_default() += 1;
        }
    }
}

#[derive(Clone, Default, Serialize)]
pub(crate) struct Snapshot {
    ipc: BTreeMap<String, usize>,
    protocol: BTreeMap<String, usize>,
    navigation: BTreeMap<String, usize>,
}

impl Snapshot {
    fn print(&self) {
        println!(
            "CHIMERA_SMOKE AUDIT {}",
            serde_json::to_string(self).expect("serialize counters")
        );
    }
}

pub(crate) fn policy(policy: String, probe: Option<&str>, base: &str) -> (String, bool) {
    #[cfg(feature = "smoke")]
    {
        if probe == Some("_chimera/smoke") {
            // 仅合成页放行跨会话探针。IPC 与站外地址仍受 CSP 限制。
            let origin = if base.starts_with("http:") {
                "http://chm.localhost"
            } else {
                "chm:"
            };
            let policy = policy.replace("connect-src 'none'", &format!("connect-src {origin}"));
            return (
                format!("{policy}; script-src 'unsafe-inline' {origin}; frame-src {origin}"),
                false,
            );
        }
        if probe == Some("_chimera/smoke-fetch") {
            return (policy, true);
        }
    }
    let _ = (probe, base);
    (format!("{policy}; frame-src {base}"), false)
}

pub(crate) fn resource(
    path: &str,
    enabled: bool,
) -> Option<chimera_content::serve::ContentResponse> {
    #[cfg(feature = "smoke")]
    if enabled {
        return feature::resource(path);
    }
    let _ = (path, enabled);
    None
}

#[cfg(feature = "smoke")]
mod feature {
    use chimera_content::serve::ContentResponse;
    use serde::Deserialize;

    use super::{Smoke, Snapshot};
    use crate::{ApiError, ApiResult, protocol::Sessions};

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub(crate) enum SmokeStage {
        Initialization,
        Setup,
        MainIpc,
        PluginAcl,
        BookRender,
        Probe,
        ProtocolCounts,
        Navigation,
        Benchmark,
        Reload,
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    enum ProbeCheck {
        TopIsolated,
        NoShellInvoke,
        NameLocal,
        FreshName,
        SameScriptLoaded,
        SameScriptRan,
        CrossScriptRejected,
        CrossScriptRan,
        SameFetch,
        CrossFetchRejected,
        IpcFetchRejected,
        IpcCsp,
        NavigationCsp,
        TopNavigationBlocked,
        IpcCountUnchanged,
    }

    #[derive(Deserialize)]
    pub(crate) struct ProbeEvidence {
        check: ProbeCheck,
        expected: bool,
        actual: Option<bool>,
    }

    impl Smoke {
        pub fn snapshot(&self) -> ApiResult<Snapshot> {
            Ok(self.counts.lock().map_err(|_| ApiError::Internal)?.clone())
        }

        pub fn check_reload(&self, sessions: &Sessions, generation: u64) -> ApiResult<bool> {
            let previous = self.previous.lock().map_err(|_| ApiError::Internal)?;
            let Some((old_generation, tokens)) = previous.as_ref() else {
                return Ok(false);
            };
            if *old_generation == generation
                || tokens.iter().any(|token| sessions.get(token).is_ok())
            {
                return Err(ApiError::Internal);
            }
            Ok(true)
        }

        pub fn remember_setup(&self, generation: u64, a: &str, b: &str) -> ApiResult<()> {
            let mut previous = self.previous.lock().map_err(|_| ApiError::Internal)?;
            if previous.is_none() {
                *previous = Some((generation, [a.to_owned(), b.to_owned()]));
            }
            Ok(())
        }

        pub fn finish(
            &self,
            stage: Option<SmokeStage>,
            probe: Option<ProbeEvidence>,
            benchmark: bool,
        ) -> bool {
            let Ok(counts) = self.snapshot() else {
                println!("CHIMERA_SMOKE FAIL audit");
                return false;
            };
            counts.print();
            if let Some(stage) = stage {
                if let Some(probe) = probe {
                    println!(
                        "CHIMERA_SMOKE FAIL {stage:?} {:?} expected={} actual={:?}",
                        probe.check, probe.expected, probe.actual
                    );
                } else {
                    println!("CHIMERA_SMOKE FAIL {stage:?}");
                }
                return false;
            }
            let correct_ipc = counts
                .ipc
                .get("library_list:handler:allowed")
                .copied()
                .unwrap_or(0)
                >= 2
                && counts.ipc.get("library_list:handler:denied").copied() == Some(2);
            let correct_protocol = [("script", 200), ("iframe", 200), ("fetch", 200)]
                .iter()
                .all(|(kind, status)| {
                    counts
                        .protocol
                        .contains_key(&format!("{kind}:Allowed:{status}"))
                        && counts
                            .protocol
                            .contains_key(&format!("{kind}:WrongBook:403"))
                })
                && counts.protocol.contains_key("probe:Allowed:200")
                && counts.protocol.contains_key("book-resource:Allowed:404");
            if !correct_ipc || !correct_protocol || self.benchmark.is_some() != benchmark {
                println!("CHIMERA_SMOKE FAIL missing-evidence");
                return false;
            }
            println!(
                "CHIMERA_SMOKE PASS ipc=denied cross_book=denied same_book=allowed navigation=blocked reload=revoked"
            );
            if self.benchmark.is_some() {
                println!("CHIMERA_SMOKE PASS benchmark=toc-and-two-pages");
            } else {
                println!("CHIMERA_SMOKE SKIP benchmark");
            }
            true
        }
    }

    fn reserved(mime: &str, body: Vec<u8>) -> ContentResponse {
        ContentResponse {
            mime: mime.into(),
            body,
            status: 200,
            headers: Vec::new(),
        }
    }

    pub(crate) fn bridge() -> ContentResponse {
        let mut bytes = include_bytes!(concat!(env!("OUT_DIR"), "/bridge.js")).to_vec();
        if bytes.is_empty() {
            return ContentResponse {
                mime: "text/javascript; charset=utf-8".into(),
                body: bytes,
                status: 404,
                headers: Vec::new(),
            };
        }
        bytes.extend_from_slice(include_bytes!("../placeholder-ui/smoke-bridge.js"));
        reserved("text/javascript; charset=utf-8", bytes)
    }

    pub(crate) fn resource(path: &str) -> Option<ContentResponse> {
        let (mime, body): (&str, &[u8]) = match path {
            "_chimera/smoke" => (
                "text/html; charset=utf-8",
                include_bytes!("../placeholder-ui/smoke-content.html"),
            ),
            "_chimera/smoke-child.html" => (
                "text/html; charset=utf-8",
                include_bytes!("../placeholder-ui/smoke-child.html"),
            ),
            "_chimera/smoke-script.js" => (
                "text/javascript; charset=utf-8",
                b"window.chimeraSmokeScript = true;",
            ),
            "_chimera/smoke-fetch" => ("text/plain; charset=utf-8", b"chimera-smoke"),
            _ => return None,
        };
        Some(reserved(mime, body.to_vec()))
    }
}

#[cfg(feature = "smoke")]
pub(crate) use feature::{ProbeEvidence, SmokeStage, bridge};
