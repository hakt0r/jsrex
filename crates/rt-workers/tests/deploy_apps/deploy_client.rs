use super::*;

pub(crate) fn deploy_client(dir: &Path) -> String {
    let Ok(port) = wait_for(dir.join("port")).map(|text| text.trim().to_string()) else {
        return write_done(dir, "no port");
    };
    let Ok(port) = port.parse::<u16>() else {
        return write_done(dir, "bad port");
    };
    let (Ok(v1), Ok(v2), Ok(bad), Ok(static_bundle), Ok(mapped), Ok(broken_map), Ok(broken_import)) = (
        std::fs::read(dir.join("v1.bin")),
        std::fs::read(dir.join("v2.bin")),
        std::fs::read(dir.join("bad.bin")),
        std::fs::read(dir.join("static.bin")),
        std::fs::read(dir.join("mapped.bin")),
        std::fs::read(dir.join("broken-map.bin")),
        std::fs::read(dir.join("broken-import.bin")),
    ) else {
        return write_done(dir, "no bundle");
    };
    let (Ok(token), Ok(wrong)) = (
        std::fs::read_to_string(dir.join("token")),
        std::fs::read_to_string(dir.join("wrong")),
    ) else {
        return write_done(dir, "no token");
    };

    phase(dir, "health");
    let health = get(port, "/health");
    if !health.starts_with("HTTP/1.1 200") || !health.contains("\"ok\":true") {
        return write_done(dir, &format!("health route missing: {health}"));
    }

    phase(dir, "upload v1");
    let first = post(port, &v1, &token);
    if !first.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("v1 upload: {first}"));
    }
    phase(dir, "serve v1");
    let served = get(port, "/");
    if !served.ends_with("v1") {
        return write_done(dir, &format!("v1 not served: {served}"));
    }
    phase(dir, "reject broken entry");
    let broken = post(port, &bad, &token);
    if broken.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("broken entry accepted: {broken}"));
    }
    if !broken.starts_with("HTTP/1.1 502") {
        return write_done(dir, &format!("broken entry status: {broken}"));
    }
    let stranded = get(port, "/");
    if !stranded.ends_with("v1") {
        return write_done(dir, &format!("broken entry flipped route: {stranded}"));
    }
    let denied_scope = post(port, &v2, &wrong);
    if !denied_scope.starts_with("HTTP/1.1 403") {
        return write_done(dir, &format!("wrong scope accepted: {denied_scope}"));
    }
    let scoped = get(port, "/");
    if !scoped.ends_with("v1") {
        return write_done(dir, &format!("wrong scope flipped route: {scoped}"));
    }
    phase(dir, "upload v2");
    let second = post(port, &v2, &token);
    if !second.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("v2 upload: {second}"));
    }
    phase(dir, "hot swap");
    let swapped = get(port, "/");
    if !swapped.ends_with("v2") {
        return write_done(dir, &format!("hot swap failed: {swapped}"));
    }
    phase(dir, "upload mapped bundle");
    let mapped_deploy = post(port, &mapped, &token);
    if !mapped_deploy.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("mapped upload: {mapped_deploy}"));
    }
    phase(dir, "serve mapped");
    let mapped_served = get(port, "/");
    if !mapped_served.ends_with("mapped") {
        return write_done(dir, &format!("import map not applied: {mapped_served}"));
    }
    phase(dir, "dangling import map");
    let dangling = post(port, &broken_map, &token);
    if !dangling.starts_with("HTTP/1.1 400") {
        return write_done(dir, &format!("dangling map status: {dangling}"));
    }
    phase(dir, "broken import");
    let broken_import = post(port, &broken_import, &token);
    if broken_import.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("broken import accepted: {broken_import}"));
    }
    let still_mapped = get(port, "/");
    if !still_mapped.ends_with("mapped") {
        return write_done(dir, &format!("bad bundle flipped route: {still_mapped}"));
    }
    phase(dir, "static bundle");
    let static_deploy = post(port, &static_bundle, &token);
    if !static_deploy.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("static upload: {static_deploy}"));
    }
    let static_served = get(port, "/");
    if !static_served.contains("<h1>static</h1>") {
        return write_done(dir, &format!("static not served: {static_served}"));
    }
    let denied = get(port, "/_deploy");
    if !denied.starts_with("HTTP/1.1 401") {
        return write_done(dir, &format!("missing token accepted: {denied}"));
    }
    write_done(dir, "ok")
}


pub(crate) fn write_done(dir: &Path, text: &str) -> String {
    let _ = std::fs::write(dir.join("done"), text);
    text.to_string()
}


pub(crate) fn wait_for(path: PathBuf) -> Result<String, std::io::Error> {
    let deadline = Instant::now() + NODE_BOUND;
    loop {
        match std::fs::read_to_string(&path) {
            Ok(text) if !text.is_empty() => return Ok(text),
            _ if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "wait_for",
                ))
            }
        }
    }
}


pub(crate) fn post(port: u16, body: &[u8], token: &str) -> String {
    let head = format!(
        "POST /_deploy HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/x-jsrex-bundle\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    exchange(port, head.as_bytes(), body)
}


pub(crate) fn get(port: u16, path: &str) -> String {
    let head = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    exchange(port, head.as_bytes(), b"")
}


pub(crate) fn exchange(port: u16, head: &[u8], body: &[u8]) -> String {
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else {
        return "connect failed".to_string();
    };
    stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
    if stream.write_all(head).is_err() || stream.write_all(body).is_err() {
        return "write failed".to_string();
    }
    let mut response = Vec::new();
    let _ = stream.read_to_end(&mut response);
    String::from_utf8_lossy(&response).into_owned()
}
