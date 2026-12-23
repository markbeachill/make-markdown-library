//! A stand-in for the desktop shell, so the window can be tested in a browser.
//! Built only with the `dev-server` feature and never shipped.

use anyhow::Result;
use mdlib_engine::api::Api;
use mdlib_engine::config::Home;
use std::path::Path;
use tiny_http::{Header, Response, Server};

pub fn serve(home: Home, ui: &Path, port: u16) -> Result<()> {
    let api = Api { watching: Some(mdlib_engine::watch::start(home.clone())), home, app_program: "app.exe".into() };
    let server = Server::http(("127.0.0.1", port)).map_err(|e| anyhow::anyhow!("{e}"))?;
    for mut req in server.incoming_requests() {
        let url = req.url().split('?').next().unwrap_or("/").to_string();
        if let Some(cmd) = url.strip_prefix("/api/") {
            let mut body = String::new();
            req.as_reader().read_to_string(&mut body)?;
            let args = serde_json::from_str(&body).unwrap_or_default();
            let (code, value) = match api.call(cmd, &args) {
                Ok(v) => (200, v),
                Err(e) => (400, serde_json::json!(format!("{e:#}"))),
            };
            req.respond(Response::from_string(value.to_string()).with_status_code(code))?;
            continue;
        }
        let name = if url == "/" { "index.html" } else { url.trim_start_matches('/') };
        let kind = match name.rsplit('.').next() {
            Some("js") => "text/javascript",
            Some("css") => "text/css",
            Some("svg") => "image/svg+xml",
            _ => "text/html; charset=utf-8",
        };
        match std::fs::read(ui.join(name)) {
            Ok(data) if !name.contains("..") => {
                req.respond(Response::from_data(data).with_header(Header::from_bytes("Content-Type", kind).unwrap()))?
            }
            _ => req.respond(Response::empty(404))?,
        }
    }
    Ok(())
}
