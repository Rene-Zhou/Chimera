//! 只在显式调试验收包运行。随机回环端口，不接受外部地址或命令。
use crate::{AppState, book::Book};
use anyhow::{Result, ensure};
use chimera_chm::BytesSource;
use std::io::Write;
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::{Arc, Mutex};
use std::thread::{sleep, spawn};
use std::time::Duration;
use tauri::{Manager, WebviewWindow};

#[cfg(not(debug_assertions))]
compile_error!("reader-network-smoke is debug only");

const SAMPLE: &[u8] =
    include_bytes!("../../../../tools/mobile-reader-host/fixtures/network/network.chm");
const SCRIPT: &str = include_str!("network.js");
const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
static MARKER: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn observe(path: &str, query: Option<&str>) {
    if path == "meter.gif"
        && let Some(query) = query.filter(|q| q.len() <= 128)
    {
        *MARKER.lock().unwrap() = Some(query.to_owned());
    }
}

fn run(window: &WebviewWindow) -> Result<String> {
    let state = window.state::<AppState>();
    let cache = window.path().app_cache_dir()?;
    std::fs::create_dir_all(&cache)?;
    let file = cache.join(format!("{}.chm", uuid::Uuid::new_v4()));
    let mut f = std::fs::File::create_new(&file)?;
    f.write_all(SAMPLE)?;
    let metadata = f.metadata()?;
    drop(f);
    std::fs::remove_file(&file)?;
    let book = Arc::new(Book::from_source(
        file,
        metadata,
        Arc::new(BytesSource::new(SAMPLE)),
    )?);
    for _ in 0..150 {
        if state.sessions.open_permit().is_ok() {
            break;
        }
        sleep(Duration::from_millis(100));
    }
    let mut passed = true;
    let mut lines = Vec::new();
    for enabled in [false, true] {
        let session = state
            .sessions
            .open(book.clone(), state.sessions.open_permit()?, None)?;
        let tcp = TcpListener::bind((LOCAL, 0))?;
        let udp = UdpSocket::bind((LOCAL, 0))?;
        let dest = udp.local_addr()?;
        let control = UdpSocket::bind((LOCAL, 0))?;
        udp.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut buf = [0u8; 512];
        control.send_to(b"ok", dest)?;
        ensure!(udp.recv_from(&mut buf)? == (2, control.local_addr()?) && &buf[..2] == b"ok");
        let client = TcpStream::connect_timeout(&tcp.local_addr()?, Duration::from_secs(2))?;
        ensure!(tcp.accept()?.1 == client.local_addr()?);
        tcp.set_nonblocking(true)?;
        udp.set_nonblocking(true)?;
        let query = format!("{},{}", tcp.local_addr()?.port(), dest.port());
        *MARKER.lock().unwrap() = None;
        let args = serde_json::json!({"session":session.token,"book":book.id,"url":session.base,
            "query":query,"enabled":enabled,"mobile":cfg!(mobile)});
        window.eval(format!("({SCRIPT})({args})"))?;
        let mut counts = [0, 0];
        for _ in 0..140 {
            sleep(Duration::from_millis(50));
            for (i, result) in [
                tcp.accept().map(|_| ()),
                udp.recv_from(&mut buf).map(|_| ()),
            ]
            .into_iter()
            .enumerate()
            {
                match result {
                    Ok(()) => counts[i] += 1,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => (),
                    Err(e) => return Err(e.into()),
                }
            }
        }
        let marker = MARKER.lock().unwrap().take().unwrap_or_default();
        let states = marker.strip_prefix(&format!("{query},")).unwrap_or("");
        let checks: Vec<_> = states.split(',').collect();
        let valid = checks.len() == 11
            && checks
                .iter()
                .all(|s| matches!(*s, "closed" | "denied" | "silent" | "error" | "open"));
        let observed = state.store.ai_settings()?.enabled == enabled;
        passed &= observed
            && counts == [0, 0]
            && valid
            && checks[0] == "closed"
            && (checks[6] == "closed" || cfg!(mobile) && checks[6] == "silent")
            && !checks.contains(&"open")
            && !checks.contains(&"error");
        lines.push(format!(
            "ai={enabled} verified={observed} control=1/1 tcp={} udp={} checks={}",
            counts[0],
            counts[1],
            if valid { states } else { "missing" }
        ));
        state.sessions.close(&session.token)?;
    }
    Ok(format!(
        "CHIMERA_NETWORK {}\n{}",
        if passed { "PASS" } else { "FAIL" },
        lines.join("\n")
    ))
}

pub(crate) fn start(window: WebviewWindow) {
    spawn(move || {
        let report = run(&window).unwrap_or_else(|_| "CHIMERA_NETWORK FAIL setup".into());
        println!("{report}");
        if let Ok(dir) = window.path().app_cache_dir() {
            let _ = std::fs::write(dir.join("reader-network.txt"), &report);
        }
        let text = serde_json::json!(report);
        let _ = window.eval(format!(
            "document.body.replaceChildren(document.createTextNode({text}))"
        ));
        #[cfg(desktop)]
        window
            .app_handle()
            .exit(i32::from(!report.starts_with("CHIMERA_NETWORK PASS")));
    });
}
