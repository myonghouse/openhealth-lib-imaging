use anyhow::Result;
use std::path::Path;
use tiny_http::{Header, Response, Server};
pub fn run(root: &Path) -> Result<()> {
    let root = root.canonicalize()?;
    let server = Server::http("127.0.0.1:8741").map_err(|e| anyhow::anyhow!("{e}"))?;
    println!("http://127.0.0.1:8741/");
    for request in server.incoming_requests() {
        let url = request.url().split('?').next().unwrap_or("/");
        let name = match url {
            "/" | "/examples/viewer/" => "examples/viewer/index.html",
            _ => url.trim_start_matches('/'),
        };
        let path = root.join(name);
        let response = match path.canonicalize().ok().and_then(|p| {
            let relative = p.strip_prefix(&root).ok()?;
            let mime = match relative.extension()?.to_str()? {
                "js" => "text/javascript",
                "css" => "text/css",
                "html" => "text/html",
                "wasm" => "application/wasm",
                _ => return None,
            };
            if !matches!(
                relative.parent()?.to_str()?,
                "examples/viewer" | "sdk/dist" | "dist/wasm"
            ) {
                return None;
            }
            Some((std::fs::read(&p).ok()?, mime))
        }) {
            Some((bytes, mime)) => Response::from_data(bytes)
                .with_header(Header::from_bytes("Content-Type", mime).unwrap()),
            None => Response::from_data(Vec::new()).with_status_code(404),
        };
        let response=response.with_header(Header::from_bytes("Cache-Control","no-store").unwrap()).with_header(Header::from_bytes("Content-Security-Policy","default-src 'self'; img-src 'self' data:; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; connect-src 'self'").unwrap());
        let _ = request.respond(response);
    }
    Ok(())
}
